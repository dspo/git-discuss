//! `gate --mode commit|merge` — the commit/merge gate.
//!
//! Pass condition (both must hold):
//!   1. no OPEN `blocking` inline threads (staged files for commit, the source worktree for merge);
//!   2. no agent whose *latest decisive* review is `request-changes`.
//!
//! Git runs `pre-merge-commit` *before* writing `MERGE_HEAD`, so the merge source is
//! identified by content: the auto-merged tree (`AUTO_MERGE` / index) must equal
//! `git merge-tree --write-tree HEAD <candidate>`. `MERGE_HEAD` is used when it exists
//! (`git commit` concluding a conflicted merge, or manual runs).

use std::path::Path;

use crate::cli::Mode;
use crate::commands::{gating_reviews, gating_threads, load_state, print_card, read_code, Ctx};
use crate::error::{Error, Result};
use crate::git::{self, Worktree};
use crate::model::{Review, Thread};
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct MergeSource {
    pub worktree: Worktree,
    pub branch: String,
    pub detected_via: &'static str,
}

/// What blocks the gate right now.
#[derive(Debug, Default)]
pub struct Blocked<'a> {
    pub threads: Vec<&'a Thread>,
    pub reviews: Vec<&'a Review>,
}

impl Blocked<'_> {
    fn is_empty(&self) -> bool {
        self.threads.is_empty() && self.reviews.is_empty()
    }
}

pub fn run(ctx: &Ctx, mode: Mode, source: Option<&str>, strict: bool, quiet: bool) -> Result<i32> {
    match mode {
        Mode::Commit => commit_gate(ctx, strict, quiet),
        Mode::Merge => merge_gate(ctx, source, strict, quiet),
    }
}

fn commit_gate(ctx: &Ctx, strict: bool, quiet: bool) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    // Inside git the gate looks at staged files; a standalone workspace has no index,
    // so every open blocking thread counts.
    let staged = if ctx.repo.standalone {
        None
    } else {
        Some(git::staged_files(ctx.repo.work_tree()?)?)
    };
    let scope = if ctx.repo.standalone {
        ctx.lang.t("in this workspace", "本工作区内").to_string()
    } else {
        ctx.lang.t("on staged files", "暂存文件上").to_string()
    };
    let blocked = Blocked {
        threads: gating_threads(&state.threads, staged.as_deref(), strict),
        reviews: gating_reviews(&state.threads),
    };
    let scope_for_msg = scope.clone();
    let code = report(
        ctx,
        "commit",
        quiet,
        &blocked,
        None,
        |n_threads, n_reviews| commit_blocked_msg(ctx, n_threads, n_reviews, &scope_for_msg),
        || {
            ctx.lang
                .t(
                    &format!("Commit gate passed: no blocking threads {scope}."),
                    &format!("Commit 门禁通过：{scope}没有未解决的 blocking 批注。"),
                )
                .to_string()
        },
    )?;
    if code != 0 {
        return Ok(code);
    }
    if ctx.repo.standalone {
        return Ok(0);
    }
    // `git commit` that concludes a conflicted merge also honours the merge gate.
    if git::git_dir_file(&ctx.repo, "MERGE_HEAD").is_some() {
        if let Some(src) = detect_source(ctx)? {
            return check_merge_source(ctx, &src, strict, quiet);
        }
    }
    Ok(0)
}

fn merge_gate(ctx: &Ctx, source: Option<&str>, strict: bool, quiet: bool) -> Result<i32> {
    let _ = load_state(&ctx.repo, &ctx.store);
    let src = match source {
        Some(s) => Some(resolve_source(ctx, s)?),
        None => detect_source(ctx)?,
    };
    let Some(src) = src else {
        if ctx.json {
            print_json("merge", &Blocked::default(), None)?;
        } else if !quiet {
            println!(
                "{}",
                ctx.lang.t(
                    "Merge gate passed: no worktree holds the merge source (nothing to check).",
                    "Merge 门禁通过：没有 worktree 承载待合并来源（无需检查）。"
                )
            );
        }
        return Ok(0);
    };
    check_merge_source(ctx, &src, strict, quiet)
}

