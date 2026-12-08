//! `show` — one thread with surrounding code and its reconcile history.

use crate::commands::{load_state, read_code, Ctx};
use crate::error::Result;
use crate::model::Outcome;
use crate::render::Renderer;

pub fn run(ctx: &Ctx, thread: &str) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state.threads.find(thread)?;
    if ctx.json {
        let mut v = t.to_json();
        v["history"] = serde_json::to_value(&t.history)?;
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    let r = Renderer::new(ctx.color);
    print!("{}", r.card(t, read_code(&ctx.repo, t).as_deref(), 3, true));
    if let Some(head) = &t.head {
        println!("{} {}", dim(ctx, "head:"), head);
    }
    // Revision trail: the log keeps every edit; show what each one changed.
    if !t.edits.is_empty() {
        println!("{}", dim(ctx, "edits:"));
        for e in &t.edits {
            println!("  {} {}", e.ts, describe_edit(e));
        }
    }
    for (i, p) in t.replies.iter().enumerate() {
        for e in &p.edits {
            let id = p.id.clone().unwrap_or_else(|| format!("#{}", i + 2));
            println!(
                "{} {} {} {}",
                dim(ctx, "edits:"),
                dim(ctx, &id),
                e.ts,
                describe_edit(e)
            );
        }
    }
    if !t.history.is_empty() {
        println!("{}", dim(ctx, "history:"));
        for h in &t.history {
            let what = match (h.outcome, &h.to) {
                (Outcome::Shifted, Some(to)) => {
                    format!(
                        "shifted {}:{} -> {}:{}",
                        short(&h.from.blob),
                        range(h.from.start, h.from.end),
                        short(&to.blob),
                        range(to.start, to.end),
                    )
                }
                (Outcome::Anchored, Some(to)) => {
                    format!("anchored {} -> {}", short(&h.from.blob), short(&to.blob))
                }
                (Outcome::Outdated, _) => format!(
                    "outdated ({})",
                    h.reason.as_deref().unwrap_or("lines-changed")
                ),
                _ => format!("{:?}", h.outcome),
            };
            println!("  {} {}", h.ts, what);
        }
    }
    Ok(0)
}

fn describe_edit(e: &crate::model::EditRecord) -> String {
    let mut parts = Vec::new();
    if let Some(b) = &e.body {
        parts.push(format!("body → {:?}", b.replace('\n', " ")));
    }
    if let Some(s) = e.severity {
        parts.push(format!("severity → {}", s.label()));
    }
    format!("by {}: {}", e.agent, parts.join(", "))
}

fn range(start: usize, end: usize) -> String {
    if start == end {
        start.to_string()
    } else {
        format!("{start}-{end}")
    }
}

fn short(blob: &str) -> String {
    blob.chars().take(7).collect()
}

fn dim(ctx: &Ctx, s: &str) -> String {
    if ctx.color {
        format!("\x1b[2m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}
