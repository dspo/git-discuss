//! Domain model: the append-only event log and the thread state derived from it.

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Post {
    pub agent: String,
    pub body: String,
    pub ts: String,
    pub kind: PostKind,
    /// Extra annotation for Close/Reopen posts, e.g. `resolved`, `wontfix`.
    pub note: Option<String>,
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
        agent: String,
        body: String,
    },
    Close {
        seq: u64,
        ts: String,
        thread: String,
        agent: String,
        resolution: Resolution,
        body: Option<String>,
    },
    Reopen {
        seq: u64,
        ts: String,
        thread: String,
        agent: String,
        body: Option<String>,
        /// New anchor when a thread is re-opened after being OUTDATED.
        reanchor: Option<Anchor>,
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
            | Event::Reconcile { seq, .. } => *seq,
        }
    }

    pub fn ts(&self) -> &str {
        match self {
            Event::Add { ts, .. }
            | Event::Reply { ts, .. }
            | Event::Close { ts, .. }
            | Event::Reopen { ts, .. }
            | Event::Reconcile { ts, .. } => ts,
        }
    }

    pub fn thread(&self) -> &str {
        match self {
            Event::Add { thread, .. }
            | Event::Reply { thread, .. }
            | Event::Close { thread, .. }
            | Event::Reopen { thread, .. }
            | Event::Reconcile { thread, .. } => thread,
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
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "blob": self.anchor.blob,
            "head": self.head,
            "replies": self.replies,
        })
    }
}

/// Ordered collection of threads with prefix lookup.
#[derive(Debug, Default)]
pub struct Threads {
    pub list: Vec<Thread>,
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
}

/// Fold the event log into thread state.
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
            }),
            other => {
                let id = other.thread().to_string();
                if let Some(t) = threads.list.iter_mut().find(|t| t.id == id) {
                    apply_event(t, other);
                }
            }
        }
    }
    threads
}

/// Apply a non-Add event to a thread (shared by replay and the reconciler).
pub fn apply_event(t: &mut Thread, ev: &Event) {
    t.updated_at = ev.ts().to_string();
    match ev {
        Event::Add { .. } => unreachable!("Add events create threads"),
        Event::Reply {
            agent, body, ts, ..
        } => t.replies.push(Post {
            agent: agent.clone(),
            body: body.clone(),
            ts: ts.clone(),
            kind: PostKind::Reply,
            note: None,
        }),
        Event::Close {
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
                    agent: agent.clone(),
                    body: body.clone().unwrap_or_default(),
                    ts: ts.clone(),
                    kind: PostKind::Close,
                    note: Some(resolution_label(*resolution).to_string()),
                });
            }
        }
        Event::Reopen {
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
                    agent: agent.clone(),
                    body: body.clone().unwrap_or_default(),
                    ts: ts.clone(),
                    kind: PostKind::Reopen,
                    note: Some("reopened".to_string()),
                });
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
