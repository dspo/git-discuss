//! Terminal rendering: GitHub-PR-style cards with box drawing, width-aware padding and wrapping.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::lang::Lang;
use crate::model::{Post, PostKind, Review, Status, Thread, Verdict};

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";
const RED: &str = "\x1b[31m";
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
        // Measure first, paint last: widths are computed on the plain segments, ANSI is added only
        // when emitting, so a coloured card is exactly as wide as a plain one.
        let mut title: Vec<(String, Option<&str>)> = vec![
            (format!(" {loc} "), Some(BOLD)),
            (
                format!("[{}]", t.status.label()),
                Some(Self::status_color(t.status)),
            ),
            (format!(" [{}]", t.severity.label()), Some(BOLD)),
        ];
        if show_id {
            title.push((format!(" {} ", t.id), Some(BOLD)));
        }
        if segments_width(&title) > self.inner() {
            title = vec![(
                format!(" {} ", truncate(&loc, self.inner().saturating_sub(2))),
                Some(BOLD),
            )];
        }
        let title_width = segments_width(&title);
        out.push_str(&format!(
            "╭─{}{}─╮\n",
            self.paint_segments(&title),
            "─".repeat(self.inner().saturating_sub(title_width))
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
                id: Some(t.id.clone()),
                agent: t.author.clone(),
                body: t.body.clone(),
                ts: t.created_at.clone(),
                kind: PostKind::Reply,
                note: None,
                edited: t.edited,
                edits: Vec::new(),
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
        let visible = segments_width(segments);
        let pad = self.inner().saturating_sub(visible);
        let mut line = String::from("│ ");
        line.push_str(&self.paint_segments(segments));
        line.push_str(&" ".repeat(pad));
        line.push_str(" │\n");
        line
    }

    /// Boxed content line for callers outside the card layout (review cards).
    pub fn content_line_public(&self, segments: &[(String, Option<&str>)]) -> String {
        self.content_line(segments)
    }

    pub fn status_color(status: Status) -> &'static str {
        match status {
            Status::Open => GREEN,
            Status::Closed => CYAN,
            Status::Outdated => DIM,
        }
    }

    fn paint_segments(&self, segments: &[(String, Option<&str>)]) -> String {
        let mut out = String::new();
        for (text, color) in segments {
            out.push_str(&self.paint(text, *color));
        }
        out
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
        let note = if p.edited {
            format!("{note} (edited)")
        } else {
            note
        };
        let head = format!("{bar}🤖 [{}]{note} ", p.agent);
        let head_width = head.width();
        let wrap_width = self.inner().saturating_sub(head_width).max(8);
        let mut out = String::new();
        if p.body.trim().is_empty() {
            out.push_str(&self.content_line(&[(head, Some(BOLD))]));
            return out;
        }
        for (i, para) in wrap_text(&p.body, wrap_width).into_iter().enumerate() {
            if i == 0 {
                let segs = vec![(head.clone(), Some(BOLD)), (para, kind_color)];
                out.push_str(&self.content_line(&segs));
            } else {
                let indent = " ".repeat(head_width);
                out.push_str(&self.content_line(&[(indent, None), (para, kind_color)]));
            }
        }
        out
    }
}

