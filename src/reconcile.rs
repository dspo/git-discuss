//! Lazy reconcile: compare each thread's anchor blob with the file on disk and
//! either refresh the anchor, shift the line range, or mark the thread OUTDATED.

use std::fs;

use crate::anchor::{blob_sha1, lines_of, remap, Mapped};
use crate::error::Result;
use crate::git::{self, Repo};
use crate::model::{apply_event, Anchor, Event, Outcome, Status, Thread, Threads};
use crate::store::Store;
use crate::time::now_iso;

pub struct Reconciler<'a> {
    pub repo: &'a Repo,
    pub store: &'a Store,
}

#[derive(Debug, Default)]
pub struct ReconcileSummary {
    pub anchored: usize,
    pub shifted: usize,
    pub outdated: usize,
}

impl Reconciler<'_> {
    /// Reconcile every non-OUTDATED thread. Emits and applies events (not appended — caller does that).
    pub fn run(
        &self,
        threads: &mut Threads,
        first_seq: u64,
    ) -> Result<(Vec<Event>, ReconcileSummary)> {
        let mut events = Vec::new();
        let mut summary = ReconcileSummary::default();
        let ts = now_iso();
        let mut seq = first_seq;
        for i in 0..threads.list.len() {
            let t = &threads.list[i];
            if t.status == Status::Outdated || self.repo.work_tree.is_none() {
                continue;
            }
            let path = self.repo.abs_path(&t.file);
            let bytes = match fs::read(&path) {
                Ok(b) => b,
                Err(_) => {
                    if t.status == Status::Open {
                        let ev =
                            self.event(seq, &ts, t, Outcome::Outdated, None, Some("file-deleted"));
                        seq += 1;
                        apply_event(&mut threads.list[i], &ev);
                        summary.outdated += 1;
                        events.push(ev);
                    }
                    continue;
                }
            };
            let sha = blob_sha1(&bytes);
            if sha == t.anchor.blob {
                continue;
            }
            let new_text = String::from_utf8_lossy(&bytes);
            let new_lines = lines_of(&new_text);
            let old = self.store.get_snapshot(&t.anchor.blob).or_else(|| {
                git::cat_file_blob(self.repo.work_tree.as_deref().unwrap(), &t.anchor.blob)
            });
            let Some(old) = old else {
                // No base text to diff against: keep the position, just refresh the anchor.
                self.store.put_snapshot(&sha, &bytes)?;
                let to = Anchor::new(t.anchor.start, t.anchor.end, sha);
                let ev = self.event(
                    seq,
                    &ts,
                    t,
                    Outcome::Anchored,
                    Some(to),
                    Some("snapshot-missing"),
                );
                seq += 1;
                apply_event(&mut threads.list[i], &ev);
                summary.anchored += 1;
                events.push(ev);
                continue;
            };
            let old_text = String::from_utf8_lossy(&old);
            let old_lines = lines_of(&old_text);
            match remap(&old_lines, &new_lines, t.anchor.start, t.anchor.end) {
                Mapped::Same => {
                    self.store.put_snapshot(&sha, &bytes)?;
                    let to = Anchor::new(t.anchor.start, t.anchor.end, sha);
                    let ev = self.event(seq, &ts, t, Outcome::Anchored, Some(to), None);
                    seq += 1;
                    apply_event(&mut threads.list[i], &ev);
                    summary.anchored += 1;
                    events.push(ev);
                }
                Mapped::Shifted { start, end } => {
                    self.store.put_snapshot(&sha, &bytes)?;
                    let to = Anchor::new(start, end, sha);
                    let ev = self.event(seq, &ts, t, Outcome::Shifted, Some(to), None);
                    seq += 1;
                    apply_event(&mut threads.list[i], &ev);
                    summary.shifted += 1;
                    events.push(ev);
                }
                Mapped::Changed => {
                    if t.status == Status::Open {
                        let ev =
                            self.event(seq, &ts, t, Outcome::Outdated, None, Some("lines-changed"));
                        seq += 1;
                        apply_event(&mut threads.list[i], &ev);
                        summary.outdated += 1;
                        events.push(ev);
                    } else {
                        // Closed threads keep their position; only the anchor blob moves on.
                        self.store.put_snapshot(&sha, &bytes)?;
                        let to = Anchor::new(t.anchor.start, t.anchor.end, sha);
                        let ev = self.event(
                            seq,
                            &ts,
                            t,
                            Outcome::Anchored,
                            Some(to),
                            Some("lines-changed"),
                        );
                        seq += 1;
                        apply_event(&mut threads.list[i], &ev);
                        summary.anchored += 1;
                        events.push(ev);
                    }
                }
            }
        }
        Ok((events, summary))
    }

    fn event(
        &self,
        seq: u64,
        ts: &str,
        t: &Thread,
        outcome: Outcome,
        to: Option<Anchor>,
        reason: Option<&str>,
    ) -> Event {
        Event::Reconcile {
            seq,
            ts: ts.to_string(),
            thread: t.id.clone(),
            outcome,
            from: t.anchor.clone(),
            to,
            reason: reason.map(str::to_string),
        }
    }
}
