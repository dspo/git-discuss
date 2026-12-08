//! Markdown rendering for agents: stable English labels, explicit ids, no ANSI, no box drawing.
//!
//! Threads become `###` sections with a line-numbered code block and the discussion as nested
//! blockquotes (one quote level per floor, like GitHub); reviews and the gate become tables and
//! bullet lists. Everything an agent needs to act — ids to `reply` / `edit` / `close`, line
//! numbers, statuses — is spelled out in the text.

use crate::model::{PostKind, Review, Thread};

fn resolution_label(r: crate::model::Resolution) -> &'static str {
    match r {
        crate::model::Resolution::Resolved => "resolved",
        crate::model::Resolution::Wontfix => "wontfix",
    }
}

/// A thread: heading with id · location · status · severity, metadata, code, discussion.
pub fn thread_md(t: &Thread, code: Option<&[String]>, context: usize) -> String {
    let mut out = format!(
        "### {} · {} · {} · {}\n\n",
        t.id,
        t.location(),
        t.status.label(),
        t.severity.label()
    );
    out.push_str(&format!(
        "- author: **{}**{}\n",
        t.author,
        if t.edited { " _(edited)_" } else { "" }
    ));
    out.push_str(&format!(
        "- created: {} · updated: {}\n",
        t.created_at, t.updated_at
    ));
    if let Some(r) = t.resolution {
        out.push_str(&format!("- resolution: {}\n", resolution_label(r)));
    }
    out.push('\n');
    if let Some(lines) = code {
        out.push_str(&code_block(lines, t.anchor.start, t.anchor.end, context));
        out.push('\n');
    }
    out.push_str(&discussion_md(t));
    out.push('\n');
    out
}

/// File excerpt; anchored lines are marked with `>` after the line-number gutter.
pub fn code_block(lines: &[String], start: usize, end: usize, context: usize) -> String {
    let from = start.saturating_sub(context).max(1);
    let to = (end + context).min(lines.len());
    let mut s = String::from("```\n");
    for ln in from..=to {
        let marker = if ln >= start && ln <= end { ">" } else { " " };
        s.push_str(&format!("{ln:>5} {marker} {}\n", lines[ln - 1]));
    }
    s.push_str("```\n");
    s
}

/// The discussion: one blockquote level per floor, comment ids in parentheses.
pub fn discussion_md(t: &Thread) -> String {
    let mut out = floor(0, &t.author, None, &t.created_at, &t.body, t.edited, None);
    for (i, p) in t.replies.iter().enumerate() {
        let note = match p.kind {
            PostKind::Reply => None,
            PostKind::Close => Some(format!(
                "closed as {}",
                p.note.as_deref().unwrap_or("resolved")
            )),
            PostKind::Reopen => Some("reopened".to_string()),
        };
        out.push_str(&floor(
            i + 1,
            &p.agent,
            p.id.as_deref(),
            &p.ts,
            &p.body,
            p.edited,
            note.as_deref(),
        ));
    }
    out
}

fn floor(
    depth: usize,
    agent: &str,
    id: Option<&str>,
    ts: &str,
    body: &str,
    edited: bool,
    note: Option<&str>,
) -> String {
    let quote = "> ".repeat(depth + 1);
    let mut head = format!("**🤖 {agent}**");
    if let Some(id) = id {
        head.push_str(&format!(" (`{id}`)"));
    }
    if edited {
        head.push_str(" _(edited)_");
    }
    if let Some(n) = note {
        head.push_str(&format!(" _({n})_"));
    }
    let mut s = format!("{quote}{head} · {ts}  \n");
    for line in body.lines() {
        if line.trim().is_empty() {
            s.push_str(&format!("{}\n", quote.trim_end()));
        } else {
            s.push_str(&format!("{quote}{line}\n"));
        }
    }
    s
}

