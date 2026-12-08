//! Command implementations.

pub mod edit;
pub mod gate;
pub mod hook;
pub mod init;
pub mod list;
pub mod reconcile;
pub mod review;
pub mod sarif;
pub mod show;
pub mod status;
pub mod thread;

use std::fs;
use std::io::Read;

use crate::cli::{Command, HookKind};
use crate::error::{Error, Result};
use crate::git::Repo;
use crate::lang::Lang;
use crate::model::{Event, Review, Severity, Status, Thread, Threads};
use crate::reconcile::{ReconcileSummary, Reconciler};
use crate::render::Renderer;
use crate::store::Store;

pub struct Ctx<'a> {
    pub repo: Repo,
    pub store: Store,
    pub lang: &'a Lang,
    pub json: bool,
    pub markdown: bool,
    pub color: bool,
}

/// Threads plus the next free sequence number, loaded through the reconciler.
pub struct State {
    pub threads: Threads,
    pub next_seq: u64,
    pub summary: ReconcileSummary,
}

pub fn dispatch(cli: &crate::cli::Cli, lang: &Lang, color: bool) -> Result<i32> {
    // Hook path: a tool failure (no repo, locked store, corrupt log) must never break a commit.
    let is_hook = matches!(cli.command, Command::Hook { .. });
    let fail_open = |e: crate::error::Error| -> Result<i32> {
        if cli.json {
            println!(
                "{}",
                serde_json::json!({ "error": e.to_string(), "failed_open": true })
            );
        } else {
            eprintln!("git-discuss: hook failed open: {e}");
        }
        Ok(0)
    };
    let repo = match Repo::discover(cli.git_dir.as_deref()) {
        Ok(r) => r,
        // `init` is the one command that may create a workspace where none exists: without any
        // git repository above, it stands one up in the current directory (like `git init`).
        Err(_) if matches!(cli.command, Command::Init) && cli.git_dir.is_none() => {
            let cwd = std::env::current_dir()?;
            Repo::standalone_at(&cwd)
        }
        Err(e) if is_hook => return fail_open(e),
        Err(e) => return Err(e),
    };
    let creating = matches!(
        cli.command,
        Command::Init
            | Command::Add { .. }
            | Command::Reply { .. }
            | Command::Close { .. }
            | Command::Reopen { .. }
            | Command::Edit { .. }
            | Command::Review { .. }
    );
    let store = match Store::open(&repo, creating) {
        Ok(s) => s,
        Err(e) if is_hook => return fail_open(e),
        Err(e) => return Err(e),
    };
    let ctx = Ctx {
        repo,
        store,
        lang,
        json: cli.json,
        markdown: cli.markdown,
        color,
    };
    match &cli.command {
        Command::Init => init::run(&ctx),
        Command::Uninstall => init::uninstall(&ctx),
        Command::Add {
            target,
            agent,
            severity,
            body,
            body_file,
        } => thread::add(
            &ctx,
            target,
            agent,
            *severity,
            &take_body(body, body_file, true)?,
        ),
        Command::Reply {
            thread,
            agent,
            body,
            body_file,
        } => thread::reply(&ctx, thread, agent, &take_body(body, body_file, true)?),
        Command::Close {
            thread,
            agent,
            resolution,
            body,
            body_file,
        } => thread::close(
            &ctx,
            thread,
            agent,
            *resolution,
            &take_body(body, body_file, false)?,
        ),
        Command::Reopen {
            thread,
            agent,
            body,
            body_file,
        } => thread::reopen(&ctx, thread, agent, &take_body(body, body_file, false)?),
        Command::Edit {
            target,
            agent,
            severity,
            body,
            body_file,
            force,
        } => edit::run(
            &ctx,
            target,
            agent,
            *severity,
            take_body(body, body_file, false)?,
            *force,
        ),
        Command::Review {
            agent,
            verdict,
            summary,
            summary_file,
            threads,
        } => review::run(
            &ctx,
            agent,
            *verdict,
            &take_body(summary, summary_file, true)?,
            threads,
        ),
        Command::List {
            all,
            file,
            awaiting_reply_from,
        } => list::run(&ctx, *all, file.as_deref(), awaiting_reply_from.as_deref()),
        Command::Status => status::run(&ctx),
        Command::Show { thread } => show::run(&ctx, thread),
        Command::Gate {
            mode,
            source,
            strict,
        } => gate::run(&ctx, *mode, source.as_deref(), *strict, false),
        Command::Reconcile => reconcile::run(&ctx),
        Command::Sarif => sarif::run(&ctx),
        Command::Hook { hook } => match hook {
            HookKind::PreCommit => hook::run(&ctx, *hook),
            HookKind::PostCommit => hook::run(&ctx, *hook),
            HookKind::PreMergeCommit => hook::run(&ctx, *hook),
        },
    }
}

