//! `hook <name>` — entry point used by the installed git hooks.
//!
//! Fail-open policy: an internal error never breaks someone's commit; it prints a warning and exits 0.
//! A *gate decision* against the commit (exit 1) is still honoured.

use std::env;

use crate::cli::{HookKind, Mode};
use crate::commands::{gate, load_state, Ctx};
use crate::error::Result;

pub fn run(ctx: &Ctx, hook: HookKind) -> Result<i32> {
    if env::var_os("GIT_DISCUSS_SKIP").is_some() {
        eprintln!(
            "git-discuss: GIT_DISCUSS_SKIP is set, skipping {} gate",
            hook.name()
        );
        return Ok(0);
    }
    let result = match hook {
        HookKind::PreCommit => gate::run(ctx, Mode::Commit, None, false, true),
        HookKind::PostCommit => load_state(&ctx.repo, &ctx.store).map(|_| 0),
        HookKind::PreMergeCommit => gate::run(ctx, Mode::Merge, None, false, true),
    };
    match result {
        Ok(code) => Ok(code),
        Err(e) => {
            eprintln!("git-discuss: {} hook failed open: {e}", hook.name());
            Ok(0)
        }
    }
}
