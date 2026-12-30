//! What the panels read from git, and the rules they apply to it (`features/sidebar` of the Electron app).
use crate::backend::Backend;
use crate::i18n::{t, tf};
use gpui::{App, SharedString};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

/// One call to the core, read into `T`. `None` for a refusal, an error, or a `null` answer.
pub async fn ask<T: DeserializeOwned>(
    backend: &Backend,
    channel: &'static str,
    payload: Value,
) -> Option<T> {
    let value = backend.call(channel, payload).await.ok()?.ok()?;
    serde_json::from_value(value).ok()
}

/// `{ ok: true }` or `{ ok: false, error }`: what every action that writes answers.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Outcome {
    pub ok: bool,
    pub error: Option<String>,
    pub message: Option<String>,
    pub code: Option<String>,
}

/// Runs an action; `Err` carries the reason in the core's (or git's) own words.
pub async fn act(
    backend: &Backend,
    channel: &'static str,
    payload: Value,
) -> Result<Outcome, String> {
    let done: Option<Outcome> = ask(backend, channel, payload).await;
    match done {
        Some(o) if o.ok => Ok(o),
        Some(o) => Err(o.error.unwrap_or_else(|| "?".into())),
        None => Err("?".into()),
    }
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct ChangedFile {
    pub path: String,
    /// Two-letter porcelain status, e.g. ` M`, `??`, `A `.
    pub status: String,
    #[serde(default)]
    pub added: u64,
    #[serde(default)]
    pub deleted: u64,
}

#[derive(Deserialize, Clone, PartialEq, Default, Debug)]
pub struct Changes {
    pub files: Vec<ChangedFile>,
    pub added: u64,
    pub deleted: u64,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Branch {
    pub name: String,
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Refs {
    pub current: Option<String>,
    pub local: Vec<Branch>,
    pub remote: Vec<Branch>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub time: u64,
    pub refs: Vec<String>,
    pub subject: String,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct CommitFile {
    pub path: String,
    pub status: String,
    #[serde(default)]
    pub added: u64,
    #[serde(default)]
    pub deleted: u64,
}

/// Where the branch stands against its upstream, as the core keeps it up to date.
#[derive(Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Snapshot {
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub status: String,
    pub dirty_on_disk: bool,
    pub unsaved_in_arctri: Vec<String>,
    pub active_agent: bool,
    pub fetched_at: Option<i64>,
}

pub fn base_name(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn dir_name(path: &str) -> String {
    let path = path.trim_end_matches(['/', '\\']).replace('\\', "/");
    path.rsplit_once('/')
        .map_or(String::new(), |(dir, _)| dir.to_string())
}

/// `git status -s` gives two letters: what is staged, then what is not.
pub fn is_staged(status: &str) -> bool {
    status.chars().next().is_some_and(|c| c != ' ' && c != '?')
}

pub fn is_unstaged(status: &str) -> bool {
    status == "??" || status.chars().nth(1).is_some_and(|c| c != ' ')
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tick {
    On,
    /// Only some of its changes are staged.
    Mixed,
    Off,
}

pub fn tick_of(status: &str) -> Tick {
    match (is_staged(status), is_unstaged(status)) {
        (false, _) => Tick::Off,
        (true, true) => Tick::Mixed,
        (true, false) => Tick::On,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Modified,
    Added,
    Deleted,
    Renamed,
    Conflicted,
}

impl Mark {
    pub fn of(status: &str) -> Self {
        if status == "??" {
            Mark::Added
        } else if status.contains('U') || status == "AA" || status == "DD" {
            Mark::Conflicted
        } else if status.contains('R') {
            Mark::Renamed
        } else if status.contains('D') {
            Mark::Deleted
        } else if status.contains('A') {
            Mark::Added
        } else {
            Mark::Modified
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Mark::Modified => "M",
            Mark::Added => "A",
            Mark::Deleted => "D",
            Mark::Renamed => "R",
            Mark::Conflicted => "!",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Mark::Modified => "status.modified",
            Mark::Added => "status.added",
            Mark::Deleted => "status.deleted",
            Mark::Renamed => "status.renamed",
            Mark::Conflicted => "status.conflicted",
        }
    }
}

/// The rules the core applies before `git switch -c`.
pub fn valid_new_branch(name: &str) -> bool {
    let first = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    first
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./+-".contains(c))
        && !name.contains("..")
        && !name.contains("//")
        && !name.ends_with(['/', '.'])
        && !name
            .split('/')
            .any(|part| part.starts_with('.') || part.ends_with(".lock"))
}

/// The one remote button does what is most useful now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Remote {
    Fetch,
    Update(u64),
    Push(u64),
    Publish,
    /// Both sides have new commits: nothing is done for the person.
    Resolve,
}

pub fn remote_action(snap: Option<&Snapshot>, current: Option<&Branch>) -> Remote {
    let behind = snap
        .and_then(|s| s.behind)
        .or(current.and_then(|b| b.behind))
        .unwrap_or(0);
    let ahead = snap
        .and_then(|s| s.ahead)
        .or(current.and_then(|b| b.ahead))
        .unwrap_or(0);
    match snap.map(|s| s.status.as_str()) {
        Some("diverged") => Remote::Resolve,
        Some("no-upstream") => Remote::Publish,
        Some("behind") => Remote::Update(behind),
        Some("ahead") => Remote::Push(ahead),
        Some(_) => Remote::Fetch,
        None if current.is_some_and(|b| b.upstream.is_none()) => Remote::Publish,
        None if behind > 0 => Remote::Update(behind),
        None if ahead > 0 => Remote::Push(ahead),
        None => Remote::Fetch,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ago {
    Now,
    Minutes(u64),
    Hours(u64),
    Days(u64),
    /// Older than a month: the date itself.
    Date,
}

pub fn ago(then_secs: u64, now_secs: u64) -> Ago {
    let diff = now_secs.saturating_sub(then_secs);
    match diff {
        0..60 => Ago::Now,
        60..3600 => Ago::Minutes(diff / 60),
        3600..86_400 => Ago::Hours(diff / 3600),
        86_400..2_592_000 => Ago::Days(diff / 86_400),
        _ => Ago::Date,
    }
}

/// `d/m/y` of a time in seconds since the epoch (UTC).
fn date_of(secs: u64) -> String {
    // civil-from-days, H. Hinnant
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}/{m:02}/{y}")
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// "3 hours ago" in the interface language.
pub fn relative_time(cx: &App, secs: u64) -> SharedString {
    let say = |one, many, n: u64| {
        tf(
            cx,
            if n == 1 { one } else { many },
            &[("n", &n.to_string())],
        )
    };
    match ago(secs, now_secs()) {
        Ago::Now => t(cx, "time.now"),
        Ago::Minutes(n) => say("time.minute", "time.minutes", n),
        Ago::Hours(n) => say("time.hour", "time.hours", n),
        Ago::Days(n) => say("time.day", "time.days", n),
        Ago::Date => date_of(secs).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_two_status_letters() {
        assert_eq!(tick_of(" M"), Tick::Off);
        assert_eq!(tick_of("??"), Tick::Off);
        assert_eq!(tick_of("M "), Tick::On);
        assert_eq!(tick_of("MM"), Tick::Mixed);
        assert_eq!(Mark::of("??"), Mark::Added);
        assert_eq!(Mark::of("UU"), Mark::Conflicted);
        assert_eq!(Mark::of("R "), Mark::Renamed);
        assert_eq!(Mark::of(" D"), Mark::Deleted);
        assert_eq!(Mark::of(" M"), Mark::Modified);
    }

    #[test]
    fn splits_paths() {
        assert_eq!(base_name("a/b/c.rs"), "c.rs");
        assert_eq!(base_name("new/dir/"), "dir");
        assert_eq!(dir_name("a\\b\\c.rs"), "a/b");
        assert_eq!(dir_name("c.rs"), "");
    }

    #[test]
    fn checks_new_branch_names() {
        for good in ["feature/login", "v1.2", "a_b-c+d"] {
            assert!(valid_new_branch(good), "{good}");
        }
        for bad in [
            "", "-x", ".a", "a..b", "a//b", "a/", "a.lock", "a b", "a/.b",
        ] {
            assert!(!valid_new_branch(bad), "{bad}");
        }
    }

    #[test]
    fn picks_the_remote_action() {
        let branch = |upstream: Option<&str>, ahead, behind| Branch {
            name: "main".into(),
            upstream: upstream.map(str::to_string),
            ahead,
            behind,
        };
        let snap = |status: &str, ahead, behind| Snapshot {
            status: status.into(),
            ahead,
            behind,
            ..Default::default()
        };
        assert_eq!(remote_action(None, None), Remote::Fetch);
        assert_eq!(
            remote_action(None, Some(&branch(None, None, None))),
            Remote::Publish
        );
        assert_eq!(
            remote_action(None, Some(&branch(Some("o/m"), Some(2), None))),
            Remote::Push(2)
        );
        assert_eq!(
            remote_action(Some(&snap("behind", None, Some(3))), None),
            Remote::Update(3)
        );
        assert_eq!(
            remote_action(Some(&snap("diverged", Some(1), Some(1))), None),
            Remote::Resolve
        );
        assert_eq!(
            remote_action(Some(&snap("up-to-date", None, None)), None),
            Remote::Fetch
        );
    }

    #[test]
    fn tells_how_long_ago() {
        assert_eq!(ago(100, 130), Ago::Now);
        assert_eq!(ago(0, 7200), Ago::Hours(2));
        assert_eq!(ago(0, 3 * 86_400), Ago::Days(3));
        assert_eq!(ago(0, 40 * 86_400), Ago::Date);
        assert_eq!(date_of(0), "01/01/1970");
        assert_eq!(date_of(1_735_689_600), "01/01/2025");
    }
}
