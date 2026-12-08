//! End-to-end scenarios from the design document, driven through the real binary and real git.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::Value;

const PAY_RS: &str = "use std::env;\n\npub fn pay() -> String {\n    let key = \"sk_test_mock_key_for_local_ut\";\n    key.to_string()\n}\n";

fn write_lines(repo: &TestRepo, n: usize) {
    let text: String = (1..=n).map(|i| format!("line {i}\n")).collect();
    repo.write("src/big.rs", &text);
}

// ───────────────────────────── Scenario 1: Commit Gate ─────────────────────────────

#[test]
fn scenario_1_debate_then_close_lifts_the_gate() {
    let repo = TestRepo::new("gate-debate");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);

    // 1. Security agent flags line 4 of an untracked file.
    let out = repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "禁止硬编码 Stripe 密钥，请改用环境变量读取。",
    ]);
    assert!(out.contains("Created thread [th_"), "{out}");
    assert!(out.contains("on src/pay.rs:4 (untracked)"), "{out}");
    assert_eq!(repo.events().len(), 1);
    let blob = repo.events()[0]["blob"].as_str().unwrap().to_string();
    let expected_blob = repo.git_ok(&["hash-object", "src/pay.rs"]);
    assert_eq!(
        blob.trim(),
        expected_blob.trim(),
        "anchor blob must equal git's blob id"
    );
    assert!(repo
        .discuss_dir()
        .join("snapshots")
        .join(blob.trim())
        .is_file());

    // The hook blocks the commit.
    repo.git_ok(&["add", "src/pay.rs"]);
    let commit = repo.git(&["commit", "-q", "-m", "wip"]);
    assert!(!commit.status.success());
    let text = both(&commit);
    assert!(text.contains("Commit Blocked"), "{text}");
    assert!(
        text.contains("存在 1 条未解决的 blocking 批注")
            || text.contains("1 unresolved blocking thread"),
        "{text}"
    );
    assert!(
        text.contains("[OPEN]") && text.contains("src/pay.rs:4"),
        "{text}"
    );
    assert!(text.contains("🤖 [security]"), "{text}");
    assert_eq!(
        repo.git_ok(&["log", "--oneline"]).lines().count(),
        1,
        "no new commit"
    );

    // 2. Coder explains; the thread is still open, so the gate still blocks.
    let id = repo.only_thread(|t| t["severity"] == "blocking");
    let out = repo.gd_ok(&[
        "reply",
        &id,
        "--agent",
        "coder",
        "--body",
        "这是单元测试专用 mock key，生产环境走 config 注入。",
    ]);
    assert!(out.contains("Replied to"), "{out}");
    let gate = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(gate.status.code(), Some(1));
    let gate_json = repo.json_any(&["gate", "--mode", "commit"]);
    assert_eq!(gate_json["ok"], false);
    assert_eq!(gate_json["blocking"].as_array().unwrap().len(), 1);

    // 3. Security agent is convinced and closes it; the gate lets the commit through.
    let out = repo.gd_ok(&[
        "close",
        &id,
        "--agent",
        "security",
        "--resolution",
        "wontfix",
        "--body",
        "确认仅限测试环境，放行。",
    ]);
    assert!(out.contains("closed as wontfix"), "{out}");
    let gate = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(gate.status.code(), Some(0), "{}", both(&gate));
    assert!(
        stdout(&gate).contains("Commit gate passed"),
        "{}",
        both(&gate)
    );
    repo.git_ok(&["commit", "-q", "-m", "wip"]);
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 2);

    let all = repo.json(&["list", "--all"]);
    let t = &all["threads"][0];
    assert_eq!(t["status"], "CLOSED");
    assert_eq!(t["resolution"], "wontfix");
    assert_eq!(t["replies"].as_array().unwrap().len(), 2);
    assert_eq!(repo.events().len(), 3, "add, reply, close — nothing else");
}

#[test]
fn scenario_1b_fixing_the_code_auto_outdates_and_lifts_the_gate() {
    let repo = TestRepo::new("gate-autofix");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "hardcoded secret",
    ]);
    repo.git_ok(&["add", "src/pay.rs"]);
    assert!(!repo.git(&["commit", "-q", "-m", "wip"]).status.success());

    // Coder rewrites the flagged line.
    repo.write(
        "src/pay.rs",
        &PAY_RS.replace(
            "let key = \"sk_test_mock_key_for_local_ut\";",
            "let key = env::var(\"STRIPE_KEY\").expect(\"STRIPE_KEY\");",
        ),
    );
    let open = repo.json(&["list"]);
    assert_eq!(open["total"], 0, "outdated threads are hidden by default");
    let all = repo.json(&["list", "--all"]);
    assert_eq!(all["threads"][0]["status"], "OUTDATED");
    assert_eq!(
        repo.events()
            .iter()
            .filter(|e| e["outcome"] == "outdated")
            .count(),
        1
    );

    // Nothing to close by hand: the commit simply goes through.
    let gate = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(gate.status.code(), Some(0), "{}", both(&gate));
    repo.git_ok(&["commit", "-q", "-m", "fix"]);
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 2);

    // Reopening re-anchors to the current file and the thread is OPEN again.
    let id = all["threads"][0]["id"].as_str().unwrap().to_string();
    repo.gd_ok(&[
        "reopen",
        &id,
        "--agent",
        "human",
        "--body",
        "let's double check",
    ]);
    let v = repo.json(&["list"]);
    assert_eq!(v["threads"][0]["status"], "OPEN");
    assert_eq!(v["threads"][0]["location"], "src/pay.rs:4");
    assert_eq!(v["threads"][0]["replies"][0]["kind"], "reopen");
}

#[test]
fn only_blocking_severity_gates_unless_strict() {
    let repo = TestRepo::new("severity");
    repo.gd_ok(&["init"]);
    repo.write("src/a.rs", "fn a() {}\n");
    repo.gd_ok(&[
        "add",
        "src/a.rs:1",
        "--agent",
        "perf",
        "--severity",
        "warning",
        "--body",
        "slow",
    ]);
    repo.gd_ok(&[
        "add",
        "src/a.rs:1",
        "--agent",
        "style",
        "--severity",
        "nitpick",
        "--body",
        "naming",
    ]);
    repo.git_ok(&["add", "src/a.rs"]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(0)
    );
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit", "--strict"])
            .status
            .code(),
        Some(1)
    );
    repo.git_ok(&["commit", "-q", "-m", "ok"]);
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 2);
}

#[test]
fn gate_commit_only_considers_staged_files() {
    let repo = TestRepo::new("staged-only");
    repo.gd_ok(&["init"]);
    repo.write("src/a.rs", "fn a() {}\n");
    repo.write("src/b.rs", "fn b() {}\n");
    repo.gd_ok(&[
        "add",
        "src/b.rs:1",
        "--agent",
        "sec",
        "--severity",
        "blocking",
        "--body",
        "b is bad",
    ]);
    repo.git_ok(&["add", "src/a.rs"]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(0)
    );
    repo.git_ok(&["commit", "-q", "-m", "only a"]);
    repo.git_ok(&["add", "src/b.rs"]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(1)
    );
}

// ───────────────────────────── Scenario 2: line drift ─────────────────────────────

#[test]
fn scenario_2_insertions_shift_the_anchor_and_rewrites_outdate_it() {
    let repo = TestRepo::new("drift");
    repo.gd_ok(&["init"]);
    write_lines(&repo, 60);
    repo.gd_ok(&[
        "add",
        "src/big.rs:50",
        "--agent",
        "perf",
        "--severity",
        "warning",
        "--body",
        "缺少超时重试",
    ]);

    // Insert 5 lines at line 10; line 50 content is untouched -> moves to 55, stays OPEN.
    let text = repo.read("src/big.rs");
    let mut lines: Vec<&str> = text.lines().collect();
    lines.splice(9..9, ["use a;", "use b;", "use c;", "use d;", "use e;"]);
    repo.write("src/big.rs", &(lines.join("\n") + "\n"));
    let v = repo.json(&["list"]);
    assert_eq!(v["threads"][0]["location"], "src/big.rs:55");
    assert_eq!(v["threads"][0]["status"], "OPEN");
    assert!(stdout(&repo.gd(&["list"])).contains("55 │ > line 50"));

    // A second reconcile with no further change writes nothing.
    let before = repo.events().len();
    repo.gd_ok(&["list"]);
    assert_eq!(repo.events().len(), before);
    let shifted = repo
        .events()
        .iter()
        .filter(|e| e["outcome"] == "shifted")
        .count();
    assert_eq!(shifted, 1);

    // Now rewrite line 55 itself -> OUTDATED.
    let text = repo.read("src/big.rs");
    repo.write(
        "src/big.rs",
        &text.replacen("line 50\n", "line fifty, now with retries\n", 1),
    );
    let v = repo.json(&["list"]);
    assert_eq!(v["total"], 0);
    let all = repo.json(&["list", "--all"]);
    assert_eq!(all["threads"][0]["status"], "OUTDATED");
    assert_eq!(repo.events().last().unwrap()["reason"], "lines-changed");
}

