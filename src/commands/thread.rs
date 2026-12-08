//! add / reply / close / reopen — the mutating thread commands.

use std::fs;
use std::path::Path;

use crate::anchor::{blob_sha1, lines_of};
use crate::commands::{commit_event, load_state, read_code, Ctx};
use crate::error::{Error, Result};
use crate::git;
use crate::id::{new_id, new_thread_id};
use crate::model::{replay, Anchor, Event, Resolution, Severity, Status};
use crate::time::now_iso;

/// Split `path:line[-end]` into its parts (the *last* colon separates, so Windows drives keep working).
pub fn parse_target(target: &str) -> Result<(String, usize, usize)> {
    let (file, spec) = target.rsplit_once(':').ok_or_else(|| {
        Error::new(format!(
            "invalid target `{target}`: expected <file>:<line>[-<end>]"
        ))
    })?;
    let spec = spec.trim();
    let (start, end) = match spec.split_once('-') {
        Some((a, b)) => (a, b),
        None => (spec, spec),
    };
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if !digits(start) || !digits(end) || file.is_empty() {
        return Err(Error::new(format!(
            "invalid target `{target}`: expected <file>:<line>[-<end>]"
        )));
    }
    let start: usize = start
        .parse()
        .map_err(|_| Error::new(format!("invalid line in `{target}`")))?;
    let end: usize = end
        .parse()
        .map_err(|_| Error::new(format!("invalid line in `{target}`")))?;
    Ok((file.to_string(), start, end))
}

pub fn add(ctx: &Ctx, target: &str, agent: &str, severity: Severity, body: &str) -> Result<i32> {
    let (file, start, end) = parse_target(target)?;
    if agent.trim().is_empty() {
        return Err(Error::new("--agent must not be empty"));
    }
    if body.trim().is_empty() {
        return Err(Error::new("--body must not be empty"));
    }
    let root = ctx.repo.work_tree()?.to_path_buf();
    let rel = ctx.repo.rel_path(Path::new(&file))?;
    let bytes = fs::read(root.join(&rel)).map_err(|e| Error::new(format!("{rel}: {e}")))?;
    let line_count = lines_of(&String::from_utf8_lossy(&bytes)).len();
    if start == 0 || end < start {
        return Err(Error::new(format!(
            "invalid range {start}-{end}: lines are 1-based and start must not exceed end"
        )));
    }
    if end > line_count {
        return Err(Error::new(format!(
            "{rel}:{end} is beyond the end of the file ({line_count} lines)"
        )));
    }
    let blob = blob_sha1(&bytes);
    let events = ctx.store.read_events()?;
    let threads = replay(&events);
    let id = new_thread_id(|id| threads.get(id).is_some());
    let ev = Event::Add {
        seq: events.last().map(|e| e.seq() + 1).unwrap_or(1),
        ts: now_iso(),
        thread: id.clone(),
        agent: agent.trim().to_string(),
        file: rel.clone(),
        start,
        end,
        severity,
        body: body.trim().to_string(),
        blob: blob.clone(),
        head: git::head_sha(&ctx.repo),
    };
    ctx.store.put_snapshot(&blob, &bytes)?;
    ctx.store.append(&[ev])?;
    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state
        .threads
        .get(&id)
        .ok_or_else(|| Error::new("thread vanished after creation"))?;
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&t.to_json())?);
        return Ok(0);
    }
    if ctx.markdown {
        print!(
            "{}",
            crate::markdown::thread_md(t, read_code(&ctx.repo, t).as_deref(), 0)
        );
        return Ok(0);
    }
    let file_state = if ctx.repo.standalone {
        "unmanaged"
    } else {
        git::file_status(&root, &rel)
    };
    println!(
        "{}",
        ctx.lang.t(
            &format!(
                "Created thread [{}] on {} ({})",
                id,
                t.location(),
                file_state
            ),
            &format!(
                "已创建讨论 [{}] 于 {}（{}）",
                id,
                t.location(),
                file_state_zh(file_state)
            ),
        )
    );
    Ok(0)
}

fn file_state_zh(s: &str) -> &'static str {
    match s {
        "untracked" => "未追踪",
        "staged" => "已暂存",
        "modified" => "有未暂存修改",
        "clean" => "已提交",
        "ignored" => "被忽略",
        "unmanaged" => "未受 git 管理",
        _ => "未知状态",
    }
}

pub fn reply(ctx: &Ctx, thread: &str, agent: &str, body: &str) -> Result<i32> {
    if body.trim().is_empty() {
        return Err(Error::new("--body must not be empty"));
    }
    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state.threads.find(thread)?;
    // Replying to an OUTDATED thread is allowed: the note is kept as a footnote and the
    // thread stays OUTDATED (it never re-blocks the gate). Use `reopen` to revive it.
    let id = t.id.clone();
    let floor = t.post_count() + 2;
    let comment = new_id("cm_", |c| state.threads.id_exists(c));
    commit_event(
        ctx,
        Event::Reply {
            seq: state.next_seq,
            ts: now_iso(),
            thread: id.clone(),
            comment_id: Some(comment.clone()),
            agent: agent.trim().to_string(),
            body: body.trim().to_string(),
        },
    )?;
    finish(
        ctx,
        &id,
        agent,
        format!("floor #{floor}, comment {comment}"),
        "reply",
    )
}

