//! Domain model: the append-only event log and the thread / review state derived from it.
//!
//! Nothing in `events.jsonl` is ever rewritten. Edits append an `edit` event that *folds* into
//! the target message at read time (`edited: true`, audit trail kept in `edits`); review verdicts
//! append `review` events and the *latest decisive* verdict per agent is what the gate reads.

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Blocking,
    Warning,
    Nitpick,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Blocking => "blocking",
            Severity::Warning => "warning",
            Severity::Nitpick => "nitpick",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    Open,
    Closed,
    Outdated,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Open => "OPEN",
            Status::Closed => "CLOSED",
            Status::Outdated => "OUTDATED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Resolution {
    Resolved,
    Wontfix,
}

/// Top-level review verdicts, aligned with GitHub PR reviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Approve,
    ApproveWithComments,
    RequestChanges,
    Comment,
}

impl Verdict {
    /// Display name used by the sign-off matrix.
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Approve => "APPROVED",
            Verdict::ApproveWithComments => "APPROVE_WITH_COMMENTS",
            Verdict::RequestChanges => "REQUEST_CHANGES",
            Verdict::Comment => "COMMENT",
        }
    }

    /// `request-changes` blocks the gate until the same agent posts a new decisive verdict.
    pub fn is_blocking(self) -> bool {
        self == Verdict::RequestChanges
    }

    /// `comment` reviews never change the gate state, so they do not replace a standing verdict.
    pub fn is_decisive(self) -> bool {
        self != Verdict::Comment
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// File changed elsewhere; anchor blob refreshed, lines unchanged.
    Anchored,
    /// Anchor lines moved but their content is intact.
    Shifted,
    /// Anchor lines were edited or deleted; the thread no longer applies.
    Outdated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PostKind {
    Reply,
    Close,
    Reopen,
}

/// Where a thread is attached: 1-based inclusive line range plus the blob the range refers to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub start: usize,
    pub end: usize,
    pub blob: String,
}

impl Anchor {
    pub fn new(start: usize, end: usize, blob: impl Into<String>) -> Anchor {
        Anchor {
            start,
            end,
            blob: blob.into(),
        }
    }
}

/// One entry of the edit audit trail of a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditRecord {
    pub ts: String,
    pub agent: String,
    pub body: Option<String>,
    pub severity: Option<Severity>,
}

/// A floor inside a thread (reply, or the remark that closed / reopened it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Post {
    /// `cm_XXXXXX`; None only for events written before comment ids existed.
    pub id: Option<String>,
    pub agent: String,
    pub body: String,
    pub ts: String,
    pub kind: PostKind,
    /// Extra annotation for Close/Reopen posts, e.g. `resolved`, `wontfix`.
    pub note: Option<String>,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub edits: Vec<EditRecord>,
}

/// A review session: one agent's verdict plus summary, associated with its active inline threads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub agent: String,
    pub verdict: Verdict,
    pub summary: String,
    pub ts: String,
    /// Threads the review was published with (the agent's OPEN threads at that time).
    pub threads: Vec<String>,
}

impl Review {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "agent": self.agent,
            "verdict": self.verdict,
            "verdict_label": self.verdict.label(),
            "summary": self.summary,
            "ts": self.ts,
            "threads": self.threads,
        })
    }
}

/// One line of `events.jsonl`. The log is the source of truth; everything else is derived.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Add {
        seq: u64,
        ts: String,
        thread: String,
        agent: String,
        file: String,
        start: usize,
        end: usize,
        severity: Severity,
        body: String,
        blob: String,
        /// HEAD at creation time, for provenance only.
        head: Option<String>,
    },
    Reply {
        seq: u64,
        ts: String,
        thread: String,
        /// Id of the new comment (`cm_…`), addressable by `edit`.
        #[serde(default)]
        comment_id: Option<String>,
        agent: String,
        body: String,
    },
    Close {
        seq: u64,
        ts: String,
        thread: String,
        #[serde(default)]
        comment_id: Option<String>,
        agent: String,
        resolution: Resolution,
        body: Option<String>,
    },
    Reopen {
        seq: u64,
        ts: String,
        thread: String,
        #[serde(default)]
        comment_id: Option<String>,
        agent: String,
        body: Option<String>,
        /// New anchor when a thread is re-opened after being OUTDATED.
        reanchor: Option<Anchor>,
    },
    /// Edit a message in place. `thread` is the containing thread, `target` the thread id itself
    /// or a comment id. Folds into the message at read time; the log keeps every revision.
    Edit {
        seq: u64,
        ts: String,
        thread: String,
        target: String,
        agent: String,
        body: Option<String>,
        severity: Option<Severity>,
    },
    /// Top-level verdict + summary of one agent.
    Review {
        seq: u64,
        ts: String,
        id: String,
        agent: String,
        verdict: Verdict,
        summary: String,
        threads: Vec<String>,
    },
    Reconcile {
        seq: u64,
        ts: String,
        thread: String,
        outcome: Outcome,
        from: Anchor,
        to: Option<Anchor>,
        reason: Option<String>,
    },
}