#[test]
fn scenario_2_deletions_and_partial_edits() {
    let repo = TestRepo::new("drift2");
    repo.gd_ok(&["init"]);
    write_lines(&repo, 20);
    repo.gd_ok(&[
        "add",
        "src/big.rs:10-12",
        "--agent",
        "sec",
        "--severity",
        "blocking",
        "--body",
        "range",
    ]);
    let text = repo.read("src/big.rs");
    // delete lines 1..=3
    let lines: Vec<&str> = text.lines().skip(3).collect();
    repo.write("src/big.rs", &(lines.join("\n") + "\n"));
    assert_eq!(
        repo.json(&["list"])["threads"][0]["location"],
        "src/big.rs:7-9"
    );

    // editing only line 8 (inside the range) outdates the whole thread
    let text = repo.read("src/big.rs");
    repo.write(
        "src/big.rs",
        &text.replacen("line 11\n", "line 11 edited\n", 1),
    );
    assert_eq!(
        repo.json(&["list", "--all"])["threads"][0]["status"],
        "OUTDATED"
    );
}

#[test]
fn deleting_the_file_outdates_open_threads() {
    let repo = TestRepo::new("deleted");
    repo.gd_ok(&["init"]);
    repo.write("src/x.rs", "fn x() {}\n");
    repo.gd_ok(&["add", "src/x.rs:1", "--agent", "sec", "--body", "hmm"]);
    std::fs::remove_file(repo.dir.join("src/x.rs")).unwrap();
    let all = repo.json(&["list", "--all"]);
    assert_eq!(all["threads"][0]["status"], "OUTDATED");
    assert_eq!(repo.events().last().unwrap()["reason"], "file-deleted");
}

// ───────────────────────────── Scenario 3: worktrees ─────────────────────────────

#[test]
fn scenario_3_worktrees_are_isolated_gated_on_merge_and_disposed() {
    let repo = TestRepo::new("worktrees");
    repo.gd_ok(&["init"]);
    let base = repo.dir.parent().unwrap().to_path_buf();
    let auth = base.join("wt-auth");
    let order = base.join("wt-order");
    let ui = base.join("wt-ui");
    repo.git_ok(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feat/auth",
        auth.to_str().unwrap(),
    ]);
    repo.git_ok(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feat/order",
        order.to_str().unwrap(),
    ]);
    repo.git_ok(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feat/ui",
        ui.to_str().unwrap(),
    ]);

    // Each worktree has its own discuss space under .git/worktrees/<name>/discuss/.
    std::fs::write(auth.join("auth.rs"), "pub fn login() {}\n").unwrap();
    std::fs::write(order.join("order.rs"), "pub fn checkout() {}\n").unwrap();
    repo.gd_in_ok(
        &auth,
        &[
            "add",
            "auth.rs:1",
            "--agent",
            "reviewer",
            "--severity",
            "warning",
            "--body",
            "add docs",
        ],
    );
    repo.gd_in_ok(
        &order,
        &[
            "add",
            "order.rs:1",
            "--agent",
            "sec",
            "--severity",
            "blocking",
            "--body",
            "no payment check",
        ],
    );
    assert!(auth.join(".git").is_file());
    assert!(repo
        .git_dir()
        .join("worktrees/wt-auth/discuss/events.jsonl")
        .is_file());
    assert!(repo
        .git_dir()
        .join("worktrees/wt-order/discuss/events.jsonl")
        .is_file());
    assert!(
        !repo.git_dir().join("discuss/events.jsonl").exists(),
        "main worktree has no discussions of its own"
    );

    // Isolation: wt-order's blocking thread does not block wt-auth's commit, only its own.
    assert_eq!(repo.json(&["list"])["total"], 0);
    assert!(repo.gd_in_ok(&auth, &["list"]).contains("1 thread(s)"));
    repo.git_in_ok(&auth, &["add", "auth.rs"]);
    repo.git_in_ok(&auth, &["commit", "-q", "-m", "auth"]);
    repo.git_in_ok(&order, &["add", "order.rs"]);
    assert!(!repo
        .git_in(&order, &["commit", "-q", "-m", "order"])
        .status
        .success());
    assert_eq!(
        repo.gd_in(&order, &["list", "--all"]).status.code(),
        Some(0)
    );

    // wt-auth is committed but a reviewer still leaves a blocking thread on the committed code.
    repo.gd_in_ok(
        &auth,
        &[
            "add",
            "auth.rs:1",
            "--agent",
            "security",
            "--severity",
            "blocking",
            "--body",
            "login must hash passwords",
        ],
    );

    // Merge gate: merging feat/auth into main is blocked while wt-auth has an open blocking thread.
    let merge = repo.git(&["merge", "--no-ff", "--no-edit", "feat/auth"]);
    assert!(!merge.status.success());
    let text = both(&merge);
    assert!(text.contains("Merge Blocked"), "{text}");
    assert!(text.contains("wt-auth"), "{text}");
    assert!(text.contains("🤖 [security]"), "{text}");

    // Manual merge gate against a worktree path or branch.
    let g = repo.gd(&[
        "gate",
        "--mode",
        "merge",
        "--source",
        auth.to_str().unwrap(),
    ]);
    assert_eq!(g.status.code(), Some(1));
    let g = repo.gd(&["gate", "--mode", "merge", "--source", "feat/auth"]);
    assert_eq!(g.status.code(), Some(1));
    let v = repo.json_any(&["gate", "--mode", "merge", "--source", "feat/order"]);
    assert_eq!(v["ok"], false);
    assert_eq!(v["blocking"][0]["file"], "order.rs");
    let v = repo.json(&["gate", "--mode", "merge", "--source", "feat/ui"]);
    assert_eq!(v["ok"], true);

    // A blocked merge stays "in progress"; the human aborts it, has the thread resolved, retries.
    repo.git_ok(&["merge", "--abort"]);
    let id = {
        let v: Value =
            serde_json::from_slice(&repo.gd_in(&auth, &["list", "--json"]).stdout).unwrap();
        v["threads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["severity"] == "blocking")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    repo.gd_in_ok(
        &auth,
        &[
            "close",
            &id,
            "--agent",
            "coder",
            "--resolution",
            "resolved",
            "--body",
            "hashing added",
        ],
    );
    repo.git_ok(&["merge", "--no-ff", "--no-edit", "feat/auth"]);
    assert!(repo.dir.join("auth.rs").is_file());
    let merge_commit = repo
        .git_ok(&["log", "--oneline"])
        .lines()
        .next()
        .unwrap()
        .to_string();
    assert!(merge_commit.contains("Merge branch"), "{merge_commit}");

    // Alternative ending: keep the in-progress merge, resolve the thread, conclude with `git commit`
    // (the pre-commit hook sees MERGE_HEAD and applies the merge gate too).
    repo.git_ok(&["reset", "-q", "--hard", "HEAD~1"]);
    repo.gd_in_ok(
        &auth,
        &[
            "reopen",
            &id,
            "--agent",
            "security",
            "--body",
            "still unconvinced",
        ],
    );
    assert!(!repo
        .git(&["merge", "--no-ff", "--no-edit", "feat/auth"])
        .status
        .success());
    assert!(repo.git_dir().join("MERGE_HEAD").exists());
    assert!(
        !repo.git(&["commit", "-q", "--no-edit"]).status.success(),
        "concluding commit is gated as well"
    );
    repo.gd_in_ok(
        &auth,
        &[
            "close",
            &id,
            "--agent",
            "security",
            "--resolution",
            "resolved",
            "--body",
            "fine now",
        ],
    );
    repo.git_ok(&["commit", "-q", "--no-edit"]);
    assert!(!repo.git_dir().join("MERGE_HEAD").exists());
    assert!(repo
        .git_ok(&["log", "--oneline"])
        .lines()
        .next()
        .unwrap()
        .contains("Merge branch"));

    // Disposal: removing the worktree physically deletes its discussions.
    repo.git_ok(&["worktree", "remove", auth.to_str().unwrap()]);
    assert!(!repo.git_dir().join("worktrees/wt-auth").exists());
    assert!(!auth.exists());
    assert_eq!(
        repo.json(&["list", "--all"])["total"],
        0,
        "main keeps no zombie history"
    );
}

// ───────────────────────────── Scenario 4: SARIF preview ─────────────────────────────

#[test]
fn scenario_4_sarif_preview_follows_open_threads() {
    let repo = TestRepo::new("sarif");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let sarif_path = repo.discuss_dir().join("preview.sarif");
    repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "no hardcoded keys",
    ]);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&sarif_path).unwrap()).unwrap();
    assert_eq!(doc["version"], "2.1.0");
    assert_eq!(
        doc["$schema"],
        "https://json.schemastore.org/sarif-2.1.0.json"
    );
    assert_eq!(doc["runs"][0]["tool"]["driver"]["name"], "git-discuss");
    let r = &doc["runs"][0]["results"][0];
    assert_eq!(r["ruleId"], "git-discuss/blocking");
    assert_eq!(r["level"], "error");
    assert_eq!(
        r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "src/pay.rs"
    );
    assert_eq!(
        r["locations"][0]["physicalLocation"]["region"]["startLine"],
        4
    );
    assert_eq!(
        r["properties"]["threadId"],
        repo.json(&["list"])["threads"][0]["id"]
    );
    assert!(doc["runs"][0]["originalUriBaseIds"]["%SRCROOT%"]["uri"]
        .as_str()
        .unwrap()
        .starts_with("file://"));

    // Replies become codeFlows (related locations) in the hover.
    let id = r["properties"]["threadId"].as_str().unwrap().to_string();
    repo.gd_ok(&["reply", &id, "--agent", "coder", "--body", "it's a mock"]);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&sarif_path).unwrap()).unwrap();
    let flow = &doc["runs"][0]["results"][0]["codeFlows"][0]["threadFlows"][0]["locations"];
    assert_eq!(flow.as_array().unwrap().len(), 1);
    assert!(flow[0]["location"]["message"]["text"]
        .as_str()
        .unwrap()
        .contains("[coder] it's a mock"));

    // Warning threads render as warnings; closed/outdated ones disappear.
    repo.gd_ok(&[
        "add",
        "src/pay.rs:1",
        "--agent",
        "perf",
        "--severity",
        "warning",
        "--body",
        "import order",
    ]);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&sarif_path).unwrap()).unwrap();
    assert_eq!(doc["runs"][0]["results"].as_array().unwrap().len(), 2);
    repo.gd_ok(&[
        "close",
        &id,
        "--agent",
        "security",
        "--resolution",
        "resolved",
        "--body",
        "ok",
    ]);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&sarif_path).unwrap()).unwrap();
    let results = doc["runs"][0]["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["level"], "warning");
    assert_eq!(
        results[0]["locations"][0]["physicalLocation"]["region"]["startLine"],
        1
    );

    // `sarif` reports the path and the document.
    let out = repo.gd_ok(&["sarif"]);
    assert!(out.contains("1 result(s)"), "{out}");
    let printed: Value = serde_json::from_str(&repo.gd_ok(&["sarif", "--json"])).unwrap();
    assert_eq!(printed["runs"][0]["results"].as_array().unwrap().len(), 1);
}

