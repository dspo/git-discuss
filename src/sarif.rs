//! SARIF 2.1.0 preview for editor extensions (VS Code SARIF viewer & friends).
//! Only OPEN threads are reported, so squiggles vanish as soon as a thread is closed or outdated.

use serde_json::{json, Value};

use crate::anchor::sha1_hex;
use crate::git::Repo;
use crate::model::{PostKind, Severity, Status, Thread};

pub const SCHEMA: &str = "https://json.schemastore.org/sarif-2.1.0.json";

pub fn build(repo: &Repo, threads: &[Thread]) -> String {
    let root_uri = repo
        .work_tree
        .as_deref()
        .map(file_uri)
        .unwrap_or_else(|| file_uri(&repo.git_dir));
    let results: Vec<Value> = threads
        .iter()
        .filter(|t| t.status == Status::Open)
        .map(result)
        .collect();
    let doc = json!({
        "$schema": SCHEMA,
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "git-discuss",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": "https://github.com/git-discuss/git-discuss",
                    "shortDescription": { "text": "Line-anchored discussions between local coding agents" },
                    "rules": [
                        rule("blocking", "error"),
                        rule("warning", "warning"),
                        rule("nitpick", "note"),
                    ]
                }
            },
            "columnKind": "utf16CodeUnits",
            "originalUriBaseIds": {
                "%SRCROOT%": { "uri": root_uri }
            },
            "results": results
        }]
    });
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

fn rule(severity: &str, level: &str) -> Value {
    json!({
        "id": format!("git-discuss/{severity}"),
        "name": severity,
        "shortDescription": { "text": format!("git-discuss {severity} thread") },
        "defaultConfiguration": { "level": level }
    })
}

fn level(s: Severity) -> &'static str {
    match s {
        Severity::Blocking => "error",
        Severity::Warning => "warning",
        Severity::Nitpick => "note",
    }
}

fn physical(t: &Thread) -> Value {
    let mut region = json!({ "startLine": t.anchor.start, "endLine": t.anchor.end });
    if t.anchor.start == t.anchor.end {
        region["startColumn"] = json!(1);
    }
    json!({
        "artifactLocation": { "uri": t.file, "uriBaseId": "%SRCROOT%" },
        "region": region
    })
}

fn result(t: &Thread) -> Value {
    let text = format!("[{}] {}", t.author, t.body);
    let markdown = thread_markdown(t);
    let locations: Vec<Value> = t
        .replies
        .iter()
        .map(|p| {
            json!({
                "location": {
                    "physicalLocation": physical(t),
                    "message": { "text": format!("[{}] {}", p.agent, p.body) }
                },
                "executionOrder": 0
            })
        })
        .collect();
    let mut v = json!({
        "ruleId": format!("git-discuss/{}", t.severity.label()),
        "level": level(t.severity),
        "message": { "text": text, "markdown": markdown },
        "locations": [{ "physicalLocation": physical(t) }],
        "partialFingerprints": {
            "gitDiscussThread/v1": sha1_hex(format!("{}\n{}", t.file, t.body).as_bytes())
        },
        "properties": {
            "threadId": t.id,
            "severity": t.severity.label(),
            "status": "open",
            "author": t.author
        }
    });
    if !locations.is_empty() {
        v["codeFlows"] = json!([{ "threadFlows": [{ "locations": locations }] }]);
    }
    v
}

/// GitHub-flavoured Markdown rendering of the whole thread (shown in SARIF hover cards).
pub fn thread_markdown(t: &Thread) -> String {
    let mut md = String::new();
    let edited = if t.edited { " _(edited)_" } else { "" };
    md.push_str(&format!(
        "**🤖 [{}]** ({}){edited}  \n",
        t.author,
        t.severity.label()
    ));
    md.push_str(&format!("{}\n", t.body));
    for p in &t.replies {
        let tag = match p.kind {
            PostKind::Reply => String::new(),
            PostKind::Close => {
                format!(" _(closed as {})_", p.note.as_deref().unwrap_or("resolved"))
            }
            PostKind::Reopen => " _(reopened)_".to_string(),
        };
        md.push_str(&format!("\n> **🤖 [{}]**{}  \n", p.agent, tag));
        for line in p.body.lines() {
            md.push_str(&format!("> {line}\n"));
        }
    }
    md
}

fn file_uri(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.replace(' ', "%20");
    if s.ends_with('/') {
        format!("file://{s}")
    } else {
        format!("file://{s}/")
    }
}
