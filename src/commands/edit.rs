//! `edit` — revise a thread (`th_…`) or a comment (`cm_…`) in place by appending an `edit` event.
//!
//! The log is never rewritten: the new text folds into the message at read time (`edited: true`),
//! every revision stays in `events.jsonl` and is exposed through `show --json` as `edits`.

use crate::commands::{load_state, Ctx};
use crate::error::{Error, Result};
use crate::model::{Event, Severity, Target};
use crate::time::now_iso;

pub fn run(
    ctx: &Ctx,
    target: &str,
    agent: &str,
    severity: Option<Severity>,
    body: String,
    force: bool,
) -> Result<i32> {
    let body = normalized(&body);
    if body.is_none() && severity.is_none() {
        return Err(Error::new("nothing to edit: pass --body and/or --severity"));
    }
    let agent = agent.trim().to_string();
    if agent.is_empty() {
        return Err(Error::new("--agent must not be empty"));
    }
    let state = load_state(&ctx.repo, &ctx.store)?;
    let found = state.threads.find_target(target)?;
    let is_post = matches!(found, Target::Post { .. });
    if severity.is_some() && is_post {
        return Err(Error::new(
            "--severity only applies to threads (th_…), not to comments",
        ));
    }
    if !force && !found.author().eq_ignore_ascii_case(&agent) {
        return Err(Error::new(ctx.lang.t(
            &format!(
                "only the author ({}) may edit {}; pass --force to override",
                found.author(),
                found.target_id()
            ),
            &format!(
                "只有作者（{}）可以编辑 {}；如确需代为修改请加 --force",
                found.author(),
                found.target_id()
            ),
        )));
    }
    let thread_id = found.thread().id.clone();
    let target_id = found.target_id().to_string();
    let before = found.thread().severity;
    let before_body = found.body().to_string();
    let ev = Event::Edit {
        seq: state.next_seq,
        ts: now_iso(),
        thread: thread_id,
        target: target_id.clone(),
        agent: agent.clone(),
        body: body.clone(),
        severity,
    };
    ctx.store.append(&[ev])?;

    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state
        .threads
        .get(&found.thread().id)
        .ok_or_else(|| Error::new("thread vanished after edit"))?;
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&t.to_json())?);
        return Ok(0);
    }
    if ctx.markdown {
        print!(
            "{}",
            crate::markdown::thread_md(t, crate::commands::read_code(&ctx.repo, t).as_deref(), 0)
        );
        return Ok(0);
    }
    let mut changes: Vec<String> = Vec::new();
    if body.is_some() && before_body != body.clone().unwrap_or_default() {
        changes.push("body".to_string());
    }
    if let Some(s) = severity {
        changes.push(format!("severity {} → {}", before.label(), s.label()));
    }
    let what = changes.join(", ");
    println!(
        "{}",
        ctx.lang.t(
            &format!("Edited [{target_id}] ({what}) by {agent}"),
            &format!("已编辑 [{target_id}]（{what}），by {agent}"),
        )
    );
    if severity.is_some_and(|s| s == Severity::Blocking) {
        println!(
            "{}",
            ctx.lang.t(
                "⚠ this thread is now blocking: it will gate commit / merge until closed or outdated.",
                "⚠ 该线程现在是 blocking：关闭或过时前会阻塞 commit / merge。"
            )
        );
    }
    Ok(0)
}

fn normalized(body: &str) -> Option<String> {
    if body.trim().is_empty() {
        None
    } else {
        Some(body.trim().to_string())
    }
}