// ───────────────────────────── Hooks & lifecycle ─────────────────────────────

#[test]
fn init_is_idempotent_and_preserves_existing_hooks() {
    let repo = TestRepo::new("hooks");
    let pre = repo.git_dir().join("hooks/pre-commit");
    std::fs::write(&pre, "#!/bin/sh\necho custom hook\n").unwrap();
    repo.gd_ok(&["init"]);
    let content = std::fs::read_to_string(&pre).unwrap();
    assert!(content.starts_with("#!/bin/sh\necho custom hook\n"));
    assert_eq!(content.matches("# git-discuss:begin").count(), 1);
    assert!(content.contains("hook pre-commit"));
    for h in ["post-commit", "pre-merge-commit"] {
        let c = std::fs::read_to_string(repo.git_dir().join("hooks").join(h)).unwrap();
        assert!(c.starts_with("#!/bin/sh\n"));
        assert!(c.contains(&format!("hook {h}")));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(std::fs::metadata(&pre).unwrap().permissions().mode() & 0o111 != 0);
    }
    repo.gd_ok(&["init"]);
    let again = std::fs::read_to_string(&pre).unwrap();
    assert_eq!(again, content, "second init changes nothing");
    repo.gd_ok(&["uninstall"]);
    assert_eq!(
        std::fs::read_to_string(&pre).unwrap(),
        "#!/bin/sh\necho custom hook\n"
    );
    assert!(!repo.git_dir().join("hooks/post-commit").exists());
    assert!(!repo.git_dir().join("hooks/pre-merge-commit").exists());
}