pub fn close(
    ctx: &Ctx,
    thread: &str,
    agent: &str,
    resolution: Resolution,
    body: &str,
) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state.threads.find(thread)?;
    match t.status {
        Status::Closed => return Err(Error::new(format!("thread {} is already closed", t.id))),
        Status::Outdated => {
            return Err(Error::new(format!(
                "thread {} is OUTDATED (its lines changed); nothing to close",
                t.id
            )))
        }
        Status::Open => {}
    }
    let id = t.id.clone();
    commit_event(
        ctx,
        Event::Close {
            seq: state.next_seq,
            ts: now_iso(),
            thread: id.clone(),
            comment_id: Some(new_id("cm_", |c| state.threads.id_exists(c))),
            agent: agent.trim().to_string(),
            resolution,
            body: normalized(body),
        },
    )?;
    let res = match resolution {
        Resolution::Resolved => "resolved",
        Resolution::Wontfix => "wontfix",
    };
    finish(ctx, &id, agent, format!("closed as {res}"), "close")
}

pub fn reopen(ctx: &Ctx, thread: &str, agent: &str, body: &str) -> Result<i32> {
    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state.threads.find(thread)?;
    if t.status == Status::Open {
        return Err(Error::new(format!("thread {} is already open", t.id)));
    }
    let id = t.id.clone();
    // An OUTDATED thread was detached from its lines: re-anchor to the current file when the range still exists.
    // An OUTDATED thread was detached from its lines: re-anchor to the current file, but only if
    // the range still exists. Otherwise refuse — a "reopened" message must never mask a no-op
    // (the next reconcile would push the thread straight back to OUTDATED).
    let reanchor = if t.status == Status::Outdated {
        let path = ctx.repo.abs_path(&t.file);
        let hint = |ctx: &Ctx| {
            ctx.lang
                .t(
                    "use `git discuss add` at its new location instead",
                    "请改用 `git discuss add` 在新位置发起",
                )
                .to_string()
        };
        let bytes = fs::read(&path).map_err(|e| {
            Error::new(ctx.lang.t(
                &format!(
                    "cannot reopen {}: {} no longer exists ({e}); {}",
                    t.id,
                    t.file,
                    hint(ctx)
                ),
                &format!(
                    "无法重开 {}：{} 已不存在（{e}）；{}",
                    t.id,
                    t.file,
                    hint(ctx)
                ),
            ))
        })?;
        let n = lines_of(&String::from_utf8_lossy(&bytes)).len();
        if t.anchor.end > n {
            return Err(Error::new(ctx.lang.t(
                &format!(
                    "cannot reopen {}: {} has only {n} line(s) but the anchor was {}:{}-{}; {}",
                    t.id,
                    t.file,
                    t.file,
                    t.anchor.start,
                    t.anchor.end,
                    hint(ctx)
                ),
                &format!(
                    "无法重开 {}：{} 只剩 {n} 行，原锚点为 {}:{}-{}；{}",
                    t.id,
                    t.file,
                    t.file,
                    t.anchor.start,
                    t.anchor.end,
                    hint(ctx)
                ),
            )));
        }
        let blob = blob_sha1(&bytes);
        ctx.store.put_snapshot(&blob, &bytes)?;
        Some(Anchor::new(t.anchor.start, t.anchor.end, blob))
    } else {
        None
    };
    commit_event(
        ctx,
        Event::Reopen {
            seq: state.next_seq,
            ts: now_iso(),
            thread: id.clone(),
            comment_id: Some(new_id("cm_", |c| state.threads.id_exists(c))),
            agent: agent.trim().to_string(),
            body: normalized(body),
            reanchor,
        },
    )?;
    finish(ctx, &id, agent, "reopened".to_string(), "reopen")
}

fn normalized(body: &str) -> Option<String> {
    if body.trim().is_empty() {
        None
    } else {
        Some(body.trim().to_string())
    }
}

/// Refresh derived state after a mutation and print the outcome.
fn finish(
    ctx: &Ctx,
    id: &str,
    agent: &str,
    what: impl std::fmt::Display,
    verb: &str,
) -> Result<i32> {
    let what = what.to_string();
    let state = load_state(&ctx.repo, &ctx.store)?;
    let t = state
        .threads
        .get(id)
        .ok_or_else(|| Error::new("thread vanished"))?;
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&t.to_json())?);
        return Ok(0);
    }
    if ctx.markdown {
        print!(
            "{}",
            crate::markdown::thread_md(t, read_code(&ctx.repo, t).as_deref(), 0)
        );
        if verb == "reply" && t.status == Status::Outdated {
            println!("_Note: this thread is OUTDATED; the reply is kept as a footnote and does not reopen it._");
        }
        return Ok(0);
    }
    let msg = match verb {
        "reply" => ctx
            .lang
            .t(
                &format!("Replied to [{id}] as {agent} ({what})"),
                &format!("已回复 [{id}]（{agent}，{}）", what_zh_reply(&what)),
            )
            .to_string(),
        _ => {
            let zh = what_zh(&what.to_string());
            ctx.lang
                .t(
                    &format!("Thread [{id}] {what} by {agent}"),
                    &format!("讨论 [{id}] 已由 {agent} {zh}"),
                )
                .to_string()
        }
    };
    println!("{msg}");
    if verb == "reply" && t.status == Status::Outdated {
        println!(
            "{}",
            ctx.lang.t(
                "ℹ thread is OUTDATED: the reply is kept as a footnote and does not reopen it.",
                "ℹ 该线程已 OUTDATED：回复仅作为脚注保留，不会重新打开或阻塞门禁。",
            )
        );
    }
    Ok(0)
}

fn what_zh_reply(what: &str) -> String {
    match what.split_once(", comment ") {
        Some((floor, comment)) => {
            format!("{} 楼，评论 {comment}", floor.trim_start_matches("floor #"))
        }
        None => what.to_string(),
    }
}

fn what_zh(what: &str) -> String {
    if what.starts_with("closed as wontfix") {
        "关闭（wontfix）".to_string()
    } else if what.starts_with("closed as") {
        "关闭（resolved）".to_string()
    } else {
        "重新打开".to_string()
    }
}
