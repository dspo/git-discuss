//! `init` / `uninstall` — hook lifecycle.

use std::env;
use std::path::PathBuf;

use crate::commands::Ctx;
use crate::error::Result;
use crate::git;
use crate::hooks;

pub fn run(ctx: &Ctx) -> Result<i32> {
    // Without git there are no hooks to install: the workspace is just the `.git-discuss/` directory,
    // and the gate is driven by hand (`git discuss gate --mode commit`).
    if ctx.repo.standalone {
        if ctx.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "standalone": true,
                    "hooks": serde_json::Value::Null,
                    "store": ctx.store.dir,
                    "workspace": ctx.repo.work_tree,
                }))?
            );
            return Ok(0);
        }
        println!(
            "{}",
            ctx.lang.t(
                &format!(
                    "✓ standalone workspace {} (no git repository: no hooks installed)",
                    ctx.store.dir.display()
                ),
                &format!(
                    "✓ 独立工作区 {}（非 git 仓库：不安装钩子）",
                    ctx.store.dir.display()
                ),
            )
        );
        println!(
            "{}",
            ctx.lang.t(
                "ℹ run `git discuss gate --mode commit` by hand before shipping; run `git discuss init` inside a git repository to get commit / merge hooks.",
                "ℹ 发布前请手动执行 `git discuss gate --mode commit`；在 git 仓库里执行 `git discuss init` 可获得 commit / merge 钩子。",
            )
        );
        return Ok(0);
    }
    let hooks_dir = git::hooks_dir(&ctx.repo)?;
    let bin = env::current_exe().unwrap_or_else(|_| PathBuf::from("git-discuss"));
    let report = hooks::install(&hooks_dir, &bin)?;
    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "standalone": false,
                "hooks_dir": hooks_dir,
                "hooks": hooks::HOOK_NAMES,
                "created": report.created,
                "updated": report.updated,
                "appended": report.appended,
                "store": ctx.store.dir,
                "binary": bin,
            }))?
        );
        return Ok(0);
    }
    let names = hooks::HOOK_NAMES.join(", ");
    println!(
        "{}",
        ctx.lang.t(
            &format!("✓ hooks {names} → {}", hooks_dir.display()),
            &format!("✓ 已配置钩子 {names} → {}", hooks_dir.display()),
        )
    );
    if !report.appended.is_empty() {
        println!(
            "{}",
            ctx.lang.t(
                &format!(
                    "  appended to existing hooks: {}",
                    report.appended.join(", ")
                ),
                &format!("  已追加到现有钩子：{}", report.appended.join(", ")),
            )
        );
    }
    if !report.updated.is_empty() {
        println!(
            "{}",
            ctx.lang.t(
                &format!("  refreshed: {}", report.updated.join(", ")),
                &format!("  已更新：{}", report.updated.join(", ")),
            )
        );
    }
    println!(
        "{}",
        ctx.lang.t(
            &format!("✓ storage {}", ctx.store.dir.display()),
            &format!("✓ 存储目录 {}", ctx.store.dir.display()),
        )
    );
    println!(
        "{}",
        ctx.lang.t(
            "ℹ each linked worktree keeps its own <git-dir>/discuss/; hooks are shared through the common git dir.",
            "ℹ 每个 worktree 拥有独立的 <git-dir>/discuss/；钩子通过公共 git 目录共享。",
        )
    );
    Ok(0)
}

pub fn uninstall(ctx: &Ctx) -> Result<i32> {
    if ctx.repo.standalone {
        return Err(crate::error::Error::new(
            "standalone workspace: there are no git hooks to remove",
        ));
    }
    let hooks_dir = git::hooks_dir(&ctx.repo)?;
    let report = hooks::uninstall(&hooks_dir)?;
    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "hooks_dir": hooks_dir,
                "removed": report.removed,
                "deleted": report.deleted,
            }))?
        );
        return Ok(0);
    }
    println!(
        "{}",
        ctx.lang.t(
            &format!(
                "✓ removed git-discuss blocks from {} (deleted: {})",
                hooks_dir.display(),
                report.deleted.join(", ")
            ),
            &format!(
                "✓ 已从 {} 移除 git-discuss 钩子块（删除文件：{}）",
                hooks_dir.display(),
                report.deleted.join(", ")
            ),
        )
    );
    Ok(0)
}