/// Read events, replay, reconcile against the working tree, persist reconcile events, refresh SARIF.
pub fn load_state(repo: &Repo, store: &Store) -> Result<State> {
    let events = store.read_events()?;
    let next_seq = events.last().map(|e| e.seq() + 1).unwrap_or(1);
    let mut threads = crate::model::replay(&events);
    let (new, summary) = Reconciler { repo, store }.run(&mut threads, next_seq)?;
    store.append(&new)?;
    let sarif = crate::sarif::build(repo, &threads.list);
    store.write_sarif(&sarif)?;
    let next_seq = next_seq + new.len() as u64;
    Ok(State {
        threads,
        next_seq,
        summary,
    })
}

/// Current text of a thread's file, line by line (None when unreadable).
pub fn read_code(repo: &Repo, t: &Thread) -> Option<Vec<String>> {
    let bytes = fs::read(repo.abs_path(&t.file)).ok()?;
    Some(
        crate::anchor::lines_of(&String::from_utf8_lossy(&bytes))
            .into_iter()
            .map(str::to_string)
            .collect(),
    )
}

/// Short name of the current worktree for headers (directory name of the work tree root).
pub fn worktree_name(repo: &Repo) -> String {
    repo.work_tree
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "bare".to_string())
}

/// Print a card (no code context) for gate output.
pub fn print_card(ctx: &Ctx, t: &Thread) {
    let r = Renderer::new(ctx.color);
    print!("{}", r.card(t, read_code(&ctx.repo, t).as_deref(), 0, true));
}

fn take_body(
    body: &Option<String>,
    file: &Option<std::path::PathBuf>,
    required: bool,
) -> Result<String> {
    if let Some(b) = body {
        return Ok(b.clone());
    }
    if let Some(f) = file {
        if f.as_os_str() == "-" {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            return Ok(s);
        }
        return Ok(fs::read_to_string(f)?);
    }
    if required {
        return Err(Error::new("missing --body (or --body-file)"));
    }
    Ok(String::new())
}

/// Sort helper: by file, then start line.
pub fn sort_threads(v: &mut Vec<&Thread>) {
    v.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then(a.anchor.start.cmp(&b.anchor.start))
            .then(a.created_at.cmp(&b.created_at))
    });
}

/// Standing `request-changes` verdicts — the second half of the gate.
pub fn gating_reviews(threads: &Threads) -> Vec<&Review> {
    threads.blocking_reviews()
}

/// Build the list of threads that gate a commit/merge.
pub fn gating_threads<'a>(
    threads: &'a Threads,
    files: Option<&[String]>,
    strict: bool,
) -> Vec<&'a Thread> {
    let mut v: Vec<&Thread> = threads
        .list
        .iter()
        .filter(|t| t.status == Status::Open)
        .filter(|t| strict || t.severity == Severity::Blocking)
        .filter(|t| match files {
            None => true,
            Some(fs) => fs.iter().any(|f| f == &t.file),
        })
        .collect();
    sort_threads(&mut v);
    v
}

/// Append a single event produced by a mutating command.
pub fn commit_event(ctx: &Ctx, ev: Event) -> Result<()> {
    ctx.store.append(&[ev])
}