impl Event {
    pub fn seq(&self) -> u64 {
        match self {
            Event::Add { seq, .. }
            | Event::Reply { seq, .. }
            | Event::Close { seq, .. }
            | Event::Reopen { seq, .. }
            | Event::Edit { seq, .. }
            | Event::Review { seq, .. }
            | Event::Reconcile { seq, .. } => *seq,
        }
    }

    pub fn ts(&self) -> &str {
        match self {
            Event::Add { ts, .. }
            | Event::Reply { ts, .. }
            | Event::Close { ts, .. }
            | Event::Reopen { ts, .. }
            | Event::Edit { ts, .. }
            | Event::Review { ts, .. }
            | Event::Reconcile { ts, .. } => ts,
        }
    }

    /// Id of the thread an event belongs to; reviews are worktree-scoped and have none.
    pub fn thread_id(&self) -> Option<&str> {
        match self {
            Event::Add { thread, .. }
            | Event::Reply { thread, .. }
            | Event::Close { thread, .. }
            | Event::Reopen { thread, .. }
            | Event::Edit { thread, .. }
            | Event::Reconcile { thread, .. } => Some(thread),
            Event::Review { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub ts: String,
    pub outcome: Outcome,
    pub from: Anchor,
    pub to: Option<Anchor>,
    pub reason: Option<String>,
}

/// Thread state derived by replaying events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub file: String,
    pub anchor: Anchor,
    pub severity: Severity,
    pub status: Status,
    pub author: String,
    pub body: String,
    pub head: Option<String>,
    pub resolution: Option<Resolution>,
    pub created_at: String,
    pub updated_at: String,
    pub replies: Vec<Post>,
    pub history: Vec<HistoryItem>,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub edits: Vec<EditRecord>,
}

impl Thread {
    pub fn location(&self) -> String {
        if self.anchor.start == self.anchor.end {
            format!("{}:{}", self.file, self.anchor.start)
        } else {
            format!("{}:{}-{}", self.file, self.anchor.start, self.anchor.end)
        }
    }

    pub fn post_count(&self) -> usize {
        self.replies.len()
    }

    /// Agent who spoke last (the author when there are no replies).
    pub fn last_speaker(&self) -> &str {
        self.replies
            .last()
            .map(|p| p.agent.as_str())
            .unwrap_or(&self.author)
    }

    /// JSON shape used by `--json`.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "file": self.file,
            "location": self.location(),
            "start": self.anchor.start,
            "end": self.anchor.end,
            "severity": self.severity,
            "status": self.status,
            "resolution": self.resolution,
            "author": self.author,
            "body": self.body,
            "edited": self.edited,
            "edits": self.edits,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "blob": self.anchor.blob,
            "head": self.head,
            "replies": self.replies,
        })
    }
}

/// What an `edit` target resolved to.
#[derive(Debug, Clone)]
pub enum Target<'a> {
    Thread(&'a Thread),
    Post { thread: &'a Thread, post: &'a Post },
}

impl<'a> Target<'a> {
    pub fn thread(&self) -> &Thread {
        match self {
            Target::Thread(t) => t,
            Target::Post { thread, .. } => thread,
        }
    }

    pub fn target_id(&self) -> &str {
        match self {
            Target::Thread(t) => &t.id,
            Target::Post { post, .. } => post.id.as_deref().unwrap_or(""),
        }
    }

    pub fn author(&self) -> &str {
        match self {
            Target::Thread(t) => &t.author,
            Target::Post { post, .. } => &post.agent,
        }
    }

    pub fn body(&self) -> &str {
        match self {
            Target::Thread(t) => &t.body,
            Target::Post { post, .. } => &post.body,
        }
    }
}

/// Ordered collection of threads and reviews with id lookup.
#[derive(Debug, Default)]
pub struct Threads {
    pub list: Vec<Thread>,
    pub reviews: Vec<Review>,
}

