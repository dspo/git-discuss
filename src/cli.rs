//! Command-line surface (clap derive).

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

use crate::model::{Resolution, Severity};

#[derive(Parser, Debug)]
#[command(
    name = "git-discuss",
    bin_name = "git-discuss",
    version,
    about = "Line-anchored code discussions for local multi-agent collaboration",
    long_about = "Line-anchored code discussions for local multi-agent collaboration.\n\
                  Runs as `git discuss` when the binary is on PATH. State lives in\n\
                  <git-dir>/discuss/ and never touches the working tree."
)]
pub struct Cli {
    /// Machine-readable JSON output
    #[arg(long, global = true)]
    pub json: bool,

    /// Disable ANSI colors
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Override git-dir discovery (for tools and tests)
    #[arg(long, global = true, value_name = "PATH", hide = true)]
    pub git_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Install the pre-commit / post-commit / pre-merge-commit hooks for this repository
    Init,
    /// Remove git-discuss hook blocks (keeps the rest of your hooks)
    Uninstall,
    /// Start a thread anchored to FILE:LINE[-END]
    Add {
        /// Path plus 1-based line, e.g. src/pay.rs:18 or src/pay.rs:18-24
        #[arg(value_name = "FILE:LINE[-END]")]
        target: String,
        /// Name of the agent (or human) speaking
        #[arg(long, value_name = "NAME")]
        agent: String,
        /// blocking threads gate commits and merges; warning/nitpick are advisory
        #[arg(long, value_enum, default_value_t = Severity::Warning)]
        severity: Severity,
        /// Comment text
        #[arg(long, value_name = "TEXT", conflicts_with = "body_file")]
        body: Option<String>,
        /// Read the comment from a file (`-` for stdin)
        #[arg(long, value_name = "PATH")]
        body_file: Option<PathBuf>,
    },
    /// Reply inside a thread
    Reply {
        #[arg(value_name = "THREAD")]
        thread: String,
        #[arg(long, value_name = "NAME")]
        agent: String,
        #[arg(long, value_name = "TEXT", conflicts_with = "body_file")]
        body: Option<String>,
        #[arg(long, value_name = "PATH")]
        body_file: Option<PathBuf>,
    },
    /// Close a thread with a resolution (resolved | wontfix)
    Close {
        #[arg(value_name = "THREAD")]
        thread: String,
        #[arg(long, value_name = "NAME")]
        agent: String,
        #[arg(long, value_enum, default_value_t = Resolution::Resolved)]
        resolution: Resolution,
        #[arg(long, value_name = "TEXT", conflicts_with = "body_file")]
        body: Option<String>,
        #[arg(long, value_name = "PATH")]
        body_file: Option<PathBuf>,
    },
    /// Reopen a closed or outdated thread
    Reopen {
        #[arg(value_name = "THREAD")]
        thread: String,
        #[arg(long, value_name = "NAME")]
        agent: String,
        #[arg(long, value_name = "TEXT", conflicts_with = "body_file")]
        body: Option<String>,
        #[arg(long, value_name = "PATH")]
        body_file: Option<PathBuf>,
    },
    /// List discussions (OPEN by default)
    List {
        /// Include CLOSED and OUTDATED threads
        #[arg(long)]
        all: bool,
        /// Only threads in this file
        #[arg(long, value_name = "PATH")]
        file: Option<String>,
    },
    /// Render one thread with code context and history
    Show {
        /// Thread id (or unique prefix)
        #[arg(value_name = "THREAD")]
        thread: String,
    },
    /// Gate check (invoked by hooks; also runnable by hand)
    Gate {
        /// commit: blocking threads on staged files · merge: blocking threads in the source worktree
        #[arg(long, value_enum)]
        mode: Mode,
        /// merge mode: worktree path or branch to check (default: auto from MERGE_HEAD)
        #[arg(long, value_name = "WORKTREE|BRANCH")]
        source: Option<String>,
        /// Also block on warning / nitpick threads
        #[arg(long)]
        strict: bool,
    },
    /// Re-run the anchor reconcile now and print a summary
    Reconcile,
    /// Print the SARIF preview location (--json prints the document)
    Sarif,
    /// Internal: entry point used by the installed hooks
    Hook {
        #[arg(value_enum)]
        hook: HookKind,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Commit,
    Merge,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
#[value(rename_all = "kebab-case")]
#[allow(clippy::enum_variant_names)]
pub enum HookKind {
    PreCommit,
    PostCommit,
    PreMergeCommit,
}

impl HookKind {
    pub fn name(self) -> &'static str {
        match self {
            HookKind::PreCommit => "pre-commit",
            HookKind::PostCommit => "post-commit",
            HookKind::PreMergeCommit => "pre-merge-commit",
        }
    }
}
