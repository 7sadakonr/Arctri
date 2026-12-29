//! `worktree.ts`: the git commands behind worktree Spaces.

use crate::git::{self, valid_branch_name, Options, Raw};
use crate::types::EnvRef;
use serde::Serialize;
use std::time::Duration;

fn git(env: &EnvRef, cwd: &str, args: &[&str]) -> Raw {
    git::run(env, cwd, args, Options::default())
}

fn slow(env: &EnvRef, cwd: &str, args: &[&str], seconds: u64) -> Raw {
    let options = Options {
        timeout: Some(Duration::from_secs(seconds)),
        ..Default::default()
    };
    git::run(env, cwd, args, options)
}

fn done(r: Raw) -> Result<(), String> {
    if r.code == 0 {
        Ok(())
    } else {
        Err(git::error_text(&r))
    }
}

fn is_windows_path(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || p.starts_with("\\\\")
}

/// `<parent>/<repo>.worktrees/<name>`: next to the repository, never inside it.
pub fn worktree_path_for(repo_root: &str, name: &str) -> String {
    let windows = is_windows_path(repo_root);
    let (root, sep) = if windows {
        (repo_root.replace('/', "\\"), '\\')
    } else {
        (repo_root.to_string(), '/')
    };
    let root = root.trim_end_matches(sep);
    format!("{root}.worktrees{sep}{name}")
}

pub fn current_branch(env: &EnvRef, cwd: &str) -> Option<String> {
    let r = git(env, cwd, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let b = r.stdout.trim();
    (r.code == 0 && !b.is_empty() && b != "HEAD").then(|| b.to_string())
}

/// `git worktree add -b <branch> <path> <base>`, or without `-b` when the branch already exists.
pub fn add_worktree(
    env: &EnvRef,
    repo_root: &str,
    path: &str,
    branch: &str,
    base: &str,
    existing: bool,
) -> Result<(), String> {
    if !valid_branch_name(branch) || !valid_branch_name(base) {
        return Err("invalid branch name".into());
    }
    let args: &[&str] = if existing {
        &["worktree", "add", path, branch]
    } else {
        &["worktree", "add", "-b", branch, path, base]
    };
    done(slow(env, repo_root, args, 120))
}

pub fn is_dirty(env: &EnvRef, cwd: &str) -> bool {
    let r = git(env, cwd, &["status", "--porcelain"]);
    r.code != 0 || !r.stdout.trim().is_empty()
}

/// Commits on the Space's branch that its base does not have.
pub fn ahead_count(env: &EnvRef, cwd: &str, base: &str, branch: &str) -> u32 {
    let range = format!("{base}..{branch}");
    let r = git(env, cwd, &["rev-list", "--count", &range]);
    if r.code == 0 {
        r.stdout.trim().parse().unwrap_or(0)
    } else {
        0
    }
}

#[derive(Debug, Serialize)]
pub struct DiffFile {
    pub status: String,
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct DiffSummary {
    pub base: String,
    pub ahead: u32,
    pub dirty: bool,
    pub files: Vec<DiffFile>,
}

/// Files that differ from where the branch left its base (three-dot), plus uncommitted ones.
pub fn diff_summary(env: &EnvRef, worktree: &str, base: &str, branch: &str) -> DiffSummary {
    let range = format!("{base}...{branch}");
    let names = git(env, worktree, &["diff", "--name-status", &range]);
    DiffSummary {
        base: base.into(),
        ahead: ahead_count(env, worktree, base, branch),
        dirty: is_dirty(env, worktree),
        files: names
            .stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let (status, path) = l.split_once('\t').unwrap_or((l, ""));
                DiffFile {
                    status: status.into(),
                    path: path.into(),
                }
            })
            .collect(),
    }
}

pub fn diff_text(env: &EnvRef, worktree: &str, base: &str, branch: &str) -> String {
    const MAX: usize = 200_000;
    let range = format!("{base}...{branch}");
    let mut out = slow(env, worktree, &["diff", &range], 60).stdout;
    if out.len() > MAX {
        let mut at = MAX;
        while !out.is_char_boundary(at) {
            at -= 1;
        }
        out.truncate(at);
        out.push_str("\n[diff truncated]");
    }
    out
}

/// Why a merge did not happen: `dirty-space`, `dirty-base`, `conflict` or `git`.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeError {
    pub reason: &'static str,
    pub message: String,
}

pub fn refused(reason: &'static str, message: impl Into<String>) -> MergeError {
    MergeError {
        reason,
        message: message.into(),
    }
}

fn conflicted(r: &Raw) -> bool {
    format!("{}{}", r.stdout, r.stderr)
        .to_lowercase()
        .contains("conflict")
}