impl Threads {
    pub fn get(&self, id: &str) -> Option<&Thread> {
        self.list.iter().find(|t| t.id.eq_ignore_ascii_case(id))
    }

    /// Exact id, or a unique prefix of one (so `th_01J9` finds `th_01J9X8`).
    pub fn find(&self, id_or_prefix: &str) -> Result<&Thread> {
        if let Some(t) = self.get(id_or_prefix) {
            return Ok(t);
        }
        let needle = id_or_prefix.to_ascii_lowercase();
        let matches: Vec<&Thread> = self
            .list
            .iter()
            .filter(|t| t.id.to_ascii_lowercase().starts_with(&needle))
            .collect();
        match matches.len() {
            1 => Ok(matches[0]),
            0 => Err(Error::new(format!("thread {id_or_prefix} not found"))),
            n => Err(Error::new(format!(
                "thread prefix {id_or_prefix} is ambiguous ({n} matches)"
            ))),
        }
    }

    /// Find a post (any kind) by id or unique prefix across all threads.
    pub fn find_post(&self, id_or_prefix: &str) -> Result<(&Thread, &Post)> {
        let needle = id_or_prefix.to_ascii_lowercase();
        let mut matches: Vec<(&Thread, &Post)> = Vec::new();
        for t in &self.list {
            for p in &t.replies {
                if let Some(id) = &p.id {
                    if id.eq_ignore_ascii_case(id_or_prefix) {
                        return Ok((t, p));
                    }
                    if id.to_ascii_lowercase().starts_with(&needle) {
                        matches.push((t, p));
                    }
                }
            }
        }
        match matches.len() {
            1 => Ok(matches[0]),
            0 => Err(Error::new(format!("comment {id_or_prefix} not found"))),
            n => Err(Error::new(format!(
                "comment prefix {id_or_prefix} is ambiguous ({n} matches)"
            ))),
        }
    }

    /// Resolve a thread id (`th_…`) or a comment id (`cm_…`) for `edit`.
    pub fn find_target(&self, id: &str) -> Result<Target<'_>> {
        let lower = id.to_ascii_lowercase();
        if lower.starts_with("cm_") {
            return self
                .find_post(id)
                .map(|(t, p)| Target::Post { thread: t, post: p });
        }
        if lower.starts_with("th_") {
            return self.find(id).map(Target::Thread);
        }
        // No prefix hint: try threads first, then comments.
        match self.find(id) {
            Ok(t) => Ok(Target::Thread(t)),
            Err(_) => self
                .find_post(id)
                .map(|(t, p)| Target::Post { thread: t, post: p }),
        }
    }

    /// Find a review (any age, superseded or standing) by id or unique prefix.
    pub fn find_review(&self, id_or_prefix: &str) -> Result<&Review> {
        if let Some(r) = self
            .reviews
            .iter()
            .find(|r| r.id.eq_ignore_ascii_case(id_or_prefix))
        {
            return Ok(r);
        }
        let needle = id_or_prefix.to_ascii_lowercase();
        let matches: Vec<&Review> = self
            .reviews
            .iter()
            .filter(|r| r.id.to_ascii_lowercase().starts_with(&needle))
            .collect();
        match matches.len() {
            1 => Ok(matches[0]),
            0 => Err(Error::new(format!("review {id_or_prefix} not found"))),
            n => Err(Error::new(format!(
                "review prefix {id_or_prefix} is ambiguous ({n} matches)"
            ))),
        }
    }

    /// The review that replaced `r` as its agent's standing verdict, if any.
    pub fn superseded_by(&self, r: &Review) -> Option<&Review> {
        let standing = self
            .standing_reviews()
            .into_iter()
            .find(|s| s.agent == r.agent)?;
        if standing.id != r.id && standing.ts > r.ts {
            Some(standing)
        } else {
            None
        }
    }

    /// Whether any thread, comment or review already uses `id`.
    pub fn id_exists(&self, id: &str) -> bool {
        self.list
            .iter()
            .any(|t| t.id == id || t.replies.iter().any(|p| p.id.as_deref() == Some(id)))
            || self.reviews.iter().any(|r| r.id == id)
    }

    /// Latest decisive verdict per agent; an agent that only ever posted `comment` reviews
    /// shows its latest comment. Sorted by agent name.
    pub fn standing_reviews(&self) -> Vec<&Review> {
        let mut standing: Vec<&Review> = Vec::new();
        for r in &self.reviews {
            match standing.iter_mut().find(|s| s.agent == r.agent) {
                Some(s) => {
                    if r.verdict.is_decisive() || !s.verdict.is_decisive() {
                        *s = r;
                    }
                }
                None => standing.push(r),
            }
        }
        standing.sort_by(|a, b| a.agent.cmp(&b.agent));
        standing
    }

    /// Standing verdicts that block the gate.
    pub fn blocking_reviews(&self) -> Vec<&Review> {
        self.standing_reviews()
            .into_iter()
            .filter(|r| r.verdict.is_blocking())
            .collect()
    }
}

