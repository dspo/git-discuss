//! `show` — one thread (with surrounding code and its reconcile history) or one review session.

use crate::commands::{load_state, read_code, Ctx};
use crate::error::Result;
use crate::model::{Outcome, Review};
use crate::render::Renderer;

pub fn run(ctx: &Ctx, id: &str) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    // `rv_…` (or a prefix of one) addresses a review session instead of a thread.
    let review = if id.to_ascii_lowercase().starts_with("rv_") {
        Some(state.threads.find_review(id)?)
    } else {
        match state.threads.find(id) {
            Ok(_) => None,
            Err(_) => state.threads.find_review(id).ok(),
        }
    };
    if let Some(r) = review {
        return show_review(ctx, &state.threads, r);
    }
    let t = state.threads.find(id)?;
    if ctx.json {
        let mut v = t.to_json();
        v["history"] = serde_json::to_value(&t.history)?;
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    if ctx.markdown {
        let mut out = crate::markdown::thread_md(t, read_code(&ctx.repo, t).as_deref(), 3);
        if !t.edits.is_empty() || t.replies.iter().any(|p| !p.edits.is_empty()) {
            out.push_str("### Edits\n\n");
            for e in &t.edits {
                out.push_str(&format!("- `{}` · {} · {}\n", t.id, e.ts, describe_edit(e)));
            }
            for p in &t.replies {
                for e in &p.edits {
                    out.push_str(&format!(
                        "- `{}` · {} · {}\n",
                        p.id.clone().unwrap_or_default(),
                        e.ts,
                        describe_edit(e)
                    ));
                }
            }
            out.push('\n');
        }
        if !t.history.is_empty() {
            out.push_str("### Anchor history\n\n");
            for h in &t.history {
                out.push_str(&format!("- {} · {}\n", h.ts, describe_history(h)));
            }
        }
        print!("{out}");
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
            println!("  {} {}", h.ts, describe_history(h));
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

fn show_review(ctx: &Ctx, threads: &crate::model::Threads, r: &Review) -> Result<i32> {
    let superseded = threads.superseded_by(r);
    let associated: Vec<&crate::model::Thread> =
        r.threads.iter().filter_map(|id| threads.get(id)).collect();
    if ctx.json {
        let mut v = r.to_json();
        v["standing"] = serde_json::json!(superseded.is_none());
        v["superseded_by"] = match superseded {
            Some(s) => serde_json::json!({ "id": s.id, "verdict": s.verdict, "ts": s.ts }),
            None => serde_json::Value::Null,
        };
        v["threads"] =
            serde_json::to_value(associated.iter().map(|t| t.to_json()).collect::<Vec<_>>())?;
        v["agent_reviews"] = serde_json::to_value(
            threads
                .reviews
                .iter()
                .filter(|x| x.agent == r.agent)
                .map(|x| serde_json::json!({ "id": x.id, "verdict": x.verdict, "ts": x.ts }))
                .collect::<Vec<_>>(),
        )?;
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    if ctx.markdown {
        let others: Vec<&Review> = threads
            .reviews
            .iter()
            .filter(|x| x.agent == r.agent && x.id != r.id)
            .collect();
        print!(
            "{}",
            crate::markdown::review_md(r, superseded, &associated, &others)
        );
        return Ok(0);
    }
    print!(
        "{}",
        crate::render::review_card(r, superseded, &associated, ctx.color, ctx.lang)
    );
    // The same agent's other verdicts, for context (what came before / after).
    let others: Vec<&Review> = threads
        .reviews
        .iter()
        .filter(|x| x.agent == r.agent && x.id != r.id)
        .collect();
    if !others.is_empty() {
        println!(
            "{}",
            dim(
                ctx,
                ctx.lang
                    .t("other reviews by this agent:", "该 Agent 的其他评审："),
            )
        );
        for x in others {
            println!("  {} {} {}", x.id, x.verdict.label(), x.ts);
        }
    }
    Ok(0)
}

fn describe_history(h: &crate::model::HistoryItem) -> String {
    match (h.outcome, &h.to) {
        (Outcome::Shifted, Some(to)) => format!(
            "shifted {}:{} -> {}:{}",
            short(&h.from.blob),
            range(h.from.start, h.from.end),
            short(&to.blob),
            range(to.start, to.end)
        ),
        (Outcome::Anchored, Some(to)) => {
            format!("anchored {} -> {}", short(&h.from.blob), short(&to.blob))
        }
        (Outcome::Outdated, _) => format!(
            "outdated ({})",
            h.reason.as_deref().unwrap_or("lines-changed")
        ),
        _ => format!("{:?}", h.outcome),
    }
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