#[test]
fn git_subcommand_invocation_works() {
    let repo = TestRepo::new("subcommand");
    let o = repo.git_discuss(&["init"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let o = repo.git_discuss(&["list", "--json"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("\"total\": 0"), "{}", stdout(&o));
}

#[test]
fn git_discuss_skip_env_bypasses_hooks() {
    let repo = TestRepo::new("skip");
    repo.gd_ok(&["init"]);
    repo.write("src/a.rs", "fn a() {}\n");
    repo.gd_ok(&[
        "add",
        "src/a.rs:1",
        "--agent",
        "sec",
        "--severity",
        "blocking",
        "--body",
        "x",
    ]);
    repo.git_ok(&["add", "src/a.rs"]);
    let mut c = std::process::Command::new("git");
    c.args(["commit", "-q", "-m", "skip"])
        .current_dir(&repo.dir)
        .env("GIT_DISCUSS_SKIP", "1");
    assert!(c.output().unwrap().status.success());
}

#[test]
fn concurrent_agents_can_append_safely() {
    let repo = TestRepo::new("concurrent");
    repo.gd_ok(&["init"]);
    write_lines(&repo, 64);
    let mut handles = Vec::new();
    for i in 1..=16 {
        let dir = repo.dir.clone();
        handles.push(std::thread::spawn(move || {
            let o = std::process::Command::new(BIN)
                .args([
                    "add",
                    &format!("src/big.rs:{i}"),
                    "--agent",
                    &format!("agent{i}"),
                    "--severity",
                    "warning",
                    "--body",
                    "parallel",
                ])
                .current_dir(&dir)
                .env("GIT_DISCUSS_LANG", "en")
                .output()
                .expect("spawn");
            assert!(
                o.status.success(),
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let v = repo.json(&["list"]);
    assert_eq!(v["total"], 16);
    let events = repo.events();
    assert_eq!(events.len(), 16);
    let mut seqs: Vec<u64> = events.iter().map(|e| e["seq"].as_u64().unwrap()).collect();
    seqs.sort();
    assert_eq!(seqs, (1..=16).collect::<Vec<u64>>());
    let ids: std::collections::HashSet<_> = events
        .iter()
        .map(|e| e["thread"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 16);
}

// ───────────────────────────── CLI surface ─────────────────────────────

#[test]
fn cli_errors_are_reported_with_exit_code_2() {
    let repo = TestRepo::new("errors");
    // outside a repository
    let tmp = std::env::temp_dir();
    let o = std::process::Command::new(BIN)
        .args(["list"])
        .current_dir(tmp)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("not a git repository"));

    assert_eq!(
        repo.gd(&["add", "src/pay.rs:99", "--agent", "a", "--body", "x"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        repo.gd(&["add", "src/pay.rs:5-3", "--agent", "a", "--body", "x"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        repo.gd(&["add", "src/pay.rs", "--agent", "a", "--body", "x"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        repo.gd(&["add", "src/pay.rs:1", "--agent", "a"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        repo.gd(&["reply", "th_NOPE", "--agent", "a", "--body", "x"])
            .status
            .code(),
        Some(2)
    );
    // manual merge gate outside a merge: nothing to check
    let o = repo.gd(&["gate", "--mode", "merge"]);
    assert_eq!(o.status.code(), Some(0), "{}", both(&o));
    assert!(
        stdout(&o).contains("no worktree holds the merge source"),
        "{}",
        stdout(&o)
    );
    assert_eq!(
        repo.gd(&["gate", "--mode", "merge", "--source", "feat/nope"])
            .status
            .code(),
        Some(2)
    );
    let o = repo.gd(&["reply", "th_NOPE", "--agent", "a", "--body", "x", "--json"]);
    assert!(stdout(&o).contains("\"error\""), "{}", stdout(&o));

    repo.write("src/pay.rs", PAY_RS);
    let id = repo.gd_ok(&["add", "src/pay.rs:3", "--agent", "a", "--body", "hello"]);
    let id = id
        .split('[')
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .to_string();
    // prefix lookup and show
    let short = &id[..6];
    assert!(repo.gd_ok(&["show", short]).contains("[OPEN]"));
    // double close is an error; reopen then reply works
    repo.gd_ok(&["close", &id, "--agent", "a"]);
    assert_eq!(
        repo.gd(&["close", &id, "--agent", "a"]).status.code(),
        Some(2)
    );
    repo.gd_ok(&["reopen", &id, "--agent", "b"]);
    assert_eq!(
        repo.gd(&["reopen", &id, "--agent", "b"]).status.code(),
        Some(2)
    );
    // body-file / stdin
    repo.write("body.txt", "from a file\n");
    repo.gd_ok(&["reply", &id, "--agent", "c", "--body-file", "body.txt"]);
    let mut c = std::process::Command::new(BIN);
    c.args(["reply", &id, "--agent", "d", "--body-file", "-"])
        .current_dir(&repo.dir)
        .stdin(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"from stdin")
        .unwrap();
    assert!(child.wait().unwrap().success());
    let v = repo.json(&["show", &id]);
    // close/reopen without a body add no floor; the two file/stdin replies do
    assert_eq!(v["replies"].as_array().unwrap().len(), 2);
    assert!(v["replies"][0]["body"]
        .as_str()
        .unwrap()
        .contains("from a file"));
    assert!(v["replies"][1]["body"]
        .as_str()
        .unwrap()
        .contains("from stdin"));
    // list --file filter and relative path from a subdirectory
    let mut c = std::process::Command::new(BIN);
    c.args(["list", "--file", "../src/pay.rs", "--json"])
        .current_dir(repo.dir.join("src"));
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["total"], 1);
}

#[test]
fn show_and_list_render_cards() {
    let repo = TestRepo::new("render");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let out = repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "禁止硬编码 Stripe 密钥，请改用环境变量读取。",
    ]);
    let id = out
        .split('[')
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .to_string();
    let list = repo.gd_ok(&["list"]);
    assert!(
        list.starts_with("╭─ src/pay.rs:4 [OPEN] [blocking]"),
        "{list}"
    );
    assert!(
        list.contains("│ 4 │ >     let key = \"sk_test_mock_key_for_local_ut\";"),
        "{list}"
    );
    assert!(
        list.contains("│ 🤖 [security] 禁止硬编码 Stripe 密钥，请改用环境变量读取。"),
        "{list}"
    );
    assert!(
        list.lines().any(|l| l.starts_with('╰') && l.ends_with('╯')),
        "{list}"
    );
    let show = repo.gd_ok(&["show", &id]);
    assert!(show.contains("│ 3 │   pub fn pay() -> String {"), "{show}");
    assert!(show.contains("│ 5 │       key.to_string()"), "{show}");
    // every line of a card is exactly 80 columns
    for line in list.lines().filter(|l| {
        l.starts_with('│') || l.starts_with('╭') || l.starts_with('├') || l.starts_with('╰')
    }) {
        assert_eq!(unicode_width(line), 80, "{line:?}");
    }
}

fn unicode_width(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let c = c as u32;
            // good enough for the box/CJK/emoji content used in cards
            if (0x1100..=0x115F).contains(&c)
                || (0x2E80..=0xA4CF).contains(&c)
                || (0xAC00..=0xD7A3).contains(&c)
                || (0xF900..=0xFAFF).contains(&c)
                || (0xFE30..=0xFE4F).contains(&c)
                || (0xFF00..=0xFF60).contains(&c)
                || (0xFFE0..=0xFFE6).contains(&c)
                || (0x1F300..=0x1FAFF).contains(&c)
                || (0x20000..=0x3FFFD).contains(&c)
            {
                2
            } else {
                1
            }
        })
        .sum()
}

// ───────────────────────────── edit: revision with audit trail ─────────────────────────────

/// Thread id from a "Created thread [th_XXXXXX] …" line.
fn id_of(out: &str) -> String {
    out.split('[')
        .nth(1)
        .expect("id in output")
        .split(']')
        .next()
        .unwrap()
        .to_string()
}

fn thread_id_by_body(repo: &TestRepo, body: &str) -> String {
    let v = repo.json(&["list", "--all"]);
    v["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["body"] == body)
        .expect("thread with body")["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn edit_thread_body_and_severity_folds_into_state() {
    let repo = TestRepo::new("edit-thread");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "hardcoded key",
    ]));
    repo.git_ok(&["add", "src/pay.rs"]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(1)
    );

    // 1. the author downgrades the finding: body + severity in one edit
    let out = repo.gd_ok(&[
        "edit",
        &id,
        "--agent",
        "security",
        "--severity",
        "warning",
        "--body",
        "修正：仅在未配置 TLS 时有风险，降级为 warning。",
    ]);
    assert!(out.contains("severity blocking → warning"), "{out}");
    let v = repo.json(&["list"]);
    let t = &v["threads"][0];
    assert_eq!(t["body"], "修正：仅在未配置 TLS 时有风险，降级为 warning。");
    assert_eq!(t["severity"], "warning");
    assert_eq!(t["edited"], true);
    assert_eq!(t["edits"].as_array().unwrap().len(), 1);
    assert_eq!(t["edits"][0]["agent"], "security");
    // the gate reads the live severity
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(0)
    );
    // the log kept the original and appended the revision — nothing was rewritten
    let events = repo.events();
    assert_eq!(events[0]["body"], "hardcoded key");
    assert_eq!(events[0]["severity"], "blocking");
    let edit = events
        .iter()
        .find(|e| e["type"] == "edit")
        .expect("edit event");
    assert_eq!(edit["target"], id);
    assert_eq!(edit["severity"], "warning");
    assert_eq!(events.len(), 2);
    // cards mark edited messages, `show` prints the trail
    let list = repo.gd_ok(&["list"]);
    assert!(list.contains("🤖 [security] (edited) 修正："), "{list}");
    let show = repo.gd_ok(&["show", &id]);
    assert!(
        show.contains("edits:") && show.contains("by security: body →"),
        "{show}"
    );

    // 2. severity-only edit back to blocking warns and gates again
    let out = repo.gd_ok(&["edit", &id, "--agent", "security", "--severity", "blocking"]);
    assert!(out.contains("now blocking"), "{out}");
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(1)
    );
    // SARIF follows the edited body
    let doc: Value = serde_json::from_str(
        &std::fs::read_to_string(repo.discuss_dir().join("preview.sarif")).unwrap(),
    )
    .unwrap();
    assert!(doc["runs"][0]["results"][0]["message"]["markdown"]
        .as_str()
        .unwrap()
        .contains("_(edited)_"));
}

#[test]
fn edit_reply_by_comment_id() {
    let repo = TestRepo::new("edit-reply");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&["add", "src/pay.rs:4", "--agent", "security", "--body", "x"]));
    let out = repo.gd_ok(&["reply", &id, "--agent", "coder", "--body", "it's a mock"]);
    assert!(out.contains("comment cm_"), "{out}");
    let cid = out
        .split("comment ")
        .nth(1)
        .unwrap()
        .trim()
        .trim_end_matches(')')
        .to_string();
    assert!(cid.starts_with("cm_") && cid.len() == 9, "{cid}");
    repo.gd_ok(&[
        "edit",
        &cid,
        "--agent",
        "coder",
        "--body",
        "it's a mock (edited)",
    ]);
    let v = repo.json(&["list"]);
    let p = &v["threads"][0]["replies"][0];
    assert_eq!(p["id"], cid);
    assert_eq!(p["body"], "it's a mock (edited)");
    assert_eq!(p["edited"], true);
    assert_eq!(p["edits"][0]["agent"], "coder");
    let list = repo.gd_ok(&["list"]);
    assert!(
        list.contains("│ │ 🤖 [coder] (edited) it's a mock (edited)"),
        "{list}"
    );
    // severity does not apply to comments
    let o = repo.gd(&["edit", &cid, "--agent", "coder", "--severity", "blocking"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("only applies to threads"),
        "{}",
        stderr(&o)
    );
    // prefix lookup works for comments too
    repo.gd_ok(&[
        "edit",
        &cid[..6],
        "--agent",
        "coder",
        "--body",
        "prefix edit",
    ]);
    assert_eq!(
        repo.json(&["list"])["threads"][0]["replies"][0]["body"],
        "prefix edit"
    );
}

#[test]
fn edit_requires_author_or_force() {
    let repo = TestRepo::new("edit-perm");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--body",
        "audit opinion",
    ]));
    // a coder agent cannot tamper with the security agent's audit trail
    let o = repo.gd(&["edit", &id, "--agent", "coder", "--body", "tampered"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("only the author (security) may edit"),
        "{}",
        stderr(&o)
    );
    assert_eq!(repo.json(&["list"])["threads"][0]["body"], "audit opinion");
    // ... unless a human forces it (recorded with their agent name)
    let out = repo.gd_ok(&[
        "edit",
        &id,
        "--agent",
        "human",
        "--force",
        "--body",
        "human override",
    ]);
    assert!(out.contains("by human"), "{out}");
    let v = repo.json(&["list"]);
    assert_eq!(v["threads"][0]["body"], "human override");
    assert_eq!(v["threads"][0]["edits"][0]["agent"], "human");
    // nothing to edit / unknown target
    assert_eq!(
        repo.gd(&["edit", &id, "--agent", "security"]).status.code(),
        Some(2)
    );
    assert_eq!(
        repo.gd(&["edit", "th_NOPE", "--agent", "security", "--body", "x"])
            .status
            .code(),
        Some(2)
    );
    let o = repo.gd(&[
        "edit", "cm_NOPE", "--agent", "security", "--body", "x", "--json",
    ]);
    assert!(
        stdout(&o).contains("comment cm_NOPE not found"),
        "{}",
        stdout(&o)
    );
}

// ───────────────────────────── review: verdict + summary ─────────────────────────────

#[test]
fn review_request_changes_blocks_until_reapproved() {
    let repo = TestRepo::new("review");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "硬编码密钥",
    ]));
    let out = repo.gd_ok(&[
        "review",
        "--agent",
        "security",
        "--verdict",
        "request-changes",
        "--summary",
        "存在硬编码密钥隐患，修复后请通知我复审。",
    ]);
    assert!(
        out.contains("REQUEST_CHANGES") && out.contains("1 thread(s) attached"),
        "{out}"
    );
    // the agent's open threads are associated automatically
    let st = repo.json(&["status"]);
    assert_eq!(st["reviews"][0]["agent"], "security");
    assert_eq!(st["reviews"][0]["verdict"], "request-changes");
    assert_eq!(st["reviews"][0]["threads"][0], id);
    assert_eq!(st["gate"]["ok"], false);
    assert_eq!(st["gate"]["blocking_reviews"].as_array().unwrap().len(), 1);
    // the dashboard counts every open blocking thread, staged or not
    assert_eq!(st["gate"]["blocking_threads"].as_array().unwrap().len(), 1);

    // the gate names both the inline thread and the reviewer
    repo.git_ok(&["add", "src/pay.rs"]);
    let o = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(o.status.code(), Some(1));
    let text = stdout(&o);
    assert!(text.contains("1 unresolved blocking thread(s) on staged files and 1 reviewer(s) still requesting changes!"), "{text}");
    assert!(
        text.contains(
            "❌ [security] REQUEST_CHANGES — \"存在硬编码密钥隐患，修复后请通知我复审。\""
        ),
        "{text}"
    );
    assert!(
        text.contains("git discuss review --agent security --verdict approve"),
        "{text}"
    );

    // closing the inline thread is not enough: the standing verdict still blocks
    repo.gd_ok(&[
        "close",
        &id,
        "--agent",
        "coder",
        "--resolution",
        "resolved",
        "--body",
        "fixed",
    ]);
    let o = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stdout(&o).contains("1 reviewer(s) still requesting changes!"),
        "{}",
        stdout(&o)
    );
    // a comment review never changes the gate state
    repo.gd_ok(&[
        "review",
        "--agent",
        "security",
        "--verdict",
        "comment",
        "--summary",
        "will re-check later",
    ]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(1)
    );
    // hooks block the commit as well
    assert!(!repo.git(&["commit", "-q", "-m", "wip"]).status.success());
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 1);

    // the reviewer re-approves → gate lifted
    repo.gd_ok(&[
        "review",
        "--agent",
        "security",
        "--verdict",
        "approve",
        "--summary",
        "LGTM",
    ]);
    let o = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(o.status.code(), Some(0), "{}", both(&o));
    repo.git_ok(&["commit", "-q", "-m", "wip"]);
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 2);

    // approve / approve-with-comments never block; another agent may still request changes
    repo.gd_ok(&[
        "review",
        "--agent",
        "architect",
        "--verdict",
        "approve-with-comments",
        "--summary",
        "2 nits",
    ]);
    repo.gd_ok(&[
        "review",
        "--agent",
        "perf",
        "--verdict",
        "approve",
        "--summary",
        "fast enough",
    ]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(0)
    );
    repo.gd_ok(&[
        "review",
        "--agent",
        "architect",
        "--verdict",
        "request-changes",
        "--summary",
        "reconsidered",
    ]);
    let v = repo.json_any(&["gate", "--mode", "commit"]);
    assert_eq!(v["blocking_reviews"][0]["agent"], "architect");
    assert_eq!(
        repo.json(&["status"])["gate"]["blocking_reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // review --json
    let v: Value = serde_json::from_slice(
        &repo
            .gd(&[
                "review",
                "--agent",
                "perf",
                "--verdict",
                "comment",
                "--summary",
                "note",
                "--json",
            ])
            .stdout,
    )
    .unwrap();
    assert!(v["id"].as_str().unwrap().starts_with("rv_"));
    assert_eq!(v["gate_blocked"], true);
    // validation
    assert_eq!(
        repo.gd(&[
            "review",
            "--agent",
            "perf",
            "--verdict",
            "approve",
            "--summary",
            "  "
        ])
        .status
        .code(),
        Some(2)
    );
    assert_eq!(
        repo.gd(&["review", "--agent", "perf", "--verdict", "approve"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn review_blocks_merge_in_source_worktree() {
    let repo = TestRepo::new("review-merge");
    repo.gd_ok(&["init"]);
    let base = repo.dir.parent().unwrap().to_path_buf();
    let auth = base.join("wt-auth");
    repo.git_ok(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feat/auth",
        auth.to_str().unwrap(),
    ]);
    std::fs::write(auth.join("auth.rs"), "pub fn login() {}\n").unwrap();
    // non-blocking inline nit + a blocking verdict
    repo.gd_in_ok(
        &auth,
        &[
            "add",
            "auth.rs:1",
            "--agent",
            "reviewer",
            "--severity",
            "nitpick",
            "--body",
            "docs please",
        ],
    );
    repo.git_in_ok(&auth, &["add", "auth.rs"]);
    repo.git_in_ok(&auth, &["commit", "-q", "-m", "auth"]);
    repo.gd_in_ok(
        &auth,
        &[
            "review",
            "--agent",
            "reviewer",
            "--verdict",
            "request-changes",
            "--summary",
            "needs docs before merge",
        ],
    );
    let merge = repo.git(&["merge", "--no-ff", "--no-edit", "feat/auth"]);
    assert!(!merge.status.success());
    let text = both(&merge);
    assert!(
        text.contains("Merge Blocked")
            && text.contains("REQUEST_CHANGES — \"needs docs before merge\""),
        "{text}"
    );
    let v = repo.json_any(&["gate", "--mode", "merge", "--source", "feat/auth"]);
    assert_eq!(v["blocking_reviews"][0]["agent"], "reviewer");
    assert_eq!(v["source"]["branch"], "feat/auth");
    repo.git_ok(&["merge", "--abort"]);
    repo.gd_in_ok(
        &auth,
        &[
            "review",
            "--agent",
            "reviewer",
            "--verdict",
            "approve",
            "--summary",
            "ok now",
        ],
    );
    repo.git_ok(&["merge", "--no-ff", "--no-edit", "feat/auth"]);
    assert!(repo.dir.join("auth.rs").is_file());
}

// ───────────────────────────── status / list: sign-off matrix ─────────────────────────────

#[test]
fn status_and_list_render_the_signoff_matrix() {
    let repo = TestRepo::new("matrix");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "硬编码密钥",
    ]));
    repo.gd_ok(&[
        "edit",
        &id,
        "--agent",
        "security",
        "--body",
        "禁止硬编码 Stripe 密钥，请改用环境变量读取。",
    ]);
    repo.gd_ok(&[
        "review",
        "--agent",
        "security",
        "--verdict",
        "request-changes",
        "--summary",
        "存在硬编码密钥隐患，修复后请通知我复审。",
    ]);
    repo.gd_ok(&[
        "review",
        "--agent",
        "architect",
        "--verdict",
        "approve",
        "--summary",
        "模块解耦合理，接口定义符合领域规范，LGTM！",
    ]);
    repo.gd_ok(&[
        "review",
        "--agent",
        "perf-bot",
        "--verdict",
        "approve-with-comments",
        "--summary",
        "整体性能达标，有 2 处小优化建议。",
    ]);
    repo.gd_ok(&[
        "review",
        "--agent",
        "pm",
        "--verdict",
        "comment",
        "--summary",
        "阶段性记录",
    ]);
    let st = repo.gd_ok(&["status"]);
    assert!(
        st.starts_with("=== Review Summary (Worktree: main) ==="),
        "{st}"
    );
    // `[agent]` padded to the widest name, verdict in a 22-column field, then "summary"
    let line = |icon: &str, agent: &str, verdict: &str, summary: &str| {
        let pad = " ".repeat("architect".len() - agent.len() + 2);
        format!("{icon} [{agent}]{pad}{verdict:<22}\"{summary}")
    };
    // (summaries longer than the 80-column budget end with `…`, so match prefixes)
    assert!(
        st.contains(&line("✅", "architect", "APPROVED", "模块解耦合理，接口")),
        "{st}"
    );
    assert!(
        st.contains(&line(
            "❌",
            "security",
            "REQUEST_CHANGES",
            "存在硬编码密钥隐患，修复后请通知我复审"
        )),
        "{st}"
    );
    assert!(
        st.contains(&line(
            "💬",
            "perf-bot",
            "APPROVE_WITH_COMMENTS",
            "整体性能达标，有 2 处小优化建议。"
        )),
        "{st}"
    );
    assert!(
        st.contains(&line("💬", "pm", "COMMENT", "阶段性记录")),
        "{st}"
    );
    assert!(
        st.contains("Gate: BLOCKED — 1 blocking thread(s), 1 agent(s) requesting changes"),
        "{st}"
    );
    assert!(st.contains("=== Inline Threads (1 Open) ==="), "{st}");
    assert!(st.contains("🤖 [security] (edited) 禁止硬编码"), "{st}");
    // truncated matrix lines fill the 80-column budget (✅/❌ count as two columns in the crate)
    let truncated: Vec<&str> = st
        .lines()
        .filter(|l| l.starts_with("✅") || l.starts_with("❌") || l.starts_with("💬"))
        .filter(|l| l.ends_with('…'))
        .collect();
    assert!(!truncated.is_empty(), "{st}");
    for line in truncated {
        assert!(
            (79..=80).contains(&unicode_width(line)),
            "{line:?} = {}",
            unicode_width(line)
        );
    }
    // `list` carries the same header once reviews exist
    let list = repo.gd_ok(&["list"]);
    assert!(
        list.starts_with("=== Review Summary (Worktree: main) ==="),
        "{list}"
    );
    assert!(list.contains("=== Inline Threads (1 Open) ==="), "{list}");
    let v = repo.json(&["list"]);
    assert_eq!(v["reviews"].as_array().unwrap().len(), 4);
    assert_eq!(v["worktree"], "main");
    let v = repo.json(&["status"]);
    assert_eq!(v["reviews"].as_array().unwrap().len(), 4);
    assert_eq!(v["gate"]["ok"], false);
    assert_eq!(v["threads"].as_array().unwrap().len(), 1);
    // empty matrix when nothing was reviewed
    let repo2 = TestRepo::new("matrix-empty");
    let st = repo2.gd_ok(&["status"]);
    assert!(
        st.contains("(no reviews yet)") && st.contains("Gate: PASS"),
        "{st}"
    );
    assert!(
        !repo2.gd_ok(&["list"]).contains("Review Summary"),
        "list stays plain without reviews"
    );
}

#[test]
fn list_awaiting_reply_from_filters_whose_turn_it_is() {
    let repo = TestRepo::new("awaiting");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    repo.gd_ok(&["add", "src/pay.rs:4", "--agent", "security", "--body", "q1"]);
    repo.gd_ok(&["add", "src/pay.rs:1", "--agent", "security", "--body", "q2"]);
    let id_q1 = thread_id_by_body(&repo, "q1");
    let id_q2 = thread_id_by_body(&repo, "q2");
    assert_eq!(
        repo.json(&["list", "--awaiting-reply-from", "security"])["total"],
        0,
        "nobody replied yet"
    );
    repo.gd_ok(&["reply", &id_q1, "--agent", "coder", "--body", "a1"]);
    let v = repo.json(&["list", "--awaiting-reply-from", "security"]);
    assert_eq!(v["total"], 1, "{v}");
    assert_eq!(v["threads"][0]["id"], id_q1);
    assert_eq!(
        repo.json(&["list", "--awaiting-reply-from", "coder"])["total"],
        0,
        "coder spoke last"
    );
    assert_eq!(
        repo.json(&["list", "--awaiting-reply-from", "architect"])["total"],
        0,
        "never took part"
    );
    repo.gd_ok(&["reply", &id_q1, "--agent", "security", "--body", "r2"]);
    assert_eq!(
        repo.json(&["list", "--awaiting-reply-from", "coder"])["total"],
        1
    );
    assert_eq!(
        repo.json(&["list", "--awaiting-reply-from", "security"])["total"],
        0
    );
    assert!(repo
        .gd_ok(&["list", "--awaiting-reply-from", "coder"])
        .contains("src/pay.rs:4"));
    let _ = id_q2;
}

#[test]
fn reply_on_outdated_thread_is_a_footnote() {
    let repo = TestRepo::new("outdated-reply");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "hardcoded key",
    ]));
    // the coder fixes the code first …
    repo.write(
        "src/pay.rs",
        &PAY_RS.replace(
            "let key = \"sk_test_mock_key_for_local_ut\";",
            "let key = std::env::var(\"KEY\").unwrap();",
        ),
    );
    // … and then explains: allowed, but the thread stays OUTDATED and never re-blocks
    let out = repo.gd_ok(&[
        "reply",
        &id,
        "--agent",
        "coder",
        "--body",
        "已改用环境变量读取",
    ]);
    assert!(
        out.contains("OUTDATED") && out.contains("footnote"),
        "{out}"
    );
    let v = repo.json(&["list", "--all"]);
    assert_eq!(v["threads"][0]["status"], "OUTDATED");
    assert_eq!(v["threads"][0]["replies"].as_array().unwrap().len(), 1);
    assert_eq!(
        repo.json(&["list"])["total"],
        0,
        "still hidden from the open list"
    );
    repo.git_ok(&["add", "src/pay.rs"]);
    assert_eq!(
        repo.gd(&["gate", "--mode", "commit"]).status.code(),
        Some(0)
    );
    // closing an OUTDATED thread is still a no-op error
    assert_eq!(
        repo.gd(&["close", &id, "--agent", "security"])
            .status
            .code(),
        Some(2)
    );
    // reopening revives it with the footnote intact
    repo.gd_ok(&[
        "reopen",
        &id,
        "--agent",
        "security",
        "--body",
        "one more check",
    ]);
    let v = repo.json(&["list"]);
    assert_eq!(v["threads"][0]["status"], "OPEN");
    assert_eq!(v["threads"][0]["replies"].as_array().unwrap().len(), 2);
}