/// Fold the event log into thread and review state.
pub fn replay(events: &[Event]) -> Threads {
    let mut threads = Threads::default();
    for ev in events {
        match ev {
            Event::Add {
                seq: _,
                ts,
                thread,
                agent,
                file,
                start,
                end,
                severity,
                body,
                blob,
                head,
            } => threads.list.push(Thread {
                id: thread.clone(),
                file: file.clone(),
                anchor: Anchor::new(*start, *end, blob.clone()),
                severity: *severity,
                status: Status::Open,
                author: agent.clone(),
                body: body.clone(),
                head: head.clone(),
                resolution: None,
                created_at: ts.clone(),
                updated_at: ts.clone(),
                replies: Vec::new(),
                history: Vec::new(),
                edited: false,
                edits: Vec::new(),
            }),
            Event::Review {
                ts: _,
                id,
                agent,
                verdict,
                summary,
                threads: associated,
                ..
            } => threads.reviews.push(Review {
                id: id.clone(),
                agent: agent.clone(),
                verdict: *verdict,
                summary: summary.clone(),
                ts: ev.ts().to_string(),
                threads: associated.clone(),
            }),
            other => {
                let id = other.thread_id().unwrap_or_default().to_string();
                if let Some(t) = threads.list.iter_mut().find(|t| t.id == id) {
                    apply_event(t, other);
                }
            }
        }
    }
    threads
}

/// Apply a thread-scoped non-Add event to a thread (shared by replay and the reconciler).
pub fn apply_event(t: &mut Thread, ev: &Event) {
    t.updated_at = ev.ts().to_string();
    match ev {
        Event::Add { .. } | Event::Review { .. } => unreachable!("not thread-scoped"),
        Event::Reply {
            comment_id,
            agent,
            body,
            ts,
            ..
        } => t.replies.push(Post {
            id: comment_id.clone(),
            agent: agent.clone(),
            body: body.clone(),
            ts: ts.clone(),
            kind: PostKind::Reply,
            note: None,
            edited: false,
            edits: Vec::new(),
        }),
        Event::Close {
            comment_id,
            agent,
            resolution,
            body,
            ts,
            ..
        } => {
            t.status = Status::Closed;
            t.resolution = Some(*resolution);
            if body.as_deref().is_some_and(|b| !b.trim().is_empty()) {
                t.replies.push(Post {
                    id: comment_id.clone(),
                    agent: agent.clone(),
                    body: body.clone().unwrap_or_default(),
                    ts: ts.clone(),
                    kind: PostKind::Close,
                    note: Some(resolution_label(*resolution).to_string()),
                    edited: false,
                    edits: Vec::new(),
                });
            }
        }
        Event::Reopen {
            comment_id,
            agent,
            body,
            ts,
            reanchor,
            ..
        } => {
            t.status = Status::Open;
            t.resolution = None;
            if let Some(a) = reanchor {
                t.anchor = a.clone();
            }
            if body.as_deref().is_some_and(|b| !b.trim().is_empty()) {
                t.replies.push(Post {
                    id: comment_id.clone(),
                    agent: agent.clone(),
                    body: body.clone().unwrap_or_default(),
                    ts: ts.clone(),
                    kind: PostKind::Reopen,
                    note: Some("reopened".to_string()),
                    edited: false,
                    edits: Vec::new(),
                });
            }
        }
        Event::Edit {
            target,
            agent,
            body,
            severity,
            ts,
            ..
        } => {
            let record = EditRecord {
                ts: ts.clone(),
                agent: agent.clone(),
                body: body.clone(),
                severity: *severity,
            };
            if target == &t.id {
                if body.is_some() {
                    t.body = body.clone().unwrap_or_default();
                    t.edited = true;
                }
                if severity.is_some() {
                    t.severity = severity.unwrap_or(t.severity);
                }
                t.edits.push(record);
            } else if let Some(p) = t
                .replies
                .iter_mut()
                .find(|p| p.id.as_deref() == Some(target.as_str()))
            {
                if body.is_some() {
                    p.body = body.clone().unwrap_or_default();
                    p.edited = true;
                }
                p.edits.push(record);
            }
        }
        Event::Reconcile {
            outcome,
            from,
            to,
            reason,
            ts,
            ..
        } => {
            t.history.push(HistoryItem {
                ts: ts.clone(),
                outcome: *outcome,
                from: from.clone(),
                to: to.clone(),
                reason: reason.clone(),
            });
            if let Some(a) = to {
                t.anchor = a.clone();
            }
            if *outcome == Outcome::Outdated {
                t.status = Status::Outdated;
            }
        }
    }
}

