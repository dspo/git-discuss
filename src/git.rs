//! Git plumbing helpers. Discovery of `<git-dir>` is done in-process (walk up
//! looking for `.git`) so that read-only commands never spawn `git` and stay in
//! the low-millisecond range; `git` is only spawned for operations that need the
//! index / config / worktree list.
//!
//! git-discuss is a git extension first, but it also works where git is absent:
//! without any `.git` above the current directory it looks for a **standalone
//! workspace** — a `.git-discuss/` directory created by `git discuss init` — and
//! uses it as a virtual git dir. Everything (events, snapshots, SARIF) lives
//! inside that one directory, so deleting it disposes of the discussions, exactly
//! like `git worktree remove` does for a linked worktree.

use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};

/// Name of the standalone workspace directory used when git is absent.
pub const STANDALONE_DIR: &str = ".git-discuss";

#[derive(Debug, Clone)]
pub struct Repo {
    /// `git rev-parse --git-dir` — `.git` for the main worktree, `.git/worktrees/<name>` for linked ones,
    /// or `<root>/.git-discuss` for a standalone workspace.
    pub git_dir: PathBuf,
    /// `git rev-parse --git-common-dir` — the directory holding objects, refs and hooks
    /// (same as `git_dir` when standalone).
    pub common_dir: PathBuf,
    /// Top of the working tree, if any (None for bare repositories).
    pub work_tree: Option<PathBuf>,
    /// True when no git repository is involved (`.git-discuss` workspace only).
    pub standalone: bool,
}

impl Repo {
    /// A standalone workspace rooted at `dir` (created on demand by `git discuss init` when no
    /// git repository is found).
    pub fn standalone_at(dir: &Path) -> Repo {
        let git_dir = dir.join(STANDALONE_DIR);
        Repo {
            git_dir: git_dir.clone(),
            common_dir: git_dir,
            work_tree: Some(dir.to_path_buf()),
            standalone: true,
        }
    }

    /// Where discussions live: `<git-dir>/discuss/` inside git, the workspace dir itself when standalone.
    pub fn discuss_dir(&self) -> PathBuf {
        if self.standalone {
            self.git_dir.clone()
        } else {
            self.git_dir.join(crate::store::DIR_NAME)
        }
    }
}

impl Repo {
    /// Discover the repository containing the current directory.
    pub fn discover(override_git_dir: Option<&Path>) -> Result<Repo> {
        let cwd = env::current_dir()?;
        Self::discover_from(&cwd, override_git_dir)
    }

    /// Discover the repository containing `start` (a directory inside a worktree).
    pub fn discover_from(start: &Path, override_git_dir: Option<&Path>) -> Result<Repo> {
        let env_git_dir = env::var_os("GIT_DIR").map(PathBuf::from);
        let (git_dir, walked_root, standalone) = match override_git_dir.or(env_git_dir.as_deref()) {
            Some(g) => (normalize_abs(start, g), None, false),
            None => walk(start)?,
        };
        if standalone {
            return Ok(Repo {
                git_dir: git_dir.clone(),
                common_dir: git_dir,
                work_tree: walked_root,
                standalone: true,
            });
        }
        if !git_dir.join("HEAD").exists() {
            return Err(Error::new(format!(
                "not a git repository: {} is not a git directory",
                git_dir.display()
            )));
        }
        let common_dir = match fs::read_to_string(git_dir.join("commondir")) {
            Ok(s) => normalize_abs(&git_dir, Path::new(s.trim())),
            Err(_) => git_dir.clone(),
        };
        let work_tree = if let Some(w) = env::var_os("GIT_WORK_TREE") {
            Some(normalize_abs(start, Path::new(&w)))
        } else {
            walked_root.or_else(|| {
                // Linked worktrees carry a `gitdir` file pointing at `<worktree>/.git`.
                fs::read_to_string(git_dir.join("gitdir"))
                    .ok()
                    .and_then(|s| Path::new(s.trim()).parent().map(Path::to_path_buf))
            })
        };
        Ok(Repo {
            git_dir,
            common_dir,
            work_tree,
            standalone: false,
        })
    }

    pub fn work_tree(&self) -> Result<&Path> {
        self.work_tree.as_deref().ok_or_else(|| {
            Error::new("bare repository: git-discuss needs a working tree to anchor discussions")
        })
    }