fn check_merge_source(ctx: &Ctx, src: &MergeSource, strict: bool, quiet: bool) -> Result<i32> {
    let src_repo = crate::git::Repo::discover_from(&src.worktree.path, None)?;
    // `--source` may name the current worktree: never take its lock twice, reuse our own store.
    let same_repo = same_git_dir(&src_repo.git_dir, &ctx.repo.git_dir);
    let state = if same_repo {
        load_state(&ctx.repo, &ctx.store)?
    } else {
        let src_store = Store::open(&src_repo, false)?;
        load_state(&src_repo, &src_store)?
    };
    let blocked = Blocked {
        threads: gating_threads(&state.threads, None, strict),
        reviews: gating_reviews(&state.threads),
    };
    let path = src.worktree.path.display().to_string();
    let branch = src.branch.clone();
    report(
        ctx,
        "merge",
        quiet,
        &blocked,
        Some(src),
        |n_threads, n_reviews| {
            let scope_en = format!("in worktree `{path}` ({branch})");
            let scope_zh = format!("worktree `{path}`（{branch}）");
            let scope = ctx.lang.t(&scope_en, &scope_zh);
            blocked_msg(ctx, "Merge", n_threads, n_reviews, scope)
        },
        || {
            ctx.lang
                .t(
                    &format!(
                        "Merge gate passed: worktree `{path}` ({branch}) has no blocking threads."
                    ),
                    &format!(
                        "Merge 门禁通过：worktree `{path}`（{branch}）没有未解决的 blocking 批注。"
                    ),
                )
                .to_string()
        },
    )
}

fn commit_blocked_msg(ctx: &Ctx, n_threads: usize, n_reviews: usize, scope: &str) -> String {
    blocked_msg(ctx, "Commit", n_threads, n_reviews, scope)
}

/// "X Blocked: …" in both languages, mentioning only the parts that apply.
fn blocked_msg(ctx: &Ctx, verb: &str, n_threads: usize, n_reviews: usize, scope: &str) -> String {
    let zh_verb = if verb == "Merge" { "Merge" } else { "Commit" };
    let mut parts_en = Vec::new();
    let mut parts_zh = Vec::new();
    if n_threads > 0 {
        parts_en.push(format!("{n_threads} unresolved blocking thread(s) {scope}"));
        parts_zh.push(format!("存在 {n_threads} 条未解决的 blocking 批注"));
    }
    if n_reviews > 0 {
        parts_en.push(format!("{n_reviews} reviewer(s) still requesting changes"));
        parts_zh.push(format!(
            "{n_reviews} 位评审者的最新结论仍为 request-changes"
        ));
    }
    let sep = ctx.lang.t(" and ", "，");
    let bang = ctx.lang.t("!", "！");
    format!(
        "{zh_verb} Blocked: {}{bang}",
        ctx.lang.t(&parts_en.join(sep), &parts_zh.join(sep))
    )
}

fn report(
    ctx: &Ctx,
    mode: &str,
    quiet: bool,
    blocked: &Blocked,
    source: Option<&MergeSource>,
    blocked_msg: impl Fn(usize, usize) -> String,
    passed_msg: impl FnOnce() -> String,
) -> Result<i32> {
    if ctx.json {
        print_json(mode, blocked, source)?;
        return Ok(if blocked.is_empty() { 0 } else { 1 });
    }
    if ctx.markdown {
        let scope = match mode {
            "commit" => "Commit",
            _ => "Merge",
        };
        let mut out = crate::markdown::gate_md(scope, &blocked.threads, &blocked.reviews);
        if let Some(s) = source {
            out.push_str(&format!(
                "Merge source: worktree `{}` (branch {}), detected via {}.\n\n",
                s.worktree.path.display(),
                s.branch,
                s.detected_via
            ));
        }
        for t in &blocked.threads {
            out.push_str(&crate::markdown::thread_md(
                t,
                read_code(&ctx.repo, t).as_deref(),
                0,
            ));
        }
        print!("{out}");
        return Ok(1);
    }
    if blocked.is_empty() {
        if !quiet {
            println!("✅ {}", passed_msg());
        }
        return Ok(0);
    }
    println!(
        "❌ {}",
        blocked_msg(blocked.threads.len(), blocked.reviews.len())
    );
    // Sign-off wall: the agents that still request changes.
    for r in &blocked.reviews {
        println!(
            "  ❌ [{}] {} — \"{}\"",
            r.agent,
            r.verdict.label(),
            r.summary.replace('\n', " ")
        );
    }
    for t in &blocked.threads {
        println!();
        print_card(ctx, t);
    }
    println!();
    println!("{}", hints(ctx, blocked));
    Ok(1)
}

