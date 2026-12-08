//! `gate --mode commit|merge` — the commit/merge gate.
//!
//! Commit gate: OPEN blocking threads anchored in staged files.
//! Merge gate: OPEN blocking threads left in the worktree that holds the merge source.
//!
//! Git runs `pre-merge-commit` *before* writing `MERGE_HEAD`, so the merge source is
//! identified by content: the auto-merged tree (`AUTO_MERGE` / index) must equal
//! `git merge-tree --write-tree HEAD <candidate>`. `MERGE_HEAD` is used when it exists
//! (`git commit` concluding a conflicted merge, or manual runs).

use std::path::Path;

use crate::cli::Mode;
use crate::commands::{gating_threads, load_state, print_card, Ctx};
use crate::error::{Error, Result};
use crate::git::{self, Worktree};
use crate::model::Thread;
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct MergeSource {
    pub worktree: Worktree,
    pub branch: String,
    pub detected_via: &'static str,
}

pub fn run(ctx: &Ctx, mode: Mode, source: Option<&str>, strict: bool, quiet: bool) -> Result<i32> {
    match mode {
        Mode::Commit => commit_gate(ctx, strict, quiet),
        Mode::Merge => merge_gate(ctx, source, strict, quiet),
    }
}

fn commit_gate(ctx: &Ctx, strict: bool, quiet: bool) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let root = ctx.repo.work_tree()?.to_path_buf();
    let staged = git::staged_files(&root)?;
    let blocking = gating_threads(&state.threads, Some(&staged), strict);
    let code = report(
        ctx,
        "commit",
        quiet,
        &blocking,
        None,
        |n| {
            ctx.lang
                .t(
                    &format!("Commit Blocked: {n} unresolved blocking thread(s) on staged files!"),
                    &format!("Commit Blocked: 存在 {n} 条未解决的 blocking 批注！"),
                )
                .to_string()
        },
        || {
            ctx.lang
                .t(
                    "Commit gate passed: no blocking threads on staged files.",
                    "Commit 门禁通过：暂存文件上没有未解决的 blocking 批注。",
                )
                .to_string()
        },
    )?;
    if code != 0 {
        return Ok(code);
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
            print_json("merge", &[], true, None)?;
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
    let src_store = Store::open(&src_repo, false)?;
    let state = load_state(&src_repo, &src_store)?;
    let blocking = gating_threads(&state.threads, None, strict);
    let path = src.worktree.path.display().to_string();
    let branch = src.branch.clone();
    report(
        ctx,
        "merge",
        quiet,
        &blocking,
        Some(src),
        |n| {
            ctx.lang
                .t(
                    &format!("Merge Blocked: worktree `{path}` ({branch}) still has {n} open blocking thread(s)!"),
                    &format!("Merge Blocked: 分支 {branch} 的 worktree（{path}）残留 {n} 条 OPEN blocking 批注！"),
                )
                .to_string()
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

fn report(
    ctx: &Ctx,
    mode: &str,
    quiet: bool,
    blocking: &[&Thread],
    source: Option<&MergeSource>,
    blocked_msg: impl Fn(usize) -> String,
    passed_msg: impl FnOnce() -> String,
) -> Result<i32> {
    if ctx.json {
        print_json(mode, blocking, blocking.is_empty(), source)?;
        return Ok(if blocking.is_empty() { 0 } else { 1 });
    }
    if blocking.is_empty() {
        if !quiet {
            println!("✅ {}", passed_msg());
        }
        return Ok(0);
    }
    println!("❌ {}", blocked_msg(blocking.len()));
    for t in blocking {
        println!();
        print_card(ctx, t);
    }
    let first = blocking[0];
    println!();
    println!(
        "{}",
        ctx.lang.t(
            &format!(
                "Resolve with `git discuss close {} --agent <name>` / `git discuss reply {} --agent <name> --body \"...\"`, or bypass once with `--no-verify`.",
                first.id, first.id
            ),
            &format!(
                "可执行 `git discuss close {} --agent <name>` 或 `git discuss reply {} --agent <name> --body \"...\"` 解决后重试；`--no-verify` 可临时跳过门禁。",
                first.id, first.id
            ),
        )
    );
    Ok(1)
}

fn print_json(
    mode: &str,
    blocking: &[&Thread],
    ok: bool,
    source: Option<&MergeSource>,
) -> Result<()> {
    let items: Vec<serde_json::Value> = blocking.iter().map(|t| t.to_json()).collect();
    let mut doc = serde_json::json!({
        "mode": mode,
        "ok": ok,
        "blocking": items,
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
