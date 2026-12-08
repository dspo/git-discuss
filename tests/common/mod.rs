//! Integration-test harness: real git repositories in a temp dir, the real binary, isolated git config.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

pub const BIN: &str = env!("CARGO_BIN_EXE_git-discuss");

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// PATH with the directory of the binary under test in front, so `git discuss` resolves to it
/// (on developer machines a globally installed git-discuss would otherwise be used instead).
pub fn path_with_bin() -> std::ffi::OsString {
    let bin_dir = Path::new(BIN).parent().unwrap().to_path_buf();
    std::env::join_paths(std::iter::once(bin_dir).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap()
}

pub struct TestRepo {
    /// Working tree of the main checkout.
    pub dir: PathBuf,
}

impl TestRepo {
    /// Fresh repository with one commit on `main`.
    pub fn new(name: &str) -> TestRepo {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let base =
            std::env::temp_dir().join(format!("git-discuss-it-{name}-{}-{n}", std::process::id()));
        let dir = base.join("main");
        std::fs::create_dir_all(&dir).expect("create temp repo dir");
        let r = TestRepo { dir };
        r.git_ok(&["init", "-q"]);
        r.git_ok(&["checkout", "-q", "-b", "main"]);
        r.git_ok(&["config", "user.email", "dev@example.com"]);
        r.git_ok(&["config", "user.name", "Dev"]);
        r.git_ok(&["config", "commit.gpgsign", "false"]);
        r.write("README.md", "# test\n");
        r.git_ok(&["add", "."]);
        r.git_ok(&["commit", "-q", "-m", "init"]);
        r
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.dir.join(rel)).unwrap()
    }

    pub fn git_dir(&self) -> PathBuf {
        self.dir.join(".git")
    }

    pub fn discuss_dir(&self) -> PathBuf {
        self.git_dir().join("discuss")
    }

    pub fn events(&self) -> Vec<serde_json::Value> {
        let text =
            std::fs::read_to_string(self.discuss_dir().join("events.jsonl")).unwrap_or_default();
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("valid event json"))
            .collect()
    }

    fn env(&self) -> Vec<(String, String)> {
        vec![
            // isolate from the developer's global/system git config (signing, hooksPath, ...)
            (
                "GIT_CONFIG_GLOBAL".into(),
                self.dir
                    .parent()
                    .unwrap()
                    .join("gitconfig-empty")
                    .display()
                    .to_string(),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_EDITOR".into(), "true".into()),
            ("GIT_MERGE_AUTOEDIT".into(), "no".into()),
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
            ("GIT_DISCUSS_LANG".into(), "en".into()),
            ("NO_COLOR".into(), "1".into()),
        ]
    }

    fn run(&self, program: &Path, args: &[&str], cwd: &Path) -> Output {
        let mut c = Command::new(program);
        c.args(args).current_dir(cwd);
        for (k, v) in self.env() {
            c.env(k, v);
        }
        c.env_remove("GIT_DIR");
        c.env_remove("GIT_WORK_TREE");
        c.output().expect("spawn")
    }

    /// Run `git` inside the main worktree.
    pub fn git(&self, args: &[&str]) -> Output {
        self.run(Path::new("git"), args, &self.dir)
    }

    /// Run `git` with extra environment variables (e.g. a short lock timeout for hook tests).
    pub fn git_with_env(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        let mut c = Command::new("git");
        c.args(args).current_dir(&self.dir);
        for (k, v) in self.env() {
            c.env(k, v);
        }
        for (k, v) in extra {
            c.env(k, v);
        }
        c.env_remove("GIT_DIR");
        c.env_remove("GIT_WORK_TREE");
        c.output().expect("spawn")
    }

    pub fn git_ok(&self, args: &[&str]) -> String {
        let o = self.git(args);
        assert!(
            o.status.success(),
            "git {} failed: {}",
            args.join(" "),
            stderr(&o)
        );
        stdout(&o)
    }

    /// Run `git` in another directory (e.g. a linked worktree).
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> Output {
        self.run(Path::new("git"), args, dir)
    }

    pub fn git_in_ok(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.git_in(dir, args);
        assert!(
            o.status.success(),
            "git {} failed: {}",
            args.join(" "),
            stderr(&o)
        );
        stdout(&o)
    }

    /// Run git-discuss inside the main worktree.
    pub fn gd(&self, args: &[&str]) -> Output {
        self.run(Path::new(BIN), args, &self.dir)
    }

    pub fn gd_ok(&self, args: &[&str]) -> String {
        let o = self.gd(args);
        assert!(
            o.status.success(),
            "git-discuss {} failed: {}",
            args.join(" "),
            stderr(&o)
        );
        stdout(&o)
    }

    /// Run git-discuss inside another worktree directory.
    pub fn gd_in(&self, dir: &Path, args: &[&str]) -> Output {
        self.run(Path::new(BIN), args, dir)
    }

    pub fn gd_in_ok(&self, dir: &Path, args: &[&str]) -> String {
        let o = self.gd_in(dir, args);
        assert!(
            o.status.success(),
            "git-discuss {} failed: {}",
            args.join(" "),
            stderr(&o)
        );
        stdout(&o)
    }

    /// `git discuss ...` through git itself (binary dir on PATH).
    pub fn git_discuss(&self, args: &[&str]) -> Output {
        let mut c = Command::new("git");
        c.arg("discuss").args(args).current_dir(&self.dir);
        for (k, v) in self.env() {
            c.env(k, v);
        }
        c.env("PATH", path_with_bin());
        c.output().expect("spawn git discuss")
    }

    /// Parse `--json` output of a command.
    pub fn json(&self, args: &[&str]) -> serde_json::Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let o = self.gd(&full);
        assert!(
            o.status.success(),
            "git-discuss {} failed: {}",
            full.join(" "),
            stderr(&o)
        );
        parse_json(&o)
    }

    /// `--json` output of a command whose exit code may be 1 (gate blocked).
    pub fn json_any(&self, args: &[&str]) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        parse_json(&self.gd(&full))
    }

    /// Id of the single thread matching `pred`.
    pub fn only_thread(&self, pred: impl Fn(&serde_json::Value) -> bool) -> String {
        let v = self.json(&["list", "--all"]);
        let threads = v["threads"].as_array().unwrap();
        let matches: Vec<&serde_json::Value> = threads.iter().filter(|t| pred(t)).collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one matching thread in {v}"
        );
        matches[0]["id"].as_str().unwrap().to_string()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        if std::env::var_os("GIT_DISCUSS_TEST_KEEP").is_none() {
            // worktrees may live next to `main`; the base dir holds them all
            if let Some(base) = self.dir.parent() {
                let _ = std::fs::remove_dir_all(base);
            }
        }
    }
}

pub fn parse_json(o: &Output) -> Value {
    serde_json::from_str(&stdout(o)).unwrap_or_else(|e| panic!("valid json ({e}): {}", stdout(o)))
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

pub fn both(o: &Output) -> String {
    format!("{}{}", stdout(o), stderr(o))
}
