//! Terminal rendering: GitHub-PR-style cards with box drawing, width-aware padding and wrapping.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::model::{Post, PostKind, Status, Thread};

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const BOLD: &str = "\x1b[1m";

pub struct Renderer {
    pub width: usize,
    pub color: bool,
}

impl Renderer {
    pub fn new(color: bool) -> Renderer {
        Renderer { width: 80, color }
    }

    /// `width` between the `│ ` / ` │` margins.
    fn inner(&self) -> usize {
        self.width - 4
    }

    fn paint(&self, text: &str, color: Option<&str>) -> String {
        match (self.color, color) {
            (true, Some(c)) => format!("{c}{text}{RESET}"),
            _ => text.to_string(),
        }
    }

    fn status_color(status: Status) -> &'static str {
        match status {
            Status::Open => GREEN,
            Status::Closed => CYAN,
            Status::Outdated => DIM,
        }
    }

    /// Render a thread card. `code` holds the current file lines (1-based indexing via `ln - 1`).
    pub fn card(
        &self,
        t: &Thread,
        code: Option<&[String]>,
        context: usize,
        show_id: bool,
    ) -> String {
        let mut out = String::new();
        let loc = t.location();
        let mut title = format!(" {loc} ");
        title.push_str(&self.paint(
            &format!("[{}]", t.status.label()),
            Some(Self::status_color(t.status)),
        ));
        title.push_str(&format!(" [{}]", t.severity.label()));
        if show_id {
            title.push_str(&format!(" {} ", t.id));
        }
        if title.width() > self.inner() {
            title = format!(" {} ", loc);
            if title.width() > self.inner() {
                title = format!(" {} ", truncate(&loc, self.inner().saturating_sub(2)));
            }
        }
        out.push_str(&format!(
            "╭─{}{}─╮\n",
            self.paint(&title, Some(BOLD)),
            "─".repeat(self.inner().saturating_sub(title.width()))
        ));

        if let Some(lines) = code {
            let (start, end) = (t.anchor.start, t.anchor.end);
            let from = start.saturating_sub(context).max(1);
            let to = (end + context).min(lines.len());
            let lnw = to.to_string().len();
            for ln in from..=to {
                let in_range = ln >= start && ln <= end;
                let marker = if in_range { ">" } else { " " };
                let color = if in_range { None } else { Some(DIM) };
                out.push_str(&self.code_line(ln, lnw, marker, &lines[ln - 1], color));
            }
        }

        out.push_str(&format!("├{}┤\n", "─".repeat(self.width - 2)));
        out.push_str(&self.post(
            &Post {
                agent: t.author.clone(),
                body: t.body.clone(),
                ts: t.created_at.clone(),
                kind: PostKind::Reply,
                note: None,
            },
            0,
        ));
        for (i, p) in t.replies.iter().enumerate() {
            out.push_str(&self.post(p, i + 1));
        }
        out.push_str(&format!("╰{}╯\n", "─".repeat(self.width - 2)));
        out
    }

    fn content_line(&self, segments: &[(String, Option<&str>)]) -> String {
        let visible: usize = segments.iter().map(|(s, _)| s.width()).sum();
        let pad = self.inner().saturating_sub(visible);
        let mut line = String::from("│ ");
        for (text, color) in segments {
            line.push_str(&self.paint(text, *color));
        }
        line.push_str(&" ".repeat(pad));
        line.push_str(" │\n");
        line
    }

    fn code_line(
        &self,
        ln: usize,
        lnw: usize,
        marker: &str,
        text: &str,
        color: Option<&str>,
    ) -> String {
        let prefix = format!("{:>lnw$} │ {marker} ", ln);
        let avail = self.inner().saturating_sub(prefix.width());
        let mut segments = vec![(prefix, color)];
        segments.push((truncate(text, avail), color));
        self.content_line(&segments)
    }

    fn post(&self, p: &Post, depth: usize) -> String {
        let depth = depth.min(3);
        let bar = "│ ".repeat(depth);
        let (note, kind_color) = match p.kind {
            PostKind::Reply => (String::new(), None),
            PostKind::Close => (
                format!(" (closed as {})", p.note.as_deref().unwrap_or("resolved")),
                Some(CYAN),
            ),
            PostKind::Reopen => (" (reopened)".to_string(), Some(YELLOW)),
        };
        let head = format!("{bar}🤖 [{}]{note} ", p.agent);
        let head_width = head.width();
        let wrap_width = self.inner().saturating_sub(head_width).max(8);
        let head = self.paint(&head, Some(BOLD));
        let mut out = String::new();
        if p.body.trim().is_empty() {
            out.push_str(&self.content_line(&[(head, None)]));
            return out;
        }
        for (i, para) in wrap_text(&p.body, wrap_width).into_iter().enumerate() {
            if i == 0 {
                let segs = vec![(head.clone(), kind_color), (para, kind_color)];
                out.push_str(&self.content_line(&segs));
            } else {
                let indent = " ".repeat(head_width);
                out.push_str(&self.content_line(&[(indent, None), (para, kind_color)]));
            }
        }
        out
    }
}

/// Cut `s` to fit `max` display columns, appending `…` when something was removed.
pub fn truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let budget = max - 1;
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

/// Greedy wrap by display width, preferring breaks at whitespace, preserving explicit newlines.
pub fn wrap_text(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut line_w = 0;
        // byte offset in `line` just past its last whitespace run
        let mut last_break: Option<usize> = None;
        for ch in para.chars() {
            let cw = ch.width().unwrap_or(0);
            if !line.is_empty() && line_w + cw > width {
                let (head, tail, skip) = if ch.is_whitespace() {
                    // the overflowing char is the separator itself: break before it
                    (line.clone(), String::new(), true)
                } else if let Some(b) = last_break.filter(|b| *b > 0 && *b < line.len()) {
                    (
                        line[..b].to_string(),
                        line[b..].trim_start().to_string(),
                        false,
                    )
                } else {
                    // no break opportunity: hard-split at the edge
                    (line.clone(), String::new(), false)
                };
                if !head.trim_end().is_empty() {
                    out.push(head.trim_end().to_string());
                }
                line = tail;
                line_w = line.width();
                last_break = line.rfind(char::is_whitespace).map(|i| i + 1);
                if skip {
                    continue;
                }
            }
            line.push(ch);
            line_w += cw;
            if ch.is_whitespace() {
                last_break = Some(line.len());
            }
        }
        out.push(line.trim_end().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_respects_width() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello", 5), "hello");
        assert_eq!(truncate("hello", 4), "hel…");
        assert_eq!(truncate("中文测试", 5), "中文…");
    }

    #[test]
    fn wrap_breaks_at_spaces_and_cjk() {
        assert_eq!(wrap_text("hello world foo", 11), vec!["hello world", "foo"]);
        assert_eq!(
            wrap_text("hello world foo", 5),
            vec!["hello", "world", "foo"]
        );
        assert_eq!(wrap_text("a\n\nb", 10), vec!["a", "", "b"]);
        assert_eq!(wrap_text("中文测试文本", 4), vec!["中文", "测试", "文本"]);
        assert_eq!(wrap_text("中文测试文本", 6), vec!["中文测", "试文本"]);
        assert_eq!(wrap_text("   ", 4), vec![""]);
    }

    #[test]
    fn wrap_handles_long_words() {
        assert_eq!(wrap_text("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
    }
}