#[test]
fn merge_gate_against_the_current_worktree_does_not_deadlock() {
    // Regression: `--source <current branch>` used to take the store lock twice and hang the hook.
    let repo = TestRepo::new("self-merge");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "sec",
        "--severity",
        "blocking",
        "--body",
        "x",
    ]);
    let branch = repo
        .git_ok(&["branch", "--show-current"])
        .trim()
        .to_string();
    for source in [branch.as_str(), ".", repo.dir.to_str().unwrap()] {
        let o = std::thread::spawn({
            let dir = repo.dir.clone();
            let source = source.to_string();
            move || {
                std::process::Command::new(BIN)
                    .args(["gate", "--mode", "merge", "--source", &source, "--json"])
                    .current_dir(&dir)
                    .env("GIT_DISCUSS_LANG", "en")
                    .output()
                    .expect("spawn")
            }
        })
        .join()
        .expect("thread");
        // the current worktree does hold a blocking thread, so the gate *reports* it — but it returns
        assert_eq!(
            o.status.code(),
            Some(1),
            "{source}: {}{}",
            stdout(&o),
            stderr(&o)
        );
        assert_eq!(
            parse_json(&o)["blocking"].as_array().unwrap().len(),
            1,
            "{source}"
        );
    }
}

#[test]
fn worktree_can_be_selected_with_c() {
    let repo = TestRepo::new("worktree-c");
    repo.gd_ok(&["init"]);
    let base = repo.dir.parent().unwrap().to_path_buf();
    let auth = base.join("wt-auth");
    repo.git_ok(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feat/auth",
        auth.to_str().unwrap(),
    ]);
    std::fs::create_dir_all(auth.join("src")).unwrap();
    std::fs::write(auth.join("src/login.rs"), "pub fn login() {}\n").unwrap();

    // `git -C <worktree> discuss …` from an unrelated cwd
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let path = path_with_bin(); // `git -C … discuss` must find the binary under test
    let run_in = |cwd: &std::path::Path, program: &str, args: &[&str]| {
        let mut c = std::process::Command::new(program);
        c.args(args)
            .current_dir(cwd)
            .env("GIT_DISCUSS_LANG", "en")
            .env("NO_COLOR", "1")
            .env("PATH", &path);
        c.output().unwrap()
    };
    let o = run_in(
        &elsewhere,
        "git",
        &[
            "-C",
            auth.to_str().unwrap(),
            "discuss",
            "add",
            "src/login.rs:1",
            "--agent",
            "sec",
            "--severity",
            "blocking",
            "--body",
            "hash passwords",
        ],
    );
    assert!(o.status.success(), "{}", both(&o));
    assert!(
        stdout(&o).contains("on src/login.rs:1 (untracked)"),
        "{}",
        stdout(&o)
    );
    // the bare binary (and therefore `npx git-discuss -C …`) accepts the same flag
    let o = run_in(
        &elsewhere,
        BIN,
        &[
            "-C",
            auth.to_str().unwrap(),
            "add",
            "src/login.rs:1",
            "--agent",
            "arch",
            "--body",
            "docs",
        ],
    );
    assert!(o.status.success(), "{}", both(&o));
    let o = run_in(
        &elsewhere,
        BIN,
        &["-C", auth.to_str().unwrap(), "status", "--json"],
    );
    let v = parse_json(&o);
    assert_eq!(v["worktree"], "wt-auth");
    assert_eq!(v["gate"]["blocking_threads"].as_array().unwrap().len(), 1);
    // the main worktree is untouched, and `-C .` from inside a worktree is a no-op
    assert_eq!(repo.json(&["list"])["total"], 0);
    let o = run_in(&auth, BIN, &["-C", ".", "list", "--json"]);
    assert_eq!(parse_json(&o)["total"], 2);
    // the merge gate is the one cross-worktree command: it lives in the *target* worktree
    let o = run_in(
        &repo.dir,
        BIN,
        &[
            "-C",
            repo.dir.to_str().unwrap(),
            "gate",
            "--mode",
            "merge",
            "--source",
            "feat/auth",
        ],
    );
    assert_eq!(o.status.code(), Some(1));
    // a bogus directory fails clearly
    let o = run_in(
        &elsewhere,
        BIN,
        &["-C", base.join("nope").to_str().unwrap(), "list"],
    );
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("-C"), "{}", stderr(&o));
}

