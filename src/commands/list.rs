//! `list` — cards for humans, JSON for agents.

use std::path::Path;

use crate::commands::{load_state, read_code, sort_threads, Ctx};
use crate::error::Result;
use crate::model::{Status, Thread};
use crate::render::Renderer;

pub fn run(ctx: &Ctx, all: bool, file: Option<&str>) -> Result<i32> {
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
        .collect();
    sort_threads(&mut selected);

    if ctx.json {
        let items: Vec<serde_json::Value> = selected.iter().map(|t| t.to_json()).collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "threads": items,
                "total": selected.len(),
                "open": selected.iter().filter(|t| t.status == Status::Open).count(),
            }))?
        );
        return Ok(0);
    }

    if selected.is_empty() {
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
