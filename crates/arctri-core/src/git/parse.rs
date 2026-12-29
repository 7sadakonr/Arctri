//! `src/main/git/changes.ts`: what git prints, as the sidebar reads it.

use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileStatus {
    pub path: String,
    /// Two-letter porcelain status, e.g. ' M', '??', 'A '.
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: String,
    pub added: u64,
    pub deleted: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Changes {
    pub files: Vec<ChangedFile>,
    pub added: u64,
    pub deleted: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BranchInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Refs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub local: Vec<BranchInfo>,
    pub remote: Vec<BranchInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    /// Seconds since the epoch.
    pub time: u64,
    pub refs: Vec<String>,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommitFile {
    pub path: String,
    pub status: String,
    pub added: u64,
    pub deleted: u64,
}

pub const LOG_FORMAT: &str = "%H%x09%h%x09%an%x09%at%x09%D%x09%s";
pub const REFS_FORMAT: &str =
    "%(refname)%09%(HEAD)%09%(upstream:short)%09%(upstream:track,nobracket)";

fn unquote(p: &str) -> String {
    match p.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => p.to_string(),
    }
}

/// `git status -s` (paths relative to the working folder); entries outside it ("../x") are dropped.
pub fn parse_status(text: &str) -> Vec<FileStatus> {
    text.lines()
        .filter(|l| l.len() >= 4 && l.is_char_boundary(2) && l.is_char_boundary(3))
        .filter_map(|line| {
            let mut path = &line[3..];
            if let Some(i) = path.find(" -> ") {
                path = &path[i + 4..]; // rename: the new name
            }
            let path = unquote(path);
            (!path.starts_with("../")).then(|| FileStatus {
                path,
                status: line[..2].to_string(),
            })
        })
        .collect()
}

/// The new name of a rename as `--numstat` prints it ("a/{b => c}/d" or "old => new").
fn renamed_to(p: &str) -> String {
    static BRACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^}]* => ([^}]*)\}").unwrap());
    if BRACE.is_match(p) {
        return BRACE.replace(p, "$1").replace("//", "/");
    }
    match p.find(" => ") {
        Some(i) => p[i + 4..].to_string(),
        None => p.to_string(),
    }
}

/// "added<TAB>deleted<TAB>path"; binary files show "-".
pub fn parse_numstat(text: &str) -> HashMap<String, (u64, u64)> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let number = |s: &str| if s == "-" { Some(0) } else { s.parse().ok() };
            let a = number(parts.next()?)?;
            let d = number(parts.next()?)?;
            Some((unquote(&renamed_to(parts.next()?)), (a, d)))
        })
        .collect()
}

pub fn combine_changes(status: &str, numstat: &str) -> Changes {
    let stats = parse_numstat(numstat);
    let files: Vec<ChangedFile> = parse_status(status)
        .into_iter()
        .map(|f| {
            let (added, deleted) = stats.get(&f.path).copied().unwrap_or_default();
            ChangedFile {
                path: f.path,
                status: f.status,
                added,
                deleted,
            }
        })
        .collect();
    Changes {
        added: files.iter().map(|f| f.added).sum(),
        deleted: files.iter().map(|f| f.deleted).sum(),
        files,
    }
}

/// The `##STATUS ... ##NUMSTAT` sections the WSL helper answers with.
fn sections(text: &str) -> Option<(&str, &str)> {
    let rest = &text[text.find("##STATUS")? + "##STATUS".len()..];
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    let (status, numstat) = rest.split_once("##NUMSTAT").unwrap_or((rest, ""));
    Some((
        status.strip_suffix('\n').unwrap_or(status),
        numstat.strip_prefix('\n').unwrap_or(numstat),
    ))
}

pub fn parse_helper_git_stat(text: &str) -> Option<Changes> {
    sections(text).map(|(s, n)| combine_changes(s, n))
}

pub fn parse_helper_git_show(text: &str) -> Option<Vec<CommitFile>> {
    sections(text).map(|(s, n)| parse_commit_files(s, n))
}