fn resolution_label(r: Resolution) -> &'static str {
    match r {
        Resolution::Resolved => "resolved",
        Resolution::Wontfix => "wontfix",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> Event {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn edit_folds_into_thread_and_comment() {
        let events = vec![
            ev(
                r#"{"type":"add","seq":1,"ts":"t1","thread":"th_A","agent":"sec","file":"f.rs","start":3,"end":3,"severity":"blocking","body":"original","blob":"b"}"#,
            ),
            ev(
                r#"{"type":"reply","seq":2,"ts":"t2","thread":"th_A","comment_id":"cm_B","agent":"coder","body":"reply"}"#,
            ),
            ev(
                r#"{"type":"edit","seq":3,"ts":"t3","thread":"th_A","target":"th_A","agent":"sec","body":"fixed","severity":"warning"}"#,
            ),
            ev(
                r#"{"type":"edit","seq":4,"ts":"t4","thread":"th_A","target":"cm_B","agent":"coder","body":"reply (edited)"}"#,
            ),
            ev(
                r#"{"type":"reply","seq":5,"ts":"t5","thread":"th_A","comment_id":"cm_C","agent":"sec","body":"legacy reply without id"}"#,
            ),
        ];
        let t = replay(&events);
        let th = t.get("th_A").unwrap();
        assert_eq!(th.body, "fixed");
        assert_eq!(th.severity, Severity::Warning);
        assert!(th.edited);
        assert_eq!(th.edits.len(), 1);
        let (thread, post) = t.find_post("cm_B").unwrap();
        assert_eq!(thread.id, "th_A");
        assert_eq!(post.body, "reply (edited)");
        assert!(post.edited);
        // prefix lookup for comments
        assert!(t.find_post("cm_B").is_ok());
        assert!(t.find_target("cm_B").is_ok());
        assert!(matches!(t.find_target("th_A").unwrap(), Target::Thread(_)));
        assert!(t.id_exists("cm_C"));
    }

    #[test]
    fn old_events_without_comment_ids_still_parse() {
        let events = vec![
            ev(
                r#"{"type":"add","seq":1,"ts":"t1","thread":"th_A","agent":"sec","file":"f.rs","start":3,"end":3,"severity":"blocking","body":"original","blob":"b","head":null}"#,
            ),
            ev(
                r#"{"type":"reply","seq":2,"ts":"t2","thread":"th_A","agent":"coder","body":"reply"}"#,
            ),
        ];
        let t = replay(&events);
        assert_eq!(t.get("th_A").unwrap().replies[0].id, None);
        assert!(t.find_post("cm_B").is_err());
    }

    #[test]
    fn standing_verdict_ignores_comment_after_request_changes() {
        let r = |seq, agent: &str, verdict: &str, ts: &str| {
            ev(&format!(
                r#"{{"type":"review","seq":{seq},"ts":"{ts}","id":"rv_{seq}","agent":"{agent}","verdict":"{verdict}","summary":"s","threads":[]}}"#
            ))
        };
        let events = vec![
            r(1, "sec", "request-changes", "t1"),
            r(2, "arch", "approve", "t2"),
            r(3, "sec", "comment", "t3"),
            r(4, "perf", "comment", "t4"),
            r(5, "arch", "approve-with-comments", "t5"),
        ];
        let t = replay(&events);
        let standing = t.standing_reviews();
        let names: Vec<(&str, Verdict)> = standing
            .iter()
            .map(|r| (r.agent.as_str(), r.verdict))
            .collect();
        assert_eq!(
            names,
            vec![
                ("arch", Verdict::ApproveWithComments),
                ("perf", Verdict::Comment),
                ("sec", Verdict::RequestChanges),
            ]
        );
        let blocking = t.blocking_reviews();
        assert_eq!(blocking.len(), 1);
        assert_eq!(blocking[0].agent, "sec");
        // re-approve clears it
        let t = replay(&[events, vec![r(6, "sec", "approve", "t6")]].concat());
        assert!(t.blocking_reviews().is_empty());
    }
}