    /// Convert a user-supplied path into a root-relative POSIX path (the form stored in events).
    /// Files outside the work tree are allowed too (anchoring is content-based); they are stored
    /// as `../…` so they stay addressable from the root.
    pub fn rel_path(&self, path: &Path) -> Result<String> {
        let abs = if path.is_absolute() {
            normalize(path)
        } else {
            normalize(&env::current_dir()?.join(path))
        };
        let root = normalize(self.work_tree()?);
        let stripped = match abs.strip_prefix(&root) {
            Ok(r) => r.to_path_buf(),
            Err(_) => {
                // Symlinked roots (e.g. /var -> /private/var on macOS): retry with canonical forms,
                // otherwise keep the file addressable as `../…` (it lies outside the work tree).
                match (fs::canonicalize(&abs), fs::canonicalize(&root)) {
                    (Ok(a), Ok(r)) => match a.strip_prefix(&r) {
                        Ok(rel) => rel.to_path_buf(),
                        Err(_) => relative_to(&r, &a),
                    },
                    _ => relative_to(&root, &abs),
                }
            }
        };
        if stripped.as_os_str().is_empty() {
            return Err(Error::new("path resolves to the work tree root"));
        }
        Ok(stripped.to_string_lossy().replace('\\', "/"))
    }

    /// Absolute path of a repo-relative file.
    pub fn abs_path(&self, rel: &str) -> PathBuf {
        self.work_tree.as_deref().unwrap_or(&self.git_dir).join(rel)
    }

    /// Short branch name of HEAD (`main`), when on a branch.
    pub fn branch_name(&self) -> Option<String> {
        let head = fs::read_to_string(self.git_dir.join("HEAD")).ok()?;
        head.trim()
            .strip_prefix("ref: refs/heads/")
            .map(str::to_string)
    }
}

fn walk(start: &Path) -> Result<(PathBuf, Option<PathBuf>, bool)> {
    for dir in start.ancestors() {
        let dot = dir.join(".git");
        if dot.is_dir() {
            return Ok((dot, Some(dir.to_path_buf()), false));
        }
        if dot.is_file() {
            if let Ok(s) = fs::read_to_string(&dot) {
                if let Some(rest) = s.trim().strip_prefix("gitdir:") {
                    return Ok((
                        normalize_abs(dir, Path::new(rest.trim())),
                        Some(dir.to_path_buf()),
                        false,
                    ));
                }
            }
        }
    }
    // No git anywhere above: a standalone workspace created by `git discuss init`.
    for dir in start.ancestors() {
        let ws = dir.join(STANDALONE_DIR);
        if ws.is_dir() {
            return Ok((ws, Some(dir.to_path_buf()), true));
        }
    }
    Err(Error::new(
        "not a git repository (or any parent directory): .git — and no .git-discuss workspace found; run `git discuss init` here to create one without git",
    ))
}

/// Lexical `abs` relative to `root` even when it lies outside (`../../x`).
fn relative_to(root: &Path, abs: &Path) -> PathBuf {
    let r: Vec<_> = root.components().collect();
    let a: Vec<_> = abs.components().collect();
    let mut i = 0;
    while i < r.len() && i < a.len() && r[i] == a[i] {
        i += 1;
    }
    let mut out = PathBuf::new();
    for _ in i..r.len() {
        out.push("..");
    }
    for c in &a[i..] {
        out.push(c.as_os_str());
    }
    out
}

/// Lexically normalize a path (resolve `.` and `..` without touching the filesystem).
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                // `a/..` collapses; a leading or already-parent `..` is kept (unless rooted).
                if matches!(out.file_name(), Some(n) if n != "..") {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Resolve `p` against `base` if relative, then normalize.
pub fn normalize_abs(base: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        normalize(p)
    } else {
        normalize(&base.join(p))
    }
}

