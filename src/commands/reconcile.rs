//! `reconcile` — force the lazy reconcile and summarize.

use crate::commands::{load_state, Ctx};
use crate::error::Result;

pub fn run(ctx: &Ctx) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let s = &state.summary;
    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "anchored": s.anchored,
                "shifted": s.shifted,
                "outdated": s.outdated,
                "threads": state.threads.list.len(),
            }))?
        );
        return Ok(0);
    }
    println!(
        "{}",
        ctx.lang.t(
            &format!(
                "Reconciled {} thread(s): {} anchored, {} shifted, {} outdated.",
                state.threads.list.len(),
                s.anchored,
                s.shifted,
                s.outdated
            ),
            &format!(
                "已对账 {} 条讨论：{} 条刷新锚点，{} 条平移，{} 条过时。",
                state.threads.list.len(),
                s.anchored,
                s.shifted,
                s.outdated
            ),
        )
    );
    Ok(0)
}
