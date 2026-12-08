//! git-discuss — line-anchored code discussions for local multi-agent collaboration.
//!
//! Layout:
//! - `git`      : repository discovery and the few `git` invocations we need
//! - `model`    : event log + derived thread state
//! - `store`    : `<git-dir>/discuss/` (events.jsonl, snapshots/, preview.sarif)
//! - `anchor`   : blob hashing and Myers-diff line remapping
//! - `reconcile`: lazy anchor reconciliation
//! - `render`   : terminal cards · `sarif`: SARIF 2.1.0 preview · `hooks`: hook lifecycle
//! - `commands` : one module per subcommand

mod anchor;
mod cli;
mod commands;
mod error;
mod git;
mod hooks;
mod id;
mod lang;
mod markdown;
mod model;
mod reconcile;
mod render;
mod sarif;
mod store;
mod time;

use std::io::IsTerminal;

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();
    // `-C <dir>` / `git -C <dir> discuss …`: behave exactly as if started inside that worktree,
    // so relative paths and git-dir discovery resolve against it.
    if let Some(dir) = &cli.worktree {
        if let Err(e) = std::env::set_current_dir(dir) {
            eprintln!("git-discuss: -C {}: {e}", dir.display());
            std::process::exit(2);
        }
    }
    let lang = lang::Lang::detect();
    let color = !cli.no_color
        && !cli.json
        && !cli.markdown
        && std::env::var_os("NO_COLOR").is_none()
        && std::io::stdout().is_terminal();
    let code = match commands::dispatch(&cli, &lang, color) {
        Ok(code) => code,
        Err(e) => {
            if cli.json {
                println!("{}", serde_json::json!({ "error": e.to_string() }));
            } else {
                eprintln!("git-discuss: {e}");
            }
            2
        }
    };
    std::process::exit(code);
}