// ───────────────────────────── no git: standalone workspace & unmanaged files ─────────────────────────────

/// A bare directory (no git at all) from which git-discuss is driven by hand.
struct PlainDir {
    dir: PathBuf,
}

impl PlainDir {
    fn new(name: &str) -> PlainDir {
        let base = std::env::temp_dir().join(format!(
            "git-discuss-plain-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dir = base.join("notes-project");
        std::fs::create_dir_all(&dir).unwrap();
        PlainDir { dir }
    }
    fn write(&self, rel: &str, content: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    fn run_in(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        let mut c = std::process::Command::new(BIN);
        c.args(args)
            .current_dir(cwd)
            .env("GIT_DISCUSS_LANG", "en")
            .env("NO_COLOR", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        c.output().unwrap()
    }
    fn gd(&self, args: &[&str]) -> std::process::Output {
        self.run_in(&self.dir, args)
    }
    fn gd_ok(&self, args: &[&str]) -> String {
        let o = self.gd(args);
        assert!(
            o.status.success(),
            "git-discuss {} failed: {}",
            args.join(" "),
            stderr(&o)
        );
        stdout(&o)
    }
    fn json(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        parse_json(&self.gd(&full))
    }
    fn json_any(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        parse_json(&self.gd(&full))
    }
    fn workspace(&self) -> PathBuf {
        self.dir.join(".git-discuss")
    }
}

impl Drop for PlainDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.dir.parent().unwrap());
    }
}

#[test]
fn standalone_workspace_works_without_git() {
    let plain = PlainDir::new("standalone");
    let notes = "meeting notes\n- item a\n- item b\n";
    plain.write("docs/notes.md", notes);

    // Without git and without `init` there is nowhere to persist: a clear hint, nothing created.
    let o = plain.gd(&["list"]);
    assert_eq!(o.status.code(), Some(2));
    let err = stderr(&o);
    assert!(
        err.contains("no .git-discuss workspace") && err.contains("git discuss init"),
        "{err}"
    );
    assert!(!plain.workspace().exists());

    // `init` creates the standalone workspace; no git, no hooks, no stray files.
    let out = plain.gd_ok(&["init"]);
    assert!(
        out.contains("standalone workspace") && out.contains("no hooks installed"),
        "{out}"
    );
    assert!(plain.workspace().join("snapshots").is_dir());
    assert!(!plain.dir.join(".git").exists());
    let v = plain.json(&["init"]);
    assert_eq!(v["standalone"], true);
    assert!(v["hooks"].is_null());
    assert_eq!(plain.gd(&["uninstall"]).status.code(), Some(2));

    // Threads, replies, edits and verdicts all work the same.
    let id = id_of(&plain.gd_ok(&[
        "add",
        "docs/notes.md:2",
        "--agent",
        "reviewer",
        "--severity",
        "blocking",
        "--body",
        "item a is wrong",
    ]));
    assert!(plain
        .gd_ok(&[
            "add",
            "docs/notes.md:3",
            "--agent",
            "reviewer",
            "--body",
            "expand b"
        ])
        .contains("(unmanaged)"));
    plain.gd_ok(&["reply", &id, "--agent", "author", "--body", "fixed below"]);
    plain.gd_ok(&[
        "edit",
        &id,
        "--agent",
        "reviewer",
        "--severity",
        "warning",
        "--body",
        "item a: typo",
    ]);
    plain.gd_ok(&[
        "review",
        "--agent",
        "reviewer",
        "--verdict",
        "request-changes",
        "--summary",
        "needs a decision",
    ]);

    let st = plain.json(&["status"]);
    assert_eq!(st["worktree"], "notes-project");
    assert_eq!(st["gate"]["ok"], false);
    assert_eq!(st["gate"]["blocking_reviews"][0]["agent"], "reviewer");

    // No index in a standalone workspace: the commit gate counts every open blocking thread,
    // plus request-changes verdicts, and is meant to be run by hand.
    plain.gd_ok(&[
        "add",
        "docs/notes.md:1",
        "--agent",
        "auditor",
        "--severity",
        "blocking",
        "--body",
        "title",
    ]);
    let o = plain.gd(&["gate", "--mode", "commit"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stdout(&o).contains("in this workspace"), "{}", stdout(&o));
    let v = plain.json_any(&["gate", "--mode", "commit"]);
    assert_eq!(v["blocking"].as_array().unwrap().len(), 1);
    assert_eq!(v["blocking_reviews"].as_array().unwrap().len(), 1);
    let title_thread = {
        let all = plain.json(&["list", "--all"]);
        all["threads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["author"] == "auditor")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    plain.gd_ok(&[
        "close",
        &title_thread,
        "--agent",
        "auditor",
        "--resolution",
        "resolved",
    ]);
    let o = plain.gd(&["gate", "--mode", "commit"]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "request-changes still blocks: {}",
        stdout(&o)
    );
    plain.gd_ok(&[
        "review",
        "--agent",
        "reviewer",
        "--verdict",
        "approve",
        "--summary",
        "ok",
    ]);
    let o = plain.gd(&["gate", "--mode", "commit"]);
    assert_eq!(o.status.code(), Some(0), "{}", both(&o));
    assert!(
        stdout(&o).contains("no blocking threads in this workspace"),
        "{}",
        stdout(&o)
    );

    // Anchoring is content-based, so line drift reconciles without git too.
    plain.write("docs/notes.md", &format!("# heading\n\n{notes}"));
    let v = plain.json(&["list"]);
    let a = v["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["author"] == "reviewer" && t["body"] == "expand b")
        .unwrap();
    assert_eq!(a["location"], "docs/notes.md:5");
    assert_eq!(a["status"], "OPEN");

    // Discovery walks up from subdirectories and `-C` works from unrelated places.
    let sub = plain.dir.join("docs");
    let o = plain.run_in(&sub, &["list", "--json"]);
    assert_eq!(parse_json(&o)["worktree"], "notes-project");
    let elsewhere = plain.dir.parent().unwrap().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let o = plain.run_in(&elsewhere, &["list"]);
    assert_eq!(
        o.status.code(),
        Some(2),
        "sibling directory without a workspace is rejected"
    );
    let o = plain.run_in(
        &elsewhere,
        &["-C", plain.dir.to_str().unwrap(), "list", "--json"],
    );
    assert_eq!(parse_json(&o)["total"], 2);

    // Cross-workspace merge gate by path (branch names need git).
    let other = PlainDir::new("standalone-other");
    other.write("readme.md", "x\n");
    other.gd_ok(&["init"]);
    let o = plain.run_in(
        &plain.dir,
        &[
            "-C",
            plain.dir.to_str().unwrap(),
            "gate",
            "--mode",
            "merge",
            "--source",
            other.dir.to_str().unwrap(),
        ],
    );
    assert_eq!(o.status.code(), Some(0), "{}", both(&o));
    assert_eq!(
        plain
            .gd(&["gate", "--mode", "merge", "--source", "main"])
            .status
            .code(),
        Some(2)
    );

    // Everything lived in `.git-discuss/`: removing it disposes of every trace.
    assert_eq!(
        std::fs::read_dir(&plain.dir).unwrap().count(),
        2,
        "only docs/ and .git-discuss/ exist"
    );
    std::fs::remove_dir_all(plain.workspace()).unwrap();
    assert_eq!(plain.gd(&["list"]).status.code(), Some(2));
}

#[test]
fn ignored_and_outside_files_inside_a_git_repo() {
    let repo = TestRepo::new("unmanaged");
    repo.gd_ok(&["init"]);
    repo.write(".gitignore", "secret.env\n");
    repo.write("secret.env", "TOKEN=abc\n");
    repo.git_ok(&["add", ".gitignore"]);
    repo.git_ok(&["commit", "-q", "-m", "gitignore"]);
    // a file git refuses to track is still discussable
    let out = repo.gd_ok(&[
        "add",
        "secret.env:1",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "token in repo",
    ]);
    assert!(out.contains("(ignored)"), "{out}");
    // a file outside the work tree is stored relative to the root and stays reconcilable
    let outside = repo.dir.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "hello\nworld\n").unwrap();
    let out = repo.gd_ok(&[
        "add",
        "../outside.txt:2",
        "--agent",
        "reviewer",
        "--body",
        "typo",
    ]);
    assert!(out.contains("on ../outside.txt:2 (unmanaged)"), "{out}");
    let v = repo.json(&["list", "--file", "../outside.txt"]);
    assert_eq!(v["total"], 1);
    assert_eq!(v["threads"][0]["file"], "../outside.txt");
    std::fs::write(&outside, "hello\nWorld\n").unwrap();
    assert_eq!(
        repo.json(&["list", "--all"])["threads"][0]["status"],
        "OUTDATED"
    );
    // the commit gate only looks at staged files, so neither of these blocks anything
    repo.git_ok(&["add", "secret.env", "-f"]);
    let o = repo.gd(&["gate", "--mode", "commit"]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "secret.env is staged and blocking"
    );
}

// ───────────────────────────── review rv_5JA2YW: fail-open hook, honest reopen ─────────────────────────────

#[test]
fn hook_fails_open_while_the_store_is_locked() {
    let repo = TestRepo::new("lock-fail-open");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    repo.git_ok(&["add", "src/pay.rs"]);

    // Hold the store lock from this process, exactly like a stuck `list` would.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(repo.discuss_dir().join(".lock"))
        .unwrap();
    lock.lock().unwrap();

    // The hook must never break a commit because of a tool problem: warn, fail open, exit 0.
    let started = std::time::Instant::now();
    let o = {
        let mut c = std::process::Command::new(BIN);
        c.args(["hook", "pre-commit"])
            .current_dir(&repo.dir)
            .env("GIT_DISCUSS_LOCK_TIMEOUT_MS", "200")
            .env("GIT_DISCUSS_LANG", "en");
        c.output().unwrap()
    };
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "must not stall the commit"
    );
    assert_eq!(o.status.code(), Some(0), "{}", both(&o));
    assert!(
        stderr(&o).contains("failed open") && stderr(&o).contains("locked"),
        "{}",
        stderr(&o)
    );

    // Interactive commands still surface the contention instead of pretending nothing is wrong.
    let o = {
        let mut c = std::process::Command::new(BIN);
        c.args(["list"])
            .current_dir(&repo.dir)
            .env("GIT_DISCUSS_LOCK_TIMEOUT_MS", "200")
            .env("GIT_DISCUSS_LANG", "en");
        c.output().unwrap()
    };
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("locked"), "{}", stderr(&o));