/// `git for-each-ref --format=REFS_FORMAT`.
pub fn parse_refs(text: &str) -> Refs {
    static AHEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"ahead (\d+)").unwrap());
    static BEHIND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"behind (\d+)").unwrap());
    let mut out = Refs::default();
    for line in text.split('\n') {
        let mut fields = line.split('\t');
        let mut next = || fields.next().unwrap_or_default();
        let (full, head, upstream, track) = (next(), next(), next(), next());
        let count = |re: &Regex| re.captures(track).and_then(|c| c[1].parse().ok());
        let mut info = BranchInfo {
            upstream: Some(upstream.to_string()).filter(|u| !u.is_empty()),
            ahead: count(&AHEAD),
            behind: count(&BEHIND),
            ..Default::default()
        };
        if let Some(name) = full.strip_prefix("refs/heads/") {
            info.name = name.to_string();
            if head.trim() == "*" {
                out.current = Some(info.name.clone());
            }
            out.local.push(info);
        } else if let Some(name) = full.strip_prefix("refs/remotes/") {
            if !name.ends_with("/HEAD") {
                info.name = name.to_string();
                out.remote.push(info);
            }
        }
    }
    out
}

/// `git log --format=LOG_FORMAT`.
pub fn parse_log(text: &str) -> Vec<Commit> {
    text.split('\n')
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(6, '\t').collect();
            let [hash, short, author, time, refs, subject] = parts[..] else {
                return None;
            };
            let hex = (7..=40).contains(&hash.len())
                && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            hex.then(|| Commit {
                hash: hash.into(),
                short: short.into(),
                author: author.into(),
                time: time.parse().unwrap_or(0),
                refs: refs
                    .split(", ")
                    .map(|r| r.strip_prefix("HEAD -> ").unwrap_or(r))
                    .filter(|r| !r.is_empty() && *r != "HEAD")
                    .map(String::from)
                    .collect(),
                subject: subject.into(),
            })
        })
        .collect()
}

/// Files a commit changed: `--name-status` and `--numstat` of `git show --format=`.
pub fn parse_commit_files(name_status: &str, numstat: &str) -> Vec<CommitFile> {
    let counts = parse_numstat(numstat);
    name_status
        .split('\n')
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let status = parts.next()?.chars().next()?;
            let path = parts.next_back()?.to_string();
            let (added, deleted) = counts.get(&path).copied().unwrap_or_default();
            Some(CommitFile {
                path,
                status: status.into(),
                added,
                deleted,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_status_and_numstat() {
        let c = combine_changes(
            " M src/a.ts\n?? \"ใหม่ x.txt\"\nR  old.ts -> new.ts\n M ../outside\n",
            "3\t1\tsrc/a.ts\n-\t-\tbin\n2\t0\t{old.ts => new.ts}\n",
        );
        let paths: Vec<&str> = c.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["src/a.ts", "ใหม่ x.txt", "new.ts"]);
        assert_eq!((c.added, c.deleted), (5, 1));
        let h = parse_helper_git_stat("##STATUS\n M a\n##NUMSTAT").unwrap();
        assert_eq!(h.files.len(), 1);
        assert_eq!(parse_helper_git_stat("nothing"), None);
    }

    #[test]
    fn reads_refs_log_and_commit_files() {
        let r = parse_refs("refs/heads/main\t*\torigin/main\tahead 2, behind 1\nrefs/remotes/origin/HEAD\t \t\t\nrefs/remotes/origin/main\t \t\t\n");
        assert_eq!(r.current.as_deref(), Some("main"));
        assert_eq!(
            (r.local[0].ahead, r.local[0].behind, r.remote.len()),
            (Some(2), Some(1), 1)
        );
        let log =
            parse_log("abcdef1\tabc\tMe\t5\tHEAD -> main, origin/main, HEAD\ta\tb\nnot a commit\n");
        assert_eq!(log.len(), 1);
        assert_eq!((log[0].refs.len(), log[0].subject.as_str()), (2, "a\tb"));
        let files = parse_commit_files("R100\ta/b\ta/c\nM\tx", "1\t2\ta/{b => c}\n-\t-\tx");
        assert_eq!((files[0].status.as_str(), files[0].added), ("R", 1));
        assert_eq!(files[1].deleted, 0);
    }
}