/// Run `git <args>` in `dir`, returning trimmed stdout or an error carrying stderr.
pub fn git_in(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").current_dir(dir).args(args).output()?;
    if !out.status.success() {
        return Err(Error::new(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Like [`git_in`] but returns None on any failure (for optional lookups).
pub fn git_opt(dir: &Path, args: &[&str]) -> Option<String> {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Like [`git_in`] but returns stdout even when the command exits non-zero (e.g. merge-tree on conflicts).
pub fn git_out_any(dir: &Path, args: &[&str]) -> Option<String> {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Raw bytes of a blob from the object database, if present.
pub fn cat_file_blob(dir: &Path, sha: &str) -> Option<Vec<u8>> {
    Command::new("git")
        .current_dir(dir)
        .args(["cat-file", "blob", sha])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}

/// Paths (repo-root-relative, POSIX) of files staged in the index.
pub fn staged_files(root: &Path) -> Result<Vec<String>> {
    let out = git_in(root, &["diff", "--cached", "--name-only", "-z"])?;
    Ok(out
        .split('\0')
        .map(|s| s.trim_start_matches('"'))
        .filter(|s| !s.is_empty())
        .map(|s| s.replace('\\', "/"))
        .collect())
}

#[derive(Debug, Clone)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
}

/// `git worktree list --porcelain` parsed into structs.
pub fn worktrees(root: &Path) -> Result<Vec<Worktree>> {
    let out = git_in(root, &["worktree", "list", "--porcelain"])?;
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in out.lines() {
        match line.split_once(' ') {
            Some(("worktree", path)) => {
                if let Some(w) = cur.take() {
                    list.push(w);
                }
                cur = Some(Worktree {
                    path: PathBuf::from(path),
                    head: None,
                    branch: None,
                });
            }
            Some(("HEAD", sha)) => {
                if let Some(w) = cur.as_mut() {
                    w.head = Some(sha.to_string());
                }
            }
            Some(("branch", b)) => {
                if let Some(w) = cur.as_mut() {
                    w.branch = Some(b.to_string());
                }
            }
            _ => {}
        }
    }
    if let Some(w) = cur.take() {
        list.push(w);
    }
    Ok(list)
}

/// Resolve HEAD of `repo` to a commit sha by reading loose/packed refs directly (no spawn).
pub fn head_sha(repo: &Repo) -> Option<String> {
    let head = fs::read_to_string(repo.git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref: ") {
        resolve_ref(repo, r.trim())
    } else if head.len() >= 40 && head.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(head[..40].to_string())
    } else {
        None
    }
}

fn resolve_ref(repo: &Repo, r: &str) -> Option<String> {
    if let Ok(s) = fs::read_to_string(repo.common_dir.join(r)) {
        return Some(s.trim().to_string());
    }
    let packed = fs::read_to_string(repo.common_dir.join("packed-refs")).ok()?;
    packed
        .lines()
        .find(|l| l.ends_with(r))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string)
}

/// Coarse status of a file for the `add` output: `untracked` / `staged` / `modified` / `clean` / `ignored`,
/// or `unmanaged` when git cannot tell (no repository, or the file lies outside of it).
pub fn file_status(root: &Path, rel: &str) -> &'static str {
    // `--ignored` is what makes git report `!!` entries for ignored files at all.
    let Some(out) = git_opt(root, &["status", "--porcelain", "--ignored", "--", rel]) else {
        return "unmanaged";
    };
    let line = out.lines().next().unwrap_or("");
    let b = line.as_bytes();
    if b.is_empty() {
        "clean"
    } else if line.starts_with("!!") {
        "ignored"
    } else if line.starts_with("??") {
        "untracked"
    } else if b.len() > 1 && b[1] != b' ' {
        "modified"
    } else {
        "staged"
    }
}

/// Directory git runs hooks from: `core.hooksPath` if configured, else `<common-dir>/hooks`.
pub fn hooks_dir(repo: &Repo) -> Result<PathBuf> {
    let root = repo.work_tree.as_deref().unwrap_or(&repo.git_dir);
    if let Some(p) = git_opt(root, &["config", "--get", "core.hooksPath"]) {
        let p = p.trim();
        if !p.is_empty() {
            let path = Path::new(p);
            return Ok(normalize_abs(root, path));
        }
    }
    Ok(repo.common_dir.join("hooks"))
}

/// First line of `<git-dir>/<name>` (e.g. MERGE_HEAD), if the file exists.
pub fn git_dir_file(repo: &Repo, name: &str) -> Option<String> {
    fs::read_to_string(repo.git_dir.join(name))
        .ok()
        .and_then(|s| {
            s.lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_escape_the_root() {
        assert_eq!(
            relative_to(Path::new("/a/b"), Path::new("/a/x.rs")),
            PathBuf::from("../x.rs")
        );
        assert_eq!(
            relative_to(Path::new("/a/b"), Path::new("/a/b/c.rs")),
            PathBuf::from("c.rs")
        );
        assert_eq!(
            relative_to(Path::new("/a/b"), Path::new("/q")),
            PathBuf::from("../../q")
        );
    }

    #[test]
    fn normalize_collapses_dots() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(normalize(Path::new("../../x")), Path::new("../../x"));
        assert_eq!(normalize(Path::new("/..")), Path::new("/"));
        assert_eq!(normalize(Path::new("")), Path::new("."));
    }
}
