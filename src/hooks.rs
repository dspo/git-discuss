//! Git hook installation. Hooks are plain POSIX sh scripts with a marked, idempotent block:

use std::fs;
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use crate::error::Result;

pub const HOOK_NAMES: [&str; 3] = ["pre-commit", "post-commit", "pre-merge-commit"];
pub const BEGIN: &str = "# git-discuss:begin";
pub const END: &str = "# git-discuss:end";

#[derive(Debug, Default)]
pub struct Report {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub appended: Vec<String>,
    pub removed: Vec<String>,
    pub deleted: Vec<String>,
}

/// Install (or refresh) the managed block in each hook. Existing hooks are preserved; the block
/// is appended once and replaced in place afterwards.
pub fn install(hooks_dir: &Path, bin: &Path) -> Result<Report> {
    fs::create_dir_all(hooks_dir)?;
    let mut report = Report::default();
    for name in HOOK_NAMES {
        let path = hooks_dir.join(name);
        let block = block_for(name, bin);
        match fs::read_to_string(&path) {
            Ok(existing) => {
                let had = existing.contains(BEGIN);
                let content = replace_block(&existing, &block);
                fs::write(&path, content)?;
                make_executable(&path)?;
                if had {
                    report.updated.push(name.to_string());
                } else {
                    report.appended.push(name.to_string());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut content = String::from("#!/bin/sh\n");
                content.push_str(&block);
                fs::write(&path, content)?;
                make_executable(&path)?;
                report.created.push(name.to_string());
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(report)
}

/// Remove the managed block from each hook; delete hooks that become empty.
pub fn uninstall(hooks_dir: &Path) -> Result<Report> {
    let mut report = Report::default();
    for name in HOOK_NAMES {
        let path = hooks_dir.join(name);
        let Ok(existing) = fs::read_to_string(&path) else {
            continue;
        };
        if !existing.contains(BEGIN) {
            continue;
        }
        let rest = strip_block(&existing);
        let meaningful: String = rest
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with("#!"))
            .collect::<Vec<_>>()
            .join("\n");
        if meaningful.trim().is_empty() {
            fs::remove_file(&path)?;
            report.deleted.push(name.to_string());
        } else {
            fs::write(&path, rest)?;
            make_executable(&path)?;
            report.removed.push(name.to_string());
        }
    }
    Ok(report)
}

/// The managed block for `hook`, invoking `bin` (falling back to `git-discuss` on PATH).
pub fn block_for(hook: &str, bin: &Path) -> String {
    let bin = bin
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "{BEGIN} -- installed by `git discuss init`; edits inside this block are overwritten.\n\
GD_BIN=\"{bin}\"\n\
if ! [ -x \"$GD_BIN\" ]; then GD_BIN=\"$(command -v git-discuss 2>/dev/null)\"; fi\n\
if [ -n \"$GD_BIN\" ] && [ -x \"$GD_BIN\" ]; then\n\
  \"$GD_BIN\" hook {hook} || exit $?\n\
else\n\
  echo \"git-discuss: hook {hook} skipped (git-discuss binary not found)\" >&2\n\
fi\n\
{END}\n"
    )
}

fn replace_block(existing: &str, block: &str) -> String {
    if let Some(range) = block_range(existing) {
        let mut s = String::with_capacity(existing.len() + block.len());
        s.push_str(&existing[..range.start]);
        s.push_str(block);
        s.push_str(&existing[range.end..]);
        return s;
    }
    let mut s = existing.to_string();
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s.push('\n');
    s.push_str(block);
    s
}

fn strip_block(existing: &str) -> String {
    match block_range(existing) {
        Some(range) => {
            let mut head = existing[..range.start].to_string();
            // drop the blank separator line we added when appending
            while head.ends_with("\n\n") {
                head.pop();
            }
            let mut s = head;
            s.push_str(&existing[range.end..]);
            s
        }
        None => existing.to_string(),
    }
}

/// Byte range of the managed block, including the line terminator after `END`.
fn block_range(s: &str) -> Option<std::ops::Range<usize>> {
    let start = s.find(BEGIN)?;
    let after = &s[start..];
    let end_rel = after.find(END)?;
    let mut end = start + end_rel + END.len();
    if s[end..].starts_with('\n') {
        end += 1;
    }
    Some(start..end)
}

fn make_executable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let mut perm = fs::metadata(path)?.permissions();
        perm.set_mode(0o755);
        fs::set_permissions(path, perm)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_is_idempotent_and_preserves_user_content() {
        let user = "#!/bin/sh\necho user hook\n";
        let b1 = block_for("pre-commit", Path::new("/bin/git-discuss"));
        let once = replace_block(user, &b1);
        assert!(once.starts_with(user));
        assert_eq!(once.matches(BEGIN).count(), 1);
        let twice = replace_block(&once, &b1);
        assert_eq!(once, twice);
        let b2 = block_for("pre-commit", Path::new("/other/git-discuss"));
        let updated = replace_block(&once, &b2);
        assert!(updated.contains("/other/git-discuss"));
        assert!(!updated.contains("/bin/git-discuss"));
        assert_eq!(updated.matches(BEGIN).count(), 1);
        assert_eq!(strip_block(&updated), user);
    }

    #[test]
    fn install_then_uninstall_cleans_up() {
        let dir = std::env::temp_dir().join(format!(
            "git-discuss-hooks-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pre-commit"), "#!/bin/sh\necho mine\n").unwrap();
        let r = install(&dir, Path::new("/bin/git-discuss")).unwrap();
        assert_eq!(r.created.len(), 2);
        assert_eq!(r.appended, vec!["pre-commit".to_string()]);
        let r = uninstall(&dir).unwrap();
        assert_eq!(r.deleted.len(), 2);
        assert_eq!(r.removed.len(), 1);
        assert_eq!(
            fs::read_to_string(dir.join("pre-commit")).unwrap(),
            "#!/bin/sh\necho mine\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
