//! `src/main/git`: running git for a tab's folder, and the actions that write.

pub mod parse;
pub mod sync;
pub mod watch;

use crate::proc;
use crate::types::EnvRef;
use regex::Regex;
use serde_json::{json, Value};

use std::sync::LazyLock;
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct Raw {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub type GitResult = Result<String, String>;

pub fn result_json(r: GitResult) -> Value {
    match r {
        Ok(out) => json!({ "ok": true, "out": out }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

/// `/mnt/d/proj` (a Windows drive seen from WSL) as `D:\proj`: git for Windows reads it far faster.
pub fn drvfs_to_windows(cwd: &str) -> Option<String> {
    let rest = cwd.strip_prefix("/mnt/")?;
    let drive = rest.chars().next().filter(char::is_ascii_alphabetic)?;
    let tail = &rest[1..];
    if !tail.is_empty() && !tail.starts_with('/') {
        return None;
    }
    let tail = if tail.is_empty() { "/" } else { tail };
    Some(format!(
        "{}:{}",
        drive.to_ascii_uppercase(),
        tail.replace('/', "\\")
    ))
}

/// A branch name git accepts and that is safe as a single argument.
pub fn valid_branch_name(name: &str) -> bool {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_./+-]*$").unwrap());
    NAME.is_match(name)
        && name.len() <= 200
        && !name.contains("..")
        && !name.contains("//")
        && !name.ends_with('/')
        && !name.ends_with('.')
        && !name
            .split('/')
            .any(|p| p.starts_with('.') || p.ends_with(".lock"))
}

/// Relative paths only, inside the folder: what the sidebar sends for stage/unstage.
pub fn safe_paths(paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|p| {
            let b = p.as_bytes();
            let drive = b.len() > 2 && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\');
            !p.is_empty()
                && !p.starts_with(['/', '\\'])
                && !drive
                && !p.split(['/', '\\']).any(|s| s == "..")
                && !p.contains('\0')
        })
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Options<'a> {
    pub stdin: Option<&'a str>,
    pub timeout: Option<Duration>,
}

/// The programs that can run git for this folder, in the order they are tried.
pub fn invocations(env: &EnvRef, cwd: &str, args: &[&str]) -> Vec<(String, Vec<String>)> {
    let windows = |dir: &str| {
        let mut argv = vec!["-C".to_string(), dir.to_string()];
        argv.extend(args.iter().map(|a| a.to_string()));
        ("git".to_string(), argv)
    };
    let EnvRef::Wsl { distro } = env else {
        return vec![windows(cwd)];
    };
    let mut argv: Vec<String> = [
        "-d",
        distro,
        "--exec",
        "env",
        "GIT_TERMINAL_PROMPT=0",
        "git",
        "-C",
        cwd,
    ]
    .map(String::from)
    .into();
    argv.extend(args.iter().map(|a| a.to_string()));
    let in_wsl = (crate::wsl::exe_path(), argv);
    match drvfs_to_windows(cwd) {
        Some(win) => vec![windows(&win), in_wsl],
        None => vec![in_wsl],
    }
}

/// Runs git; a program that is not installed falls back to the next way of running it.
pub fn run(env: &EnvRef, cwd: &str, args: &[&str], options: Options) -> Raw {
    let mut last = Raw {
        code: -1,
        stderr: "git is not available".into(),
        ..Default::default()
    };
    for (file, argv) in invocations(env, cwd, args) {
        let mut cmd = proc::command(&file);
        cmd.args(argv)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C");
        let out = proc::run(
            cmd,
            options.stdin.map(str::as_bytes),
            options.timeout.unwrap_or(Duration::from_secs(30)),
        );
        let missing = out.not_found;
        last = Raw {
            code: out.code,
            stdout: out.text(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        };
        if out.timed_out && last.stderr.is_empty() {
            last.stderr = "git did not finish in time".into();
        }
        if !missing {
            break;
        }
    }
    last
}

fn quick(env: &EnvRef, cwd: &str, args: &[&str], seconds: u64) -> Raw {
    let options = Options {
        timeout: Some(Duration::from_secs(seconds)),
        ..Default::default()
    };
    run(env, cwd, args, options)
}

/// The part of git's complaint worth showing: its `fatal:`/`error:` lines, or the first lines.
pub fn error_text(r: &Raw) -> String {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(fatal|error|hint):").unwrap());
    static EMPTY_HINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^hint:\s*$").unwrap());
    let text = if r.stderr.is_empty() {
        &r.stdout
    } else {
        &r.stderr
    };
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let key: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| KEY.is_match(l) && !EMPTY_HINT.is_match(l))
        .collect();
    let chosen = if key.is_empty() { lines } else { key };
    let joined = chosen.into_iter().take(3).collect::<Vec<_>>().join(" ");
    match joined.chars().take(400).collect::<String>() {
        s if s.is_empty() => "git failed".into(),
        s => s,
    }
}

fn outcome(r: Raw) -> GitResult {
    if r.code == 0 {
        Ok(r.stdout)
    } else {
        Err(error_text(&r))
    }
}

/// `None` paths means everything.
pub fn stage(env: &EnvRef, cwd: &str, paths: Option<&[String]>) -> GitResult {
    let args = match paths {
        Some(p) if !safe_paths(p) => return Err("invalid path".into()),
        Some(p) => [vec!["add", "--"], p.iter().map(String::as_str).collect()].concat(),
        None => vec!["add", "-A"],
    };
    outcome(quick(env, cwd, &args, 30))
}

pub fn unstage(env: &EnvRef, cwd: &str, paths: Option<&[String]>) -> GitResult {
    if paths.is_some_and(|p| !safe_paths(p)) {
        return Err("invalid path".into());
    }
    let has_head = quick(env, cwd, &["rev-parse", "--verify", "-q", "HEAD"], 30).code == 0;
    let list: Vec<&str> = paths.into_iter().flatten().map(String::as_str).collect();
    let args = match (has_head, paths.is_some()) {
        (true, false) => vec!["reset", "-q"],
        (true, true) => [vec!["restore", "--staged", "--"], list].concat(),
        (false, false) => vec!["rm", "--cached", "-r", "-q", "--", "."],
        (false, true) => [vec!["rm", "--cached", "-r", "-q", "--"], list].concat(),
    };
    outcome(quick(env, cwd, &args, 30))
}

/// Commits what is staged; with nothing staged it refuses rather than guessing what was meant.
pub fn commit(env: &EnvRef, cwd: &str, message: &str) -> GitResult {
    if message.trim().is_empty() {
        return Err("empty message".into());
    }
    let staged = quick(env, cwd, &["diff", "--cached", "--quiet"], 30);
    match staged.code {
        0 => return Err("no files ticked".into()),
        1 => {}
        _ => return Err(error_text(&staged)),
    }
    let text = if message.ends_with('\n') {
        message.to_string()
    } else {
        format!("{message}\n")
    };
    let options = Options {
        stdin: Some(&text),
        timeout: Some(Duration::from_secs(120)),
    };
    outcome(run(env, cwd, &["commit", "-F", "-"], options))
}

pub fn create_branch(env: &EnvRef, cwd: &str, name: &str) -> GitResult {
    if !valid_branch_name(name) {
        return Err("invalid branch name".into());
    }
    outcome(quick(env, cwd, &["switch", "-c", name], 30))
}

/// `git push`, or `git push -u <remote> <branch>` when the branch has no upstream yet.
pub fn push(env: &EnvRef, cwd: &str) -> GitResult {
    let upstream = quick(
        env,
        cwd,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
        30,
    );
    if upstream.code == 0 {
        return outcome(quick(env, cwd, &["push"], 180));
    }
    let branch = quick(env, cwd, &["rev-parse", "--abbrev-ref", "HEAD"], 30).stdout;
    let branch = branch.trim();
    if branch.is_empty() || branch == "HEAD" {
        return Err("not on a branch".into());
    }
    let remotes = quick(env, cwd, &["remote"], 30).stdout;
    let remotes: Vec<&str> = remotes
        .lines()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .collect();
    let remote = if remotes.contains(&"origin") {
        "origin"
    } else {
        remotes.first().ok_or("no remote configured")?
    };
    outcome(quick(env, cwd, &["push", "-u", remote, branch], 180))
}

pub fn fetch(env: &EnvRef, cwd: &str) -> GitResult {
    outcome(quick(env, cwd, &["fetch", "--prune"], 180))
}

/// Brings in new commits, but never makes a merge commit or leaves conflicts behind.
pub fn pull(env: &EnvRef, cwd: &str) -> GitResult {
    outcome(quick(env, cwd, &["pull", "--ff-only"], 180))
}

/// A remote branch (`origin/x`) is switched to as a local one that tracks it.
pub fn switch(env: &EnvRef, cwd: &str, name: &str, remote: bool) -> GitResult {
    if !valid_branch_name(name) {
        return Err("invalid branch name".into());
    }
    if !remote {
        return outcome(quick(env, cwd, &["switch", name], 30));
    }
    let local = name.split_once('/').map_or(name, |(_, rest)| rest);
    if !valid_branch_name(local) {
        return Err("invalid branch name".into());
    }
    let reference = format!("refs/heads/{local}");
    let exists = quick(env, cwd, &["rev-parse", "--verify", "-q", &reference], 30).code == 0;
    let args = if exists {
        vec!["switch", local]
    } else {
        vec!["switch", "--track", name]
    };
    outcome(quick(env, cwd, &args, 30))
}

/// The read-only queries of the sidebar, run by git on this machine (`cwd` is a folder here).
pub mod local {
    use super::parse::*;
    use crate::proc;
    use std::time::Duration;

    /// status and diff walk the whole working tree; on a big repository that takes a while.
    const SLOW: Duration = Duration::from_secs(12);
    const FAST: Duration = Duration::from_millis(2500);

    fn git(cwd: &str, args: &[&str], timeout: Duration) -> Option<String> {
        let mut cmd = proc::command("git");
        cmd.args(["-c", "core.quotepath=off", "--no-optional-locks"])
            .args(args)
            .current_dir(cwd)
            .env("GIT_OPTIONAL_LOCKS", "0");
        let out = proc::run(cmd, None, timeout);
        out.ok().then(|| out.text())
    }

    fn inside(cwd: &str) -> bool {
        git(cwd, &["rev-parse", "--is-inside-work-tree"], FAST).is_some()
    }

    pub fn head_text(cwd: &str, rel: &str) -> Option<String> {
        rev_text(cwd, rel, "HEAD")
    }

    pub fn rev_text(cwd: &str, rel: &str, rev: &str) -> Option<String> {
        if rev.starts_with('-') {
            return None;
        }
        let spec = format!("{rev}:./{}", rel.replace('\\', "/"));
        git(cwd, &["show", &spec], FAST)
    }

    /// Every status below `cwd` including ignored paths ("!!"); used to colour the file tree.
    pub fn status_all(cwd: &str) -> Option<Vec<FileStatus>> {
        git(cwd, &["status", "-s", "--ignored=matching"], SLOW).map(|o| parse_status(&o))
    }

    pub fn changes(cwd: &str) -> Option<Changes> {
        let status = git(cwd, &["status", "-s"], SLOW)?;
        let numstat = git(cwd, &["diff", "--relative", "--numstat", "HEAD"], SLOW);
        Some(combine_changes(&status, &numstat.unwrap_or_default()))
    }

    pub fn refs(cwd: &str) -> Option<Refs> {
        if !inside(cwd) {
            return None;
        }
        let format = format!("--format={REFS_FORMAT}");
        git(
            cwd,
            &["for-each-ref", &format, "refs/heads", "refs/remotes"],
            FAST,
        )
        .map(|o| parse_refs(&o))
    }

    pub fn log(cwd: &str, limit: u32) -> Option<Vec<Commit>> {
        if !inside(cwd) {
            return None;
        }
        let (limit, format) = (limit.to_string(), format!("--format={LOG_FORMAT}"));
        // a repository without commits has no log: an empty history, not an error
        let out = git(cwd, &["log", "-n", &limit, &format], FAST);
        Some(parse_log(&out.unwrap_or_default()))
    }

    pub fn commit_files(cwd: &str, hash: &str) -> Option<Vec<CommitFile>> {
        if hash.starts_with('-') {
            return None;
        }
        let show = |what| {
            git(
                cwd,
                &["show", "--format=", "--relative", what, "-M", hash],
                FAST,
            )
        };
        let status = show("--name-status")?;
        Some(parse_commit_files(
            &status,
            &show("--numstat").unwrap_or_default(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_names_and_paths() {
        for ok in ["main", "feat/a-b_1.2", "v1+x"] {
            assert!(valid_branch_name(ok), "{ok}");
        }
        for bad in ["-x", "a..b", "a/", "a.lock", "a b", "x/.y", ""] {
            assert!(!valid_branch_name(bad), "{bad}");
        }
        let p = |s: &str| safe_paths(&[s.to_string()]);
        assert!(p("src/a.ts") && !p("../a") && !p("/a") && !p("C:\\a") && !p(""));
        assert!(!safe_paths(&[]));
        assert_eq!(drvfs_to_windows("/mnt/d/proj").as_deref(), Some("D:\\proj"));
        assert_eq!(drvfs_to_windows("/mnt/d").as_deref(), Some("D:\\"));
        assert_eq!(drvfs_to_windows("/mnt/data/x"), None);
    }

    #[test]
    fn picks_the_git_that_reads_the_folder_fastest() {
        let wsl = EnvRef::Wsl { distro: "U".into() };
        let v = invocations(&wsl, "/mnt/c/x", &["status"]);
        assert_eq!((v[0].0.as_str(), v.len()), ("git", 2));
        assert_eq!(invocations(&wsl, "/home/me", &["status"]).len(), 1);
    }

    #[test]
    fn stages_commits_and_switches_in_a_real_repository() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_str().unwrap();
        let env = EnvRef::Local;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.invalid"],
            &["config", "user.name", "t"],
            &["config", "commit.gpgsign", "false"],
        ] {
            assert_eq!(quick(&env, cwd, args, 30).code, 0);
        }
        std::fs::write(dir.path().join("a.txt"), "1\n").unwrap();
        assert_eq!(commit(&env, cwd, "x"), Err("no files ticked".into()));
        stage(&env, cwd, Some(&["a.txt".into()])).unwrap();
        unstage(&env, cwd, None).unwrap();
        stage(&env, cwd, None).unwrap();
        commit(&env, cwd, "first").unwrap();
        create_branch(&env, cwd, "next").unwrap();
        switch(&env, cwd, "main", false).unwrap();
        assert_eq!(push(&env, cwd), Err("no remote configured".into()));
        std::fs::write(dir.path().join("a.txt"), "1\n2\n").unwrap();
        let c = local::changes(cwd).unwrap();
        assert_eq!((c.added, c.files[0].status.as_str()), (1, " M"));
        assert_eq!(local::head_text(cwd, "a.txt").as_deref(), Some("1\n"));
        assert_eq!(local::refs(cwd).unwrap().current.as_deref(), Some("main"));
        let log = local::log(cwd, 5).unwrap();
        assert_eq!(
            local::commit_files(cwd, &log[0].hash).unwrap()[0].status,
            "A"
        );
    }
}
