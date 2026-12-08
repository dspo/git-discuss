//! `status` — the review dashboard: sign-off matrix, gate state, inline threads.

use crate::commands::{
    gating_reviews, gating_threads, load_state, read_code, sort_threads, worktree_name, Ctx,
};
use crate::error::Result;
use crate::model::{Status, Thread};
use crate::render::{self, Renderer};

pub fn run(ctx: &Ctx) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let standing = state.threads.standing_reviews();
    let blocking_threads = gating_threads(&state.threads, None, false);
    let blocking_reviews = gating_reviews(&state.threads);
    let mut open: Vec<&Thread> = state
        .threads
        .list
        .iter()
        .filter(|t| t.status == Status::Open)
        .collect();
    sort_threads(&mut open);
    let name = worktree_name(&ctx.repo);

    if ctx.json {
        let threads: Vec<serde_json::Value> = open.iter().map(|t| t.to_json()).collect();
        let bt: Vec<serde_json::Value> = blocking_threads.iter().map(|t| t.to_json()).collect();
        let br: Vec<serde_json::Value> = blocking_reviews.iter().map(|r| r.to_json()).collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "worktree": name,
                "gate": {
                    "ok": blocking_threads.is_empty() && blocking_reviews.is_empty(),
                    "blocking_threads": bt,
                    "blocking_reviews": br,
                },
                "reviews": standing.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
                "threads": threads,
                "open": open.len(),
            }))?
        );
        return Ok(0);
    }
    if ctx.markdown {
        let mut out = crate::markdown::reviews_table(&name, &standing);
        out.push_str(&crate::markdown::gate_md(
            "Commit",
            &blocking_threads,
            &blocking_reviews,
        ));
        out.push_str(&format!("## Inline Threads ({} open)\n\n", open.len()));
        if open.is_empty() {
            out.push_str("_No open inline threads._\n");
        } else {
            out.push_str(&crate::markdown::thread_index(&open));
            out.push('\n');
            for t in &open {
                out.push_str(&crate::markdown::thread_md(
                    t,
                    read_code(&ctx.repo, t).as_deref(),
                    0,
                ));
            }
        }
        print!("{out}");
        return Ok(0);
    }

    print!(
        "{}",
        render::review_matrix(&name, &standing, ctx.color, ctx.lang)
    );
    println!(
        "{}",
        render::gate_line(
            blocking_threads.len(),
            blocking_reviews.len(),
            ctx.color,
            ctx.lang
        )
    );
    println!();
    println!("{}", render::inline_header(open.len(), ctx.lang));
    if open.is_empty() {
        println!(
            "{}",
            ctx.lang
                .t("No open inline threads.", "没有进行中的行内讨论。")
        );
        return Ok(0);
    }
    let r = Renderer::new(ctx.color);
    for (i, t) in open.iter().enumerate() {
        if i > 0 {
            println!();
        }
        print!("{}", r.card(t, read_code(&ctx.repo, t).as_deref(), 0, true));
    }
    Ok(0)
}