    // End to end: `git commit` goes through while the lock is held (the hook inherits the timeout).
    let commit = repo.git_with_env(
        &["commit", "-q", "-m", "wip"],
        &[("GIT_DISCUSS_LOCK_TIMEOUT_MS", "200")],
    );
    assert!(commit.status.success(), "{}", both(&commit));
    assert_eq!(repo.git_ok(&["log", "--oneline"]).lines().count(), 2);

    drop(lock);
    assert_eq!(
        repo.gd(&["hook", "pre-commit"]).status.code(),
        Some(0),
        "hook works normally once the lock is free"
    );
}

#[test]
fn reopen_refuses_when_the_anchor_no_longer_exists() {
    let repo = TestRepo::new("reopen-refuse");
    repo.gd_ok(&["init"]);
    let text = "l1\nl2\nl3\nl4\nl5\n";
    repo.write("f.txt", text);
    let id = id_of(&repo.gd_ok(&["add", "f.txt:4-5", "--agent", "sec", "--body", "range"]));

    // The anchored lines disappear: OUTDATED, and `reopen` must not pretend to revive it.
    repo.write("f.txt", "l1\nl2\nl3\n");
    assert_eq!(
        repo.json(&["list", "--all"])["threads"][0]["status"],
        "OUTDATED"
    );
    let o = repo.gd(&["reopen", &id, "--agent", "human"]);
    assert_eq!(o.status.code(), Some(2));
    let err = stderr(&o);
    assert!(
        err.contains("only 3 line(s)") && err.contains("4-5") && err.contains("git discuss add"),
        "{err}"
    );
    assert_eq!(
        repo.json(&["list", "--all"])["threads"][0]["status"],
        "OUTDATED",
        "no state change"
    );
    assert!(
        !repo.events().iter().any(|e| e["type"] == "reopen"),
        "no reopen event was written"
    );

    std::fs::remove_file(repo.dir.join("f.txt")).unwrap();
    let o = repo.gd(&["reopen", &id, "--agent", "human"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("no longer exists"), "{}", stderr(&o));

    // Once the range exists again the reopen is real: OPEN and re-anchored on the current file.
    repo.write("f.txt", text);
    repo.gd_ok(&[
        "reopen",
        &id,
        "--agent",
        "human",
        "--body",
        "lines are back",
    ]);
    let v = repo.json(&["list"]);
    assert_eq!(v["threads"][0]["status"], "OPEN");
    assert_eq!(v["threads"][0]["location"], "f.txt:4-5");
}

#[test]
fn show_history_prints_the_full_shifted_range() {
    let repo = TestRepo::new("history-range");
    repo.gd_ok(&["init"]);
    repo.write("f.txt", "a\nb\nc\nd\n");
    let id = id_of(&repo.gd_ok(&["add", "f.txt:2-3", "--agent", "sec", "--body", "range"]));
    repo.write("f.txt", "x\ny\na\nb\nc\nd\n");
    let show = repo.gd_ok(&["show", &id]);
    assert!(
        show.contains("shifted ") && show.contains(":2-3 -> ") && show.contains(":4-5"),
        "{show}"
    );
    let id2 = id_of(&repo.gd_ok(&["add", "f.txt:4", "--agent", "sec", "--body", "single"]));
    repo.write("f.txt", "z\nx\ny\na\nb\nc\nd\n");
    let show = repo.gd_ok(&["show", &id2]);
    assert!(
        show.contains("shifted ") && show.contains(":4 -> ") && show.contains(":5 "),
        "{show}"
    );
}

#[test]
fn show_review_by_id_including_superseded_ones() {
    let repo = TestRepo::new("show-review");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    let id = id_of(&repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "sec",
        "--severity",
        "blocking",
        "--body",
        "x",
    ]));
    let out = repo.gd_ok(&[
        "review",
        "--agent",
        "sec",
        "--verdict",
        "request-changes",
        "--summary",
        "first pass\n\nline 2 of summary",
    ]);
    let rv = out
        .split('[')
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .to_string();
    repo.gd_ok(&[
        "review",
        "--agent",
        "sec",
        "--verdict",
        "approve",
        "--summary",
        "second pass",
    ]);

    // the superseded request-changes is still addressable, with its threads and successor
    let show = repo.gd_ok(&["show", &rv]);
    assert!(show.contains(&format!("Review {rv}")), "{show}");
    assert!(
        show.contains("REQUEST_CHANGES") && show.contains("superseded by"),
        "{show}"
    );
    assert!(
        show.contains("first pass") && show.contains("line 2 of summary"),
        "{show}"
    );
    assert!(
        show.contains(&format!("{id}  src/pay.rs:4")) && show.contains("[OPEN]"),
        "{show}"
    );
    assert!(
        show.contains("other reviews by this agent") && show.contains("APPROVED"),
        "{show}"
    );
    for line in show.lines().filter(|l| {
        l.starts_with('│') || l.starts_with('╭') || l.starts_with('├') || l.starts_with('╰')
    }) {
        assert_eq!(unicode_width(line), 80, "{line:?}");
    }
    let v = repo.json(&["show", &rv]);
    assert_eq!(v["verdict"], "request-changes");
    assert_eq!(v["standing"], false);
    assert_eq!(v["superseded_by"]["verdict"], "approve");
    assert_eq!(v["threads"][0]["id"], id);
    assert_eq!(v["agent_reviews"].as_array().unwrap().len(), 2);
    // prefix lookup, and the standing one reports no successor
    assert!(repo.gd_ok(&["show", &rv[..6]]).contains("first pass"));
    let v = repo.json(&["show", &rv[..6]]);
    assert!(!v["superseded_by"].is_null());
    let standing = v["superseded_by"]["id"].as_str().unwrap().to_string();
    let v = repo.json(&["show", &standing]);
    assert_eq!(v["standing"], true);
    assert!(v["superseded_by"].is_null());
    assert_eq!(repo.gd(&["show", "rv_NOPE"]).status.code(), Some(2));
}