fn hints(ctx: &Ctx, blocked: &Blocked) -> String {
    let mut hints = Vec::new();
    if let Some(t) = blocked.threads.first() {
        hints.push(ctx.lang.t(
            &format!("resolve inline threads with `git discuss close {} --agent <name>` or `git discuss reply {} --agent <name> --body \"...\"`", t.id, t.id),
            &format!("行内讨论可用 `git discuss close {} --agent <name>` 或 `git discuss reply {} --agent <name> --body \"...\"` 解决", t.id, t.id),
        ).to_string());
    }
    if let Some(r) = blocked.reviews.first() {
        hints.push(ctx.lang.t(
            &format!("clear request-changes with `git discuss review --agent {} --verdict approve --summary \"...\"`", r.agent),
            &format!("request-changes 需由原评审者重新表态：`git discuss review --agent {} --verdict approve --summary \"...\"`", r.agent),
        ).to_string());
    }
    hints.push(
        ctx.lang
            .t(
                "bypass once with `--no-verify`.",
                "`--no-verify` 可临时跳过门禁。",
            )
            .to_string(),
    );
    hints.join("\n")
}

fn print_json(mode: &str, blocked: &Blocked, source: Option<&MergeSource>) -> Result<()> {
    let threads: Vec<serde_json::Value> = blocked.threads.iter().map(|t| t.to_json()).collect();
    let reviews: Vec<serde_json::Value> = blocked.reviews.iter().map(|r| r.to_json()).collect();
    let mut doc = serde_json::json!({
        "mode": mode,
        "ok": blocked.is_empty(),
        "blocking": threads,
        "blocking_reviews": reviews,
    });
    if let Some(s) = source {
        doc["source"] = serde_json::json!({
            "worktree": s.worktree.path,
            "branch": s.branch,
            "detected_via": s.detected_via,
        });
    }
    println!("{}", serde_json::to_string_pretty(&doc)?);
    Ok(())
}

fn same_git_dir(a: &Path, b: &Path) -> bool {
    let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

/// `--source <worktree path | branch name>`.
fn resolve_source(ctx: &Ctx, source: &str) -> Result<MergeSource> {
    let p = Path::new(source);
    if p.exists() {
        let repo = crate::git::Repo::discover_from(p, None)?;
        let head = git::head_sha(&repo);
        return Ok(MergeSource {
            worktree: Worktree {
                path: repo.work_tree.clone().unwrap_or_else(|| p.to_path_buf()),
                head,
                branch: repo.branch_name().map(|b| format!("refs/heads/{b}")),
            },
            branch: repo.branch_name().unwrap_or_else(|| "detached".to_string()),
            detected_via: "--source",
        });
    }
    if ctx.repo.standalone {
        return Err(Error::new(
            "standalone workspace: `--source` must be a workspace path (branch names need git)",
        ));
    }
    let root = ctx.repo.work_tree()?.to_path_buf();
    let wts = git::worktrees(&root)?;
    let want = if source.starts_with("refs/") {
        source.to_string()
    } else {
        format!("refs/heads/{source}")
    };
    let w = wts
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(want.as_str()))
        .ok_or_else(|| Error::new(format!("no worktree has branch `{source}` checked out")))?;
    Ok(MergeSource {
        branch: w
            .branch
            .clone()
            .and_then(|b| b.strip_prefix("refs/heads/").map(str::to_string))
            .unwrap_or_default(),
        worktree: w,
        detected_via: "--source",
    })
}

