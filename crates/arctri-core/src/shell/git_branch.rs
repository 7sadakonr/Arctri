//! `src/main/shell/git.ts`: the branch from `.git/HEAD`, without running git.

use std::path::Path;

/// The branch of the folder, or a short sha when detached.
pub fn git_branch_of(cwd: &str) -> Option<String> {
    let mut dir = Path::new(cwd);
    for _ in 0..40 {
        let dot_git = dir.join(".git");
        if let Ok(meta) = std::fs::metadata(&dot_git) {
            let head_path = if meta.is_file() {
                let text = std::fs::read_to_string(&dot_git).ok()?;
                let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?;
                dir.join(target.trim()).join("HEAD")
            } else {
                dot_git.join("HEAD")
            };
            if let Ok(head) = std::fs::read_to_string(head_path) {
                let head = head.trim();
                let branch = head
                    .strip_prefix("ref:")
                    .and_then(|r| r.trim().strip_prefix("refs/heads/"));
                return Some(match branch {
                    Some(b) => b.to_string(),
                    None => head.chars().take(7).collect(),
                });
            }
        }
        dir = dir.parent()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_branch_worktree_and_detached_head() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".git/worktrees/w")).unwrap();
        std::fs::create_dir_all(root.join("sub/deep")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        let at = |p: &str| git_branch_of(root.join(p).to_str().unwrap());
        assert_eq!(at("sub/deep").as_deref(), Some("feat/x"));
        std::fs::write(root.join(".git/worktrees/w/HEAD"), "0123456789abcdef\n").unwrap();
        std::fs::write(root.join("sub/.git"), "gitdir: ../.git/worktrees/w\n").unwrap();
        assert_eq!(at("sub").as_deref(), Some("0123456"));
    }
}