// ───────────────────────────── --markdown: agent-first output ─────────────────────────────

#[test]
fn markdown_output_for_agents() {
    let repo = TestRepo::new("markdown");
    repo.gd_ok(&["init"]);
    repo.write("src/pay.rs", PAY_RS);
    repo.git_ok(&["add", "src/pay.rs"]);

    // add --markdown prints the created thread in markdown
    let md = repo.gd_ok(&[
        "add",
        "src/pay.rs:4",
        "--agent",
        "security",
        "--severity",
        "blocking",
        "--body",
        "硬编码密钥",
        "--markdown",
    ]);
    assert!(
        md.contains("### th_") && md.contains("· src/pay.rs:4 · OPEN · blocking"),
        "{md}"
    );
    assert!(md.contains("- author: **security**"), "{md}");
    assert!(
        md.contains("```\n    4 >     let key = \"sk_test_mock_key_for_local_ut\";\n```"),
        "{md}"
    );
    assert!(md.contains("> **🤖 security** · "), "{md}");
    let id = {
        let v = repo.json(&["list"]);
        v["threads"][0]["id"].as_str().unwrap().to_string()
    };

    // reply --markdown nests floors and exposes the comment id for `edit cm_…`
    let md = repo.gd_ok(&[
        "reply",
        &id,
        "--agent",
        "coder",
        "--body",
        "这是单元测试专用 mock key",
        "--markdown",
    ]);
    assert!(md.contains("> > **🤖 coder** (`cm_"), "{md}");
    let cm = repo.json(&["show", &id])["replies"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let md = repo.gd_ok(&[
        "edit",
        &cm,
        "--agent",
        "coder",
        "--body",
        "补充说明",
        "--markdown",
    ]);
    assert!(
        md.contains("> > **🤖 coder** (`cm_") && md.contains("_(edited)_"),
        "{md}"
    );

    // review --markdown
    let md = repo.gd_ok(&[
        "review",
        "--agent",
        "security",
        "--verdict",
        "request-changes",
        "--summary",
        "第一轮\n\n请修复",
        "--markdown",
    ]);
    assert!(
        md.starts_with("## Review rv_") && md.contains("— REQUEST_CHANGES"),
        "{md}"
    );
    assert!(
        md.contains("- status: **current**") && md.contains("### Summary\n\n第一轮\n\n请修复"),
        "{md}"
    );
    assert!(
        md.contains("| Thread | Location | Severity | Status | Author |")
            && md.contains(&format!(
                "| `{id}` | src/pay.rs:4 | blocking | OPEN | security |"
            )),
        "{md}"
    );
    assert!(
        md.contains("**Gate still blocked** by request-changes from: security."),
        "{md}"
    );

    // status --markdown: table, gate, threads
    let md = repo.gd_ok(&["status", "--markdown"]);
    assert!(
        md.contains("## Review Summary — Worktree: main")
            && md.contains("| Agent | Verdict | Review | Updated | Threads | Summary |"),
        "{md}"
    );
    assert!(md.contains("| security | REQUEST_CHANGES | `rv_"), "{md}");
    assert!(
        md.contains("## Commit gate: BLOCKED")
            && md.contains("Blocking threads (1):")
            && md.contains("Reviewers still requesting changes (1):"),
        "{md}"
    );
    assert!(
        md.contains("How to unblock:")
            && md.contains(&format!("`git discuss close {id} --agent <name>")),
        "{md}"
    );
    assert!(
        md.contains("## Inline Threads (1 open)")
            && md.contains(&format!(
                "- `{id}` · src/pay.rs:4 · OPEN · blocking · by security · 1 floor(s)"
            )),
        "{md}"
    );

    // gate --markdown keeps exit code 1 and explains the block
    let o = repo.gd(&["gate", "--mode", "commit", "--markdown"]);
    assert_eq!(o.status.code(), Some(1));
    let md = stdout(&o);
    assert!(
        md.contains("## Commit gate: BLOCKED")
            && md.contains(&format!("- `{id}` · src/pay.rs:4 · blocking · security")),
        "{md}"
    );

    // list --markdown: table + sections; --json is rejected alongside
    let md = repo.gd_ok(&["list", "--markdown"]);
    assert!(
        md.contains("## Inline Threads (1 open, 1 total)") && md.contains("### th_"),
        "{md}"
    );
    assert_eq!(
        repo.gd(&["list", "--markdown", "--json"]).status.code(),
        Some(2)
    );

    // show --markdown: code context, edits, anchor history, reviews
    repo.write("src/pay.rs", &format!("# header\n{}", PAY_RS));
    let md = repo.gd_ok(&["show", &id, "--markdown"]);
    assert!(
        md.contains("### Edits") && md.contains(&format!("- `{cm}` · ")),
        "{md}"
    );
    assert!(
        md.contains("### Anchor history") && md.contains("shifted "),
        "{md}"
    );
    assert!(
        md.contains("    2   use std::env;")
            && md.contains("    5 >     let key = \"sk_test_mock_key_for_local_ut\";"),
        "{md}"
    );
    let rv = repo.json(&["status"])["reviews"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let md = repo.gd_ok(&["show", &rv, "--markdown"]);
    assert!(
        md.contains(&format!("## Review {rv} — REQUEST_CHANGES")) && md.contains("- threads: 1"),
        "{md}"
    );
    // no reviews yet → explicit placeholder
    let plain = PlainDir::new("markdown-plain");
    plain.write("a.md", "x\n");
    plain.gd_ok(&["init"]);
    assert!(plain
        .gd_ok(&["status", "--markdown"])
        .contains("_No reviews yet._"));
    assert!(plain
        .gd_ok(&["status", "--markdown"])
        .contains("## Commit gate: PASS"));
}
