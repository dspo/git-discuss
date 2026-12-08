//! `sarif` — locate / dump the SARIF preview.

use crate::commands::{load_state, Ctx};
use crate::error::{Error, Result};

pub fn run(ctx: &Ctx) -> Result<i32> {
    load_state(&ctx.repo, &ctx.store)?;
    let path = ctx.store.sarif_path();
    let text = std::fs::read_to_string(&path).map_err(|_| {
        Error::new(format!(
            "{} not generated yet (no discussions in this worktree)",
            path.display()
        ))
    })?;
    if ctx.json {
        println!("{text}");
        return Ok(0);
    }
    let results = serde_json::from_str::<serde_json::Value>(&text)?
        .pointer("/runs/0/results")
        .and_then(|r| r.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    println!(
        "{}",
        ctx.lang.t(
            &format!(
                "{} ({results} result(s), refreshed on every state change)",
                path.display()
            ),
            &format!(
                "{}（{results} 条结果，每次状态变更自动刷新）",
                path.display()
            ),
        )
    );
    Ok(0)
}
