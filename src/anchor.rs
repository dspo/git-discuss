//! Content hashing and line remapping — the core of the "double-mode anchoring".
//!
//! Threads are anchored to a git blob SHA-1 (sha1 of `"<len>\0"`-prefixed content), not to a
//! commit, so untracked and working-tree files can be discussed just like committed ones.

use sha1::{Digest, Sha1};
use similar::{Algorithm, DiffTag, TextDiff};

/// Plain SHA-1 of `bytes` as lowercase hex.
pub fn sha1_hex(bytes: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(bytes);
    to_hex(&h.finalize())
}

/// Git blob id of `content`: `sha1("blob " + len + "\0" + content)`.
pub fn blob_sha1(content: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", content.len()).as_bytes());
    h.update(content);
    to_hex(&h.finalize())
}

fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0xf) as usize] as char);
    }
    s
}

/// Split `text` into lines without terminators (CRLF tolerated). Empty text has zero lines.
pub fn lines_of(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
        .iter_mut()
        .for_each(|l| *l = l.strip_suffix('\r').unwrap_or(l));
    lines
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapped {
    /// Lines untouched and at the same position.
    Same,
    /// Lines untouched but moved to a new position.
    Shifted { start: usize, end: usize },
    /// At least one anchored line was edited or deleted.
    Changed,
}

/// Map a 1-based inclusive line range from `old` to `new` using a line-level Myers diff.
pub fn remap(old: &[&str], new: &[&str], start: usize, end: usize) -> Mapped {
    if start == 0 || end < start || end > old.len() {
        return Mapped::Changed;
    }
    let diff = TextDiff::configure()
        .algorithm(diff_algorithm())
        .diff_slices(old, new);
    const MISSING: usize = usize::MAX;
    let mut map = vec![MISSING; old.len()];
    for op in diff.ops() {
        if op.tag() == DiffTag::Equal {
            for i in 0..op.old_range().len() {
                map[op.old_range().start + i] = op.new_range().start + i;
            }
        }
    }
    let (s, e) = (start - 1, end - 1);
    if (s..=e).any(|i| map[i] == MISSING) {
        return Mapped::Changed;
    }
    let ns = map[s] + 1;
    let ne = map[e] + 1;
    if ns == start && ne == end {
        Mapped::Same
    } else {
        Mapped::Shifted { start: ns, end: ne }
    }
}

fn diff_algorithm() -> Algorithm {
    match std::env::var("GIT_DISCUSS_DIFF").as_deref() {
        Ok("patience") => Algorithm::Patience,
        Ok("lcs") => Algorithm::Lcs,
        _ => Algorithm::Myers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<&str> {
        lines_of(s)
    }

    #[test]
    fn blob_hash_matches_git() {
        // `printf 'hello\n' | git hash-object --stdin`
        assert_eq!(
            blob_sha1(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        // empty blob
        assert_eq!(blob_sha1(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    }

    #[test]
    fn line_splitting() {
        assert!(lines("").is_empty());
        assert_eq!(lines("a\nb\n"), vec!["a", "b"]);
        assert_eq!(lines("a\nb"), vec!["a", "b"]);
        assert_eq!(lines("a\r\nb\r\n"), vec!["a", "b"]);
        assert_eq!(lines("\n\n"), vec!["", ""]);
    }

    #[test]
    fn insertion_before_shifts_lines() {
        let old = lines("a\nb\nc\nd\ne\n");
        let new = lines("x\ny\na\nb\nc\nd\ne\n");
        assert_eq!(
            remap(&old, &new, 5, 5),
            Mapped::Shifted { start: 7, end: 7 }
        );
        assert_eq!(
            remap(&old, &new, 2, 3),
            Mapped::Shifted { start: 4, end: 5 }
        );
    }

    #[test]
    fn deletion_before_shifts_up() {
        let old = lines("a\nb\nc\nd\ne\n");
        let new = lines("a\nc\nd\ne\n");
        assert_eq!(
            remap(&old, &new, 5, 5),
            Mapped::Shifted { start: 4, end: 4 }
        );
    }

    #[test]
    fn editing_anchored_line_marks_changed() {
        let old = lines("a\nb\nc\nd\ne\n");
        let new = lines("a\nb\nC\nd\ne\n");
        assert_eq!(remap(&old, &new, 3, 3), Mapped::Changed);
        assert_eq!(remap(&old, &new, 3, 4), Mapped::Changed);
        assert_eq!(remap(&old, &new, 4, 5), Mapped::Same);
    }

    #[test]
    fn insertion_inside_range_expands_it() {
        let old = lines("a\nb\nc\nd\ne\n");
        let new = lines("a\nb\nx\ny\nc\nd\ne\n");
        assert_eq!(
            remap(&old, &new, 1, 3),
            Mapped::Shifted { start: 1, end: 5 }
        );
        assert_eq!(
            remap(&old, &new, 4, 5),
            Mapped::Shifted { start: 6, end: 7 }
        );
    }

    #[test]
    fn deleting_anchored_line_marks_changed() {
        let old = lines("a\nb\nc\n");
        let new = lines("a\nc\n");
        assert_eq!(remap(&old, &new, 2, 2), Mapped::Changed);
    }

    #[test]
    fn identical_content_is_same() {
        let l = lines("fn main() {\n    println!(\"hi\");\n}\n");
        assert_eq!(remap(&l, &l, 2, 2), Mapped::Same);
    }

    #[test]
    fn out_of_range_is_changed() {
        let l = lines("a\n");
        assert_eq!(remap(&l, &l, 5, 5), Mapped::Changed);
        assert_eq!(remap(&l, &l, 0, 1), Mapped::Changed);
    }
}