/// Sign-off table: each agent's standing verdict.
pub fn reviews_table(worktree: &str, reviews: &[&Review]) -> String {
    let mut out = format!("## Review Summary — Worktree: {worktree}\n\n");
    if reviews.is_empty() {
        out.push_str("_No reviews yet._\n\n");
        return out;
    }
    out.push_str("| Agent | Verdict | Review | Updated | Threads | Summary |\n");
    out.push_str("| --- | --- | --- | --- | --- | --- |\n");
    for r in reviews {
        out.push_str(&format!(
            "| {} | {} | `{}` | {} | {} | {} |\n",
            r.agent,
            r.verdict.label(),
            r.id,
            r.ts,
            r.threads.len(),
            cell(&r.summary)
        ));
    }
    out.push('\n');
    out
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// Gate state: PASS, or BLOCKED with the reasons and the commands that unblock it.
pub fn gate_md(scope: &str, threads: &[&Thread], reviews: &[&Review]) -> String {
    if threads.is_empty() && reviews.is_empty() {
        return format!("## {scope} gate: PASS\n\n");
    }
    let mut out = format!("## {scope} gate: BLOCKED\n\n");
    if !threads.is_empty() {
        out.push_str(&format!("Blocking threads ({}):\n\n", threads.len()));
        for t in threads {
            out.push_str(&format!(
                "- `{}` · {} · {} · {} — _{}_\n",
                t.id,
                t.location(),
                t.severity.label(),
                t.author,
                cell(&t.body)
            ));
        }
        out.push('\n');
    }
    if !reviews.is_empty() {
        out.push_str(&format!(
            "Reviewers still requesting changes ({}):\n\n",
            reviews.len()
        ));
        for r in reviews {
            out.push_str(&format!(
                "- {} (`{}`) — _{}_\n",
                r.agent,
                r.id,
                cell(&r.summary)
            ));
        }
        out.push('\n');
    }
    out.push_str("How to unblock:\n\n");
    for t in threads {
        out.push_str(&format!(
            "- `git discuss close {} --agent <name> --resolution resolved|wontfix --body \"...\"` or fix the code (the thread becomes OUTDATED automatically)\n",
            t.id
        ));
    }
    for r in reviews {
        out.push_str(&format!(
            "- `git discuss review --agent {} --verdict approve|approve-with-comments --summary \"...\"` (same agent that requested changes)\n",
            r.agent
        ));
    }
    out
}

/// A review session, with the threads it was published with and the agent's other verdicts.
pub fn review_md(
    r: &Review,
    superseded: Option<&Review>,
    threads: &[&Thread],
    others: &[&Review],
) -> String {
    let mut out = format!("## Review {} — {}\n\n", r.id, r.verdict.label());
    out.push_str(&format!("- agent: **{}**\n", r.agent));
    out.push_str(&format!("- time: {}\n", r.ts));
    match superseded {
        Some(s) => out.push_str(&format!(
            "- status: superseded by `{}` ({}), this verdict no longer gates\n",
            s.id,
            s.verdict.label()
        )),
        None => out.push_str("- status: **current** (this is the agent's standing verdict)\n"),
    }
    out.push_str(&format!("- threads: {}\n\n", r.threads.len()));
    out.push_str("### Summary\n\n");
    out.push_str(r.summary.trim_end());
    out.push_str("\n\n");
    if !threads.is_empty() {
        out.push_str("### Threads\n\n| Thread | Location | Severity | Status | Author |\n| --- | --- | --- | --- | --- |\n");
        for t in threads {
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} |\n",
                t.id,
                t.location(),
                t.severity.label(),
                t.status.label(),
                t.author
            ));
        }
        out.push('\n');
    }
    if !others.is_empty() {
        out.push_str(&format!("### Other reviews by {}\n\n", r.agent));
        for o in others {
            out.push_str(&format!(
                "- `{}` · {} · {}\n",
                o.id,
                o.verdict.label(),
                o.ts
            ));
        }
        out.push('\n');
    }
    out
}

/// Compact one-line-per-thread list (used by `status --markdown`).
pub fn thread_index(threads: &[&Thread]) -> String {
    let mut out = String::new();
    for t in threads {
        out.push_str(&format!(
            "- `{}` · {} · {} · {} · by {} · {} floor(s)\n",
            t.id,
            t.location(),
            t.status.label(),
            t.severity.label(),
            t.author,
            t.post_count()
        ));
    }
    out
}