/// Visible width of styled segments (ANSI codes never count: segments are unpainted here).
fn segments_width(segments: &[(String, Option<&str>)]) -> usize {
    segments.iter().map(|(s, _)| s.width()).sum()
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

/// A review session: metadata, the full summary, and the threads it was published with.
pub fn review_card(
    r: &Review,
    superseded_by: Option<&Review>,
    threads: &[&Thread],
    color: bool,
    lang: &Lang,
) -> String {
    let rd = Renderer { width: 80, color };
    let title = format!(
        " {} ",
        lang.t(&format!("Review {}", r.id), &format!("评审 {}", r.id))
    );
    let mut out = format!(
        "╭─{}{}─╮\n",
        paint(&title, Some(BOLD), color),
        "─".repeat(76usize.saturating_sub(title.width()))
    );
    let verdict_color = match r.verdict {
        Verdict::Approve => GREEN,
        Verdict::ApproveWithComments => CYAN,
        Verdict::RequestChanges => RED,
        Verdict::Comment => DIM,
    };
    let mut meta: Vec<(String, Option<&str>)> = vec![
        (format!("{} ", lang.t("agent", "评审者")), Some(DIM)),
        (r.agent.clone(), None),
        (format!("   {} ", lang.t("verdict", "结论")), Some(DIM)),
        (r.verdict.label().to_string(), Some(verdict_color)),
    ];
    if let Some(s) = superseded_by {
        meta.push((
            format!("   {} ", lang.t("superseded by", "已被取代")),
            Some(DIM),
        ));
        meta.push((format!("{} → {}", s.id, s.verdict.label()), None));
    }
    out.push_str(&rd.content_line_public(&meta));
    out.push_str(&rd.content_line_public(&[
        (format!("{} ", lang.t("time", "时间")), Some(DIM)),
        (r.ts.clone(), None),
        (format!("   {} ", lang.t("threads", "关联线程")), Some(DIM)),
        (threads.len().to_string(), None),
    ]));
    out.push_str(&format!("├{}┤\n", "─".repeat(78)));
    for para in wrap_text(&r.summary, 76) {
        out.push_str(&rd.content_line_public(&[(para, None)]));
    }
    if !threads.is_empty() {
        out.push_str(&format!("├{}┤\n", "─".repeat(78)));
        for t in threads {
            let sc = Renderer::status_color(t.status);
            out.push_str(&rd.content_line_public(&[
                (format!("{}  {:<28} ", t.id, t.location()), None),
                (format!("[{}]", t.severity.label()), Some(DIM)),
                (format!(" [{}]", t.status.label()), Some(sc)),
            ]));
        }
    }
    out.push_str(&format!("╰{}╯\n", "─".repeat(78)));
    out
}

/// Sign-off matrix: each agent's standing verdict with its summary.
pub fn review_matrix(worktree: &str, reviews: &[&Review], color: bool, lang: &Lang) -> String {
    let mut out = format!(
        "=== {} ===\n",
        lang.t(
            &format!("Review Summary (Worktree: {worktree})"),
            &format!("评审总评（Worktree: {worktree}）"),
        )
    );
    if reviews.is_empty() {
        out.push_str(&format!(
            "  {}\n",
            lang.t("(no reviews yet)", "（尚无评审结论）")
        ));
        return out;
    }
    let aw = reviews.iter().map(|r| r.agent.width()).max().unwrap_or(0);
    for r in reviews {
        let (icon, c) = match r.verdict {
            Verdict::Approve => ("✅", GREEN),
            Verdict::ApproveWithComments => ("💬", CYAN),
            Verdict::RequestChanges => ("❌", RED),
            Verdict::Comment => ("💬", DIM),
        };
        // `[name]` followed by padding so the verdict column lines up
        let pad = (aw - r.agent.width()) + 2;
        let head = format!("{icon} [{}]{:pad$}", r.agent, "");
        let verdict = format!("{:<22}", r.verdict.label());
        let budget = 80usize.saturating_sub(head.width() + 22);
        let summary = truncate(&format!("\"{}\"", r.summary.replace('\n', " ")), budget);
        out.push_str(&format!(
            "{head}{}{summary}\n",
            paint(&verdict, Some(c), color)
        ));
    }
    out
}

pub fn inline_header(open: usize, lang: &Lang) -> String {
    format!(
        "=== {} ===",
        lang.t(
            &format!("Inline Threads ({open} Open)"),
            &format!("行内讨论（{open} 条进行中）"),
        )
    )
}

/// One-line gate verdict for dashboards.
pub fn gate_line(threads: usize, reviews: usize, color: bool, lang: &Lang) -> String {
    let ok = threads == 0 && reviews == 0;
    let (icon, c, label) = if ok {
        ("✅", GREEN, lang.t("Gate: PASS", "门禁：放行"))
    } else {
        ("⛔", RED, lang.t("Gate: BLOCKED", "门禁：拦截"))
    };
    let mut parts = Vec::new();
    if threads > 0 {
        parts.push(
            lang.t(
                &format!("{threads} blocking thread(s)"),
                &format!("{threads} 条 blocking 批注"),
            )
            .to_string(),
        );
    }
    if reviews > 0 {
        parts.push(
            lang.t(
                &format!("{reviews} agent(s) requesting changes"),
                &format!("{reviews} 位 Agent 仍为 request-changes"),
            )
            .to_string(),
        );
    }
    if parts.is_empty() {
        parts.push(lang.t("nothing blocking", "没有阻塞项").to_string());
    }
    format!(
        "{} {label} — {}",
        paint(icon, Some(c), color),
        parts.join(", ")
    )
}

fn paint(text: &str, color: Option<&str>, on: bool) -> String {
    match (on, color) {
        (true, Some(c)) => format!("{c}{text}{RESET}"),
        _ => text.to_string(),
    }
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

#[cfg(test)]
mod colour_tests {
    use super::*;
    use crate::model::{Anchor, PostKind, Resolution, Severity, Status, Thread};

    fn strip_ansi(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                if chars.peek() == Some(&'[') {
                    for c in chars.by_ref() {
                        if c.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
                continue;
            }
            out.push(c);
        }
        out
    }

    fn thread() -> Thread {
        Thread {
            id: "th_01J9X8".into(),
            file: "src/pay.rs".into(),
            anchor: Anchor::new(18, 18, "b".repeat(40)),
            severity: Severity::Blocking,
            status: Status::Closed,
            author: "security".into(),
            body: "禁止硬编码 Stripe 密钥，请改用环境变量读取。这一段足够长，用来验证换行之后续行的宽度也不会因为颜色码而错位。".into(),
            head: None,
            resolution: Some(Resolution::Wontfix),
            created_at: "t".into(),
            updated_at: "t".into(),
            edited: true,
            edits: Vec::new(),
            history: Vec::new(),
            replies: vec![
                Post {
                    id: Some("cm_01J9XB".into()),
                    agent: "coder".into(),
                    body: "这是单元测试专用 mock key，生产环境走 config 注入。".into(),
                    ts: "t".into(),
                    kind: PostKind::Reply,
                    note: None,
                    edited: true,
                    edits: Vec::new(),
                },
                Post {
                    id: Some("cm_01J9XC".into()),
                    agent: "security".into(),
                    body: "确认仅限测试环境，放行。".into(),
                    ts: "t".into(),
                    kind: PostKind::Close,
                    note: Some("wontfix".into()),
                    edited: false,
                    edits: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn coloured_card_is_exactly_as_wide_as_the_plain_one() {
        let t = thread();
        let code: Vec<String> = (1..=40).map(|i| format!("line {i}")).collect();
        let plain = Renderer {
            width: 80,
            color: false,
        }
        .card(&t, Some(&code), 3, true);
        let colored = Renderer {
            width: 80,
            color: true,
        }
        .card(&t, Some(&code), 3, true);
        assert!(
            colored.contains("\x1b[1m"),
            "colour mode must actually paint"
        );
        // same text once the escape sequences are removed …
        assert_eq!(strip_ansi(&colored), plain);
        // … and every card line is exactly 80 columns in both modes
        for line in plain.lines().chain(strip_ansi(&colored).lines()) {
            assert_eq!(line.width(), 80, "{line:?}");
        }
        assert!(colored.lines().all(|l| strip_ansi(l).width() == 80));
    }
}
