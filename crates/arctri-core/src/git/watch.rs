//! `src/main/git/{repo-identity,repo-watcher}.ts`: which repository a folder belongs to, and noticing that it moved.

use crate::git::{self, Options};
use crate::types::EnvRef;
use notify::{RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct RepoIdentity {
    /// Same for every tab that works in the same worktree; a linked worktree has its own.
    pub repo_id: String,
    pub root: String,
    pub git_dir: String,
    pub common_dir: String,
}

fn env_key(env: &EnvRef) -> String {
    match env {
        EnvRef::Wsl { distro } => format!("wsl:{distro}"),
        EnvRef::Windows => "windows".into(),
        EnvRef::Local => "local".into(),
    }
}

/// The folder as the machine running Arctri can open it (a WSL path is reached through the share).
pub fn fs_path_of(env: &EnvRef, p: &str) -> PathBuf {
    match env {
        EnvRef::Wsl { distro } if p.starts_with('/') => git::drvfs_to_windows(p)
            .unwrap_or_else(|| crate::files::unc_of(distro, p))
            .into(),
        _ => p.into(),
    }
}

fn run(env: &EnvRef, cwd: &str, args: &[&str], seconds: u64) -> git::Raw {
    let options = Options {
        timeout: Some(Duration::from_secs(seconds)),
        ..Default::default()
    };
    git::run(env, cwd, args, options)
}

/// One `git rev-parse`: the worktree's top folder and where its metadata lives. `None` outside a repository.
pub fn resolve_repo(env: &EnvRef, cwd: &str) -> Option<RepoIdentity> {
    let args = [
        "rev-parse",
        "--show-toplevel",
        "--absolute-git-dir",
        "--git-common-dir",
    ];
    let r = run(env, cwd, &args, 10);
    if r.code != 0 {
        return None;
    }
    let mut lines = r.stdout.lines().map(str::trim).filter(|l| !l.is_empty());
    let (root, git_dir, common) = (lines.next()?, lines.next()?, lines.next()?);
    let absolute = common.starts_with(['/', '\\']) || common.as_bytes().get(1) == Some(&b':');
    // --git-common-dir may be relative to the folder git ran in
    let common_dir = if absolute {
        common.to_string()
    } else {
        let normal = git_dir.replace('\\', "/");
        match normal.rfind("/worktrees/") {
            Some(i) if !normal[i + 11..].contains('/') => git_dir[..i].to_string(),
            _ => git_dir.to_string(),
        }
    };
    let normal = root.replace('\\', "/");
    let normal = normal.trim_end_matches('/');
    let drive = root.as_bytes().get(1) == Some(&b':');
    let key = if *env == EnvRef::Windows || drive {
        normal.to_lowercase()
    } else {
        normal.to_string()
    };
    Some(RepoIdentity {
        repo_id: format!("{}|{key}", env_key(env)),
        root: root.into(),
        git_dir: git_dir.into(),
        common_dir,
    })
}

/// What a branch switch, commit, pull or reset changes. `None` when git cannot answer right now. The index is left
/// out on purpose: editors stage and refresh it all the time.
pub fn fingerprint(env: &EnvRef, cwd: &str, git_dir: &Path) -> Option<String> {
    let format =
        "--format=%(HEAD)\t%(refname:short)\t%(objectname)\t%(upstream)\t%(upstream:track)";
    let refs = run(env, cwd, &["for-each-ref", format, "refs/heads"], 15);
    if refs.code != 0 {
        return None;
    }
    let head = match refs.stdout.split('\n').find(|l| l.starts_with('*')) {
        Some(l) => l.get(2..).unwrap_or_default().to_string(),
        None => {
            let sha = run(env, cwd, &["rev-parse", "--verify", "-q", "HEAD"], 15);
            format!("(detached)\t{}\t\t", sha.stdout.trim())
        }
    };
    let ops: Vec<&str> = [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ]
    .into_iter()
    .filter(|f| git_dir.join(f).exists())
    .collect();
    Some(format!("{head}\t{}", ops.join(",")))
}

/// Why the fingerprint changed, in terms of what the views reload.
pub fn change_reason(before: &str, after: &str) -> &'static str {
    let (mut b, mut a) = (before.split('\t'), after.split('\t'));
    if b.next() != a.next() {
        "branch"
    } else if b.next() != a.next() {
        "head"
    } else {
        "refs"
    }
}

fn matters(path: &Path, roots: &[PathBuf]) -> bool {
    const IGNORED: [&str; 9] = [
        "index",
        "index.lock",
        "objects",
        "gc.log",
        "hooks",
        "logs",
        "lfs",
        "info",
        "config.lock",
    ];
    let below = roots.iter().find_map(|r| path.strip_prefix(r).ok());
    let first = below.and_then(|p| p.iter().next()).and_then(|s| s.to_str());
    !matches!(first, Some(f) if IGNORED.contains(&f) || f == "COMMIT_EDITMSG")
}

/// Watches the git metadata folders; `on_event` only means "look". `None` when nothing could be watched.
pub fn watch(
    git_dir: &Path,
    common_dir: &Path,
    on_event: impl Fn() + Send + 'static,
) -> Option<notify::RecommendedWatcher> {
    // events carry resolved paths (on macOS /tmp is /private/tmp)
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (git_dir, common_dir) = (real(git_dir), real(common_dir));
    let roots = vec![git_dir.clone(), common_dir.clone()];
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event {
            if !event.kind.is_access() && event.paths.iter().any(|p| matters(p, &roots)) {
                on_event();
            }
        }
    })
    .ok()?;
    let mut any = false;
    for (dir, mode) in [
        (git_dir.clone(), RecursiveMode::NonRecursive),
        (common_dir.join("refs"), RecursiveMode::Recursive),
        (common_dir, RecursiveMode::NonRecursive),
    ] {
        any |= watcher.watch(&dir, mode).is_ok();
    }
    any.then_some(watcher)
}
