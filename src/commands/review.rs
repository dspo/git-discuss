//! `review` — publish an agent's top-level verdict + summary (a GitHub-PR-style review).
//!
//! The gate reads the *latest decisive* verdict per agent: `request-changes` blocks commit and
//! merge until the same agent posts `approve` / `approve-with-comments`; `comment` reviews are
//! informational and never change the gate state.

use crate::commands::{load_state, Ctx};
use crate::error::{Error, Result};
use crate::id::new_id;
use crate::model::{Event, Status, Verdict};
use crate::time::now_iso;

pub fn run(
    ctx: &Ctx,
    agent: &str,
    verdict: Verdict,
    summary: &str,
    extra_threads: &[String],
) -> Result<i32> {
    let agent = agent.trim().to_string();
    if agent.is_empty() {
        return Err(Error::new("--agent must not be empty"));
    }
    if summary.trim().is_empty() {
        return Err(Error::new("--summary must not be empty"));
    }
    let state = load_state(&ctx.repo, &ctx.store)?;
    // Associate the agent's active inline threads with the review.
    let mut associated: Vec<String> = state
        .threads
        .list
        .iter()
        .filter(|t| t.status == Status::Open && t.author == agent)
        .map(|t| t.id.clone())
        .collect();
    for x in extra_threads {
        let t = state.threads.find(x)?;
        if !associated.iter().any(|a| a == &t.id) {
            associated.push(t.id.clone());
        }
    }
    let id = new_id("rv_", |i| state.threads.id_exists(i));
    let ev = Event::Review {
        seq: state.next_seq,
        ts: now_iso(),
        id: id.clone(),
        agent: agent.clone(),
        verdict,
        summary: summary.trim().to_string(),
        threads: associated.clone(),
    };
    ctx.store.append(&[ev])?;
    let state = load_state(&ctx.repo, &ctx.store)?;
    let r = state
        .threads
        .reviews
        .iter()
        .rev()
        .find(|r| r.id == id)
        .ok_or_else(|| Error::new("review vanished after append"))?;
    let blocking_now = !state.threads.blocking_reviews().is_empty();
    if ctx.json {
        let mut v = r.to_json();
        v["gate_blocked"] = serde_json::json!(blocking_now);
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    if ctx.markdown {
        let associated_threads: Vec<&crate::model::Thread> = associated
            .iter()
            .filter_map(|id| state.threads.get(id))
            .collect();
        let others: Vec<&crate::model::Review> = state
            .threads
            .reviews
            .iter()
            .filter(|x| x.agent == r.agent && x.id != r.id)
            .collect();
        let mut out = crate::markdown::review_md(
            r,
            state.threads.superseded_by(r),
            &associated_threads,
            &others,
        );
        if blocking_now {
            let blocking: Vec<String> = state
                .threads
                .blocking_reviews()
                .iter()
                .map(|b| b.agent.clone())
                .collect();
            out.push_str(&format!(
                "**Gate still blocked** by request-changes from: {}.\n",
                blocking.join(", ")
            ));
        } else {
            out.push_str("**Gate**: no reviewer is requesting changes.\n");
        }
        print!("{out}");
        return Ok(0);
    }
    let n = associated.len();
    println!(
        "{}",
        ctx.lang.t(
            &format!(
                "Review [{id}] {agent} → {} ({n} thread(s) attached)",
                verdict.label()
            ),
            &format!(
                "已记录评审 [{id}]：{agent} → {}（关联 {n} 条线程）",
                verdict.label()
            ),
        )
    );
    if verdict.is_blocking() {
        println!(
            "{}",
            ctx.lang.t(
                "⛔ gate: commit / merge are blocked until this agent publishes approve or approve-with-comments.",
                "⛔ 门禁：在该 Agent 重新给出 approve / approve-with-comments 之前，commit / merge 会被拦截。",
            )
        );
    } else if blocking_now {
        let others: Vec<String> = state
            .threads
            .blocking_reviews()
            .iter()
            .map(|b| b.agent.clone())
            .collect();
        println!(
            "{}",
            ctx.lang.t(
                &format!(
                    "ℹ gate still blocked by request-changes from {}",
                    others.join(", ")
                ),
                &format!(
                    "ℹ 门禁仍被以下 Agent 的 request-changes 拦截：{}",
                    others.join(", ")
                ),
            )
        );
    }
    Ok(0)
}
