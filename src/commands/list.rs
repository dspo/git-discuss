//! `list` — sign-off matrix + cards for humans, JSON for agents.

use std::path::Path;

use crate::commands::{load_state, read_code, sort_threads, worktree_name, Ctx};
use crate::error::Result;
use crate::model::{Status, Thread};
use crate::render::{self, Renderer};

pub fn run(
    ctx: &Ctx,
    all: bool,
    file: Option<&str>,
    awaiting_reply_from: Option<&str>,
) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let filter_rel: Option<String> = match file {
        Some(f) => Some(ctx.repo.rel_path(Path::new(f))?),
        None => None,
    };
    let mut selected: Vec<&Thread> = state
        .threads
        .list
        .iter()
        .filter(|t| all || t.status == Status::Open)
        .filter(|t| filter_rel.as_deref().is_none_or(|f| f == t.file))
        // "awaiting reply from X": X took part and somebody else spoke last
        .filter(|t| match awaiting_reply_from {
            Some(a) => {
                (t.author == a || t.replies.iter().any(|p| p.agent == a)) && t.last_speaker() != a
            }
            None => true,
        })
        .collect();
    sort_threads(&mut selected);
    let standing = state.threads.standing_reviews();
    let name = worktree_name(&ctx.repo);

    if ctx.json {
        let items: Vec<serde_json::Value> = selected.iter().map(|t| t.to_json()).collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "worktree": name,
                "threads": items,
                "total": selected.len(),
                "open": selected.iter().filter(|t| t.status == Status::Open).count(),
                "reviews": standing.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
            }))?
        );
        return Ok(0);
    }
    if ctx.markdown {
        let mut out = String::new();
        if !standing.is_empty() {
            out.push_str(&crate::markdown::reviews_table(&name, &standing));
        }
        let open = selected.iter().filter(|t| t.status == Status::Open).count();
        out.push_str(&format!(
            "## Inline Threads ({open} open, {} total)\n\n",
            selected.len()
        ));
        if selected.is_empty() {
            out.push_str("_No threads._\n");
        }
        for t in &selected {
            out.push_str(&crate::markdown::thread_md(
                t,
                read_code(&ctx.repo, t).as_deref(),
                0,
            ));
        }
        print!("{out}");
        return Ok(0);
    }

    // Sign-off matrix header whenever any agent has published a review.
    if !standing.is_empty() {
        print!(
            "{}",
            render::review_matrix(&name, &standing, ctx.color, ctx.lang)
        );
        println!();
        println!(
            "{}",
            render::inline_header(
                selected.iter().filter(|t| t.status == Status::Open).count(),
                ctx.lang
            )
        );
        if selected.is_empty() {
            println!();
            println!("{}", ctx.lang.t("No inline discussions.", "没有行内讨论。"));
            return Ok(0);
        }
    } else if selected.is_empty() {
        println!(
            "{}",
            ctx.lang.t(
                if all {
                    "No discussions."
                } else {
                    "No open discussions. Use --all to include closed/outdated threads."
                },
                if all {
                    "没有任何讨论。"
                } else {
                    "没有进行中的讨论。使用 --all 可包含已关闭 / 已过时的讨论。"
                },
            )
        );
        return Ok(0);
    }

    let r = Renderer::new(ctx.color);
    for (i, t) in selected.iter().enumerate() {
        if i > 0 {
            println!();
        }
        print!("{}", r.card(t, read_code(&ctx.repo, t).as_deref(), 0, true));
    }
    println!(
        "{}",
        ctx.lang.t(
            &format!("{} thread(s)", selected.len()),
            &format!("共 {} 条讨论", selected.len()),
        )
    );
    Ok(0)
}