/// Locate the worktree holding the merge source.
///
/// 1. `MERGE_HEAD` present → worktree whose HEAD equals it.
/// 2. Otherwise (pre-merge-commit) → the worktree whose `merge-tree HEAD <its HEAD>` equals the
///    auto-merged tree (`AUTO_MERGE`, falling back to the index's tree). `GIT_REFLOG_ACTION`
///    (`merge <name>`) is tried first to spare the other candidates.
pub fn detect_source(ctx: &Ctx) -> Result<Option<MergeSource>> {
    if ctx.repo.standalone {
        // No git, no merge: the only cross-workspace check is `--source <path>` by hand.
        return Ok(None);
    }
    let root = ctx.repo.work_tree()?.to_path_buf();
    let wts = git::worktrees(&root)?;
    let finish = |w: Worktree, via: &'static str| MergeSource {
        branch: w
            .branch
            .clone()
            .and_then(|b| b.strip_prefix("refs/heads/").map(str::to_string))
            .unwrap_or_else(|| "detached".to_string()),
        worktree: w,
        detected_via: via,
    };

    if git::git_dir_file(&ctx.repo, "MERGE_HEAD").is_some() {
        let heads: Vec<String> = std::fs::read_to_string(ctx.repo.git_dir.join("MERGE_HEAD"))
            .map(|s| {
                s.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(w) = wts.iter().find(|w| {
            w.head
                .as_deref()
                .is_some_and(|h| heads.iter().any(|m| m == h))
        }) {
            return Ok(Some(finish(w.clone(), "MERGE_HEAD")));
        }
        return Ok(None);
    }

    let Some(head) = git::head_sha(&ctx.repo) else {
        return Ok(None);
    };
    let target = std::fs::read_to_string(ctx.repo.git_dir.join("AUTO_MERGE"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 40)
        .or_else(|| git::git_opt(&root, &["write-tree"]).map(|s| s.trim().to_string()));
    let Some(target) = target else {
        return Ok(None);
    };
    let this_path = ctx.repo.work_tree.clone();
    let candidates: Vec<Worktree> = wts
        .into_iter()
        .filter(|w| w.head.is_some())
        .filter(|w| Some(&w.path) != this_path.as_ref() && w.path.exists())
        .collect();

    // Cheap hint first: `GIT_REFLOG_ACTION=merge <name>` (set by `git merge`).
    if let Ok(action) = std::env::var("GIT_REFLOG_ACTION") {
        if let Some(name) = action.strip_prefix("merge ") {
            let name = name.trim();
            if let Some(w) = candidates.iter().find(|w| {
                w.branch.as_deref() == Some(format!("refs/heads/{name}").as_str())
                    || w.branch.as_deref() == Some(name)
                    || w.head.as_deref() == Some(name)
            }) {
                if merge_tree_matches(&root, &head, w, &target) {
                    return Ok(Some(finish(w.clone(), "GIT_REFLOG_ACTION+merge-tree")));
                }
            }
        }
    }
    for w in &candidates {
        if merge_tree_matches(&root, &head, w, &target) {
            return Ok(Some(finish(w.clone(), "merge-tree")));
        }
    }
    Ok(None)
}

fn merge_tree_matches(root: &Path, head: &str, candidate: &Worktree, target: &str) -> bool {
    let Some(h) = &candidate.head else {
        return false;
    };
    git::git_out_any(root, &["merge-tree", "--write-tree", head, h])
        .map(|out| {
            out.lines()
                .next()
                .map(|l| l.trim() == target)
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn blocking_verdicts_only() {
        use crate::model::Verdict;
        assert!(Verdict::RequestChanges.is_blocking());
        assert!(!Verdict::Approve.is_blocking());
        assert!(!Verdict::ApproveWithComments.is_blocking());
        assert!(!Verdict::Comment.is_blocking());
        assert!(!Verdict::Comment.is_decisive());
    }
}