/// Merges the Space's branch into its base with `--no-ff`, in the base's own worktree. It refuses (and leaves
/// nothing behind) when the Space or the base has uncommitted work, and aborts on conflicts.
pub fn merge_into(
    env: &EnvRef,
    space: &str,
    base: &str,
    branch: &str,
    message: &str,
) -> Result<(), MergeError> {
    if is_dirty(env, space) {
        return Err(refused(
            "dirty-space",
            "The Space has uncommitted changes. Commit them first.",
        ));
    }
    if is_dirty(env, base) {
        return Err(refused(
            "dirty-base",
            "The base branch has uncommitted changes.",
        ));
    }
    let args = [
        "-c",
        "user.useConfigOnly=false",
        "merge",
        "--no-ff",
        "-m",
        message,
        branch,
    ];
    let r = slow(env, base, &args, 120);
    if r.code == 0 {
        return Ok(());
    }
    git(env, base, &["merge", "--abort"]);
    Err(if conflicted(&r) {
        refused(
            "conflict",
            "Merge conflict. The merge was aborted; ask the Space's agent to rebase.",
        )
    } else {
        refused("git", git::error_text(&r))
    })
}

/// Commits everything not committed yet in a worktree (nothing to commit is fine).
pub fn commit_all(env: &EnvRef, cwd: &str, message: &str) -> Result<(), String> {
    if !is_dirty(env, cwd) {
        return Ok(());
    }
    done(git(env, cwd, &["add", "-A"]))?;
    let args = ["-c", "user.useConfigOnly=false", "commit", "-m", message];
    done(slow(env, cwd, &args, 120))
}

/// Brings the latest of `base` into the Space's branch, inside the Space, so a conflict never touches the base.
pub fn merge_base_into(env: &EnvRef, space: &str, base: &str) -> Result<(), MergeError> {
    let args = ["-c", "user.useConfigOnly=false", "merge", "--no-edit", base];
    let r = slow(env, space, &args, 120);
    if r.code == 0 {
        return Ok(());
    }
    git(env, space, &["merge", "--abort"]);
    Err(if conflicted(&r) {
        refused(
            "conflict",
            "Merge conflict while bringing in the base branch. The merge was aborted.",
        )
    } else {
        refused("git", git::error_text(&r))
    })
}

/// Removes the worktree folder, then the branch. `force` discards uncommitted and unmerged work.
pub fn remove_worktree(
    env: &EnvRef,
    repo_root: &str,
    path: &str,
    branch: &str,
    force: bool,
) -> Result<(), String> {
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path);
    let rm = slow(env, repo_root, &args, 60);
    if rm.code != 0 && !rm.stderr.to_lowercase().contains("is not a working tree") {
        return Err(git::error_text(&rm));
    }
    git(env, repo_root, &["worktree", "prune"]);
    let br = git(
        env,
        repo_root,
        &["branch", if force { "-D" } else { "-d" }, branch],
    );
    if br.code != 0 && !br.stderr.to_lowercase().contains("not found") {
        return Err(git::error_text(&br));
    }
    Ok(())
}

pub fn branch_exists(env: &EnvRef, repo_root: &str, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    valid_branch_name(branch)
        && git(env, repo_root, &["rev-parse", "--verify", "-q", &name]).code == 0
}

#[derive(Debug, Clone, PartialEq)]
pub struct Checkout {
    pub path: String,
    /// `None` for a detached HEAD.
    pub branch: Option<String>,
    /// The repository's own checkout (the first one git lists).
    pub is_main: bool,
}

/// Every checkout of the repository: its own folder and each linked worktree, in git's order.
pub fn list_worktrees(env: &EnvRef, repo_root: &str) -> Vec<Checkout> {
    let r = git(env, repo_root, &["worktree", "list", "--porcelain"]);
    if r.code != 0 {
        return Vec::new();
    }
    let mut out: Vec<Checkout> = Vec::new();
    for line in r.stdout.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            out.push(Checkout {
                path: path.into(),
                branch: None,
                is_main: out.is_empty(),
            });
        } else if let (Some(b), Some(cur)) =
            (line.strip_prefix("branch refs/heads/"), out.last_mut())
        {
            cur.branch = Some(b.into());
        }
    }
    out
}

/// The worktree where `branch` is checked out, if any.
pub fn worktree_of_branch(env: &EnvRef, repo_root: &str, branch: &str) -> Option<String> {
    list_worktrees(env, repo_root)
        .into_iter()
        .find(|c| c.branch.as_deref() == Some(branch))
        .map(|c| c.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_worktrees_beside_the_repository() {
        assert_eq!(worktree_path_for("/a/repo/", "x"), "/a/repo.worktrees/x");
        assert_eq!(
            worktree_path_for("C:/a/repo", "x"),
            "C:\\a\\repo.worktrees\\x"
        );
    }
}
