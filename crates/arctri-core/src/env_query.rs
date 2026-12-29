//! `src/main/env-query/service.ts`: the only way completion and the file panel touch the system, for this machine
//! directly and for a WSL distribution through its helper. No operation runs text taken from the command line.

use crate::desktop::Desktop;
use crate::files::{self, failed, PathStyle, MAX_EDIT_BYTES, MAX_IMAGE_BYTES};
use crate::git::parse::{self, Changes, Commit, CommitFile, FileStatus, Refs};
use crate::git::{drvfs_to_windows, local};
use crate::types::EnvRef;
use crate::util::{b64_encode, home_dir};
use crate::wsl_helper::WslHelper;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

const TTL: Duration = Duration::from_secs(5 * 60);
/// git and PATH scans can take seconds and a helper answers one request at a time, so they get their own.
const SLOW_OPS: [&str; 6] = [
    "cmds", "branches", "branch", "gitstat", "gitall", "headtext",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

/// When they were listed, from which PATH, and their names.
type Executables = (Instant, String, Vec<String>);

#[derive(Default)]
pub struct EnvQuery {
    resources: PathBuf,
    helpers: Mutex<HashMap<String, Arc<WslHelper>>>,
    executables: Mutex<HashMap<String, Executables>>,
    homes: Mutex<HashMap<String, String>>,
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| (d.as_secs_f64() * 1000.0).round() as i64)
}

fn io_error(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::NotFound => "not-found",
        std::io::ErrorKind::AlreadyExists => "exists",
        _ => "failed",
    }
}

/// The helper's `ERR <code>` answers.
fn helper_error(out: &str) -> &'static str {
    match out.get(4..).unwrap_or_default().trim() {
        "exists" => "exists",
        "toolarge" => "too-large",
        "notfound" => "not-found",
        "denied" => "denied",
        _ => "failed",
    }
}

/// `OK <mtimeMs> <size>`.
fn stamp(line: &str) -> (i64, u64) {
    let mut parts = line.split(' ').skip(1);
    let ms = parts
        .next()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let size = parts
        .next()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    (ms, size)
}

/// Whether what `abs` really is lies below what `root` really is (links followed).
fn inside_root(env: &EnvRef, root: &str, abs: &str) -> bool {
    let lib = PathStyle::of(env.kind_name());
    let real = |p: &str| {
        std::fs::canonicalize(p)
            .map(|p| p.to_string_lossy().into_owned())
            .ok()
    };
    let root_real = real(root).unwrap_or_else(|| lib.resolve("", root));
    // a file that does not exist yet is judged by its folder
    let target = real(abs).unwrap_or_else(|| {
        let dir = lib.dirname(abs);
        lib.join(&real(&dir).unwrap_or(dir), &lib.basename(abs))
    });
    lib.is_inside(&root_real, &target)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(std::fs::read_link(from)?, to);
    }
    if !meta.is_dir() {
        return std::fs::copy(from, to).map(drop);
    }
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Branch names read straight from the repository files; git is never spawned.
pub fn branches_of(cwd: &Path) -> Vec<String> {
    let mut dir = cwd.to_path_buf();
    for _ in 0..40 {
        let dot_git = dir.join(".git");
        if let Ok(meta) = std::fs::metadata(&dot_git) {
            let mut git_dir = dot_git.clone();
            if meta.is_file() {
                let text = std::fs::read_to_string(&dot_git).unwrap_or_default();
                let Some(to) = text.lines().find_map(|l| l.strip_prefix("gitdir:")) else {
                    return vec![];
                };
                git_dir = dir.join(to.trim());
            }
            let common = std::fs::read_to_string(git_dir.join("commondir")).unwrap_or_default();
            let refs = if common.trim().is_empty() {
                git_dir
            } else {
                git_dir.join(common.trim())
            };
            let mut out = BTreeSet::new();
            walk_refs(&refs.join("refs/heads"), "", 0, &mut out);
            walk_refs(&refs.join("refs/remotes"), "", 0, &mut out);
            let packed = std::fs::read_to_string(refs.join("packed-refs")).unwrap_or_default();
            for line in packed.lines() {
                let name = line.split_once(' ').map(|(_, r)| r).unwrap_or_default();
                let name = name
                    .strip_prefix("refs/heads/")
                    .or_else(|| name.strip_prefix("refs/remotes/"));
                if let Some(n) = name.filter(|n| !n.ends_with("/HEAD")) {
                    out.insert(n.to_string());
                }
            }
            return out.into_iter().collect();
        }
        if !dir.pop() {
            break;
        }
    }
    vec![]
}

fn walk_refs(dir: &Path, prefix: &str, depth: u8, out: &mut BTreeSet<String>) {
    if depth > 6 {
        return;
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir() {
            walk_refs(&e.path(), &format!("{prefix}{name}/"), depth + 1, out);
        } else if name != "HEAD" {
            out.insert(format!("{prefix}{name}"));
        }
    }
}

fn path_executables(path_env: &str) -> Vec<String> {
    let windows = cfg!(windows);
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into());
    let extensions: Vec<String> = extensions
        .to_lowercase()
        .split(';')
        .map(String::from)
        .collect();
    let mut found = BTreeSet::new();
    for dir in std::env::split_paths(path_env) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if windows {
                if let Some(dot) = name.rfind('.').filter(|&d| d > 0) {
                    if extensions.contains(&name[dot..].to_lowercase()) {
                        found.insert(name[..dot].to_string());
                    }
                }
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // a program is any file with an execute bit
                let runs = std::fs::metadata(e.path())
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
                if runs && !name.starts_with('.') {
                    found.insert(name);
                }
            }
        }
    }
    found.into_iter().collect()
}

impl EnvQuery {
    pub fn new(resources: PathBuf) -> Self {
        Self {
            resources,
            ..Default::default()
        }
    }

    fn helper(&self, distro: &str, slow: bool) -> Arc<WslHelper> {
        let key = format!("{slow}:{distro}");
        let mut helpers = self.helpers.lock().unwrap();
        helpers
            .entry(key)
            .or_insert_with(|| Arc::new(WslHelper::new(distro, slow, &self.resources)))
            .clone()
    }

    /// Asks the helper inside a distribution.
    pub fn ask(&self, distro: &str, op: &str, args: &[&str], timeout: Duration) -> Option<String> {
        self.helper(distro, SLOW_OPS.contains(&op))
            .request(op, args, timeout)
    }

    /// Starts the file helper early so the first listing does not pay for starting WSL.
    pub fn warm(&self, env: &EnvRef) {
        if let EnvRef::Wsl { distro } = env {
            let helper = self.helper(distro, false);
            std::thread::spawn(move || helper.request("ping", &[], secs(8)));
        }
    }

    /// `None` keeps an unreadable directory distinct from an empty one.
    pub fn list_dir(&self, env: &EnvRef, dir: &str) -> Option<Vec<DirEntry>> {
        if let EnvRef::Wsl { distro } = env {
            // a helper that is still starting can miss the first deadline: one more try
            let out = self
                .ask(distro, "lsd", &[dir], secs(4))
                .or_else(|| self.ask(distro, "lsd", &[dir], secs(6)))?;
            let entry = |l: &str| DirEntry {
                name: l.strip_suffix('/').unwrap_or(l).to_string(),
                is_dir: l.ends_with('/'),
            };
            let list = out.strip_prefix("OK\n")?;
            return Some(
                list.split('\n')
                    .filter(|l| !l.is_empty())
                    .map(entry)
                    .collect(),
            );
        }
        let entries = std::fs::read_dir(dir).ok()?;
        let entry = |e: std::fs::DirEntry| {
            let kind = e.file_type().ok();
            let is_dir = kind.is_some_and(|k| {
                k.is_dir()
                    || (k.is_symlink() && std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
            });
            DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir,
            }
        };
        Some(entries.flatten().take(2000).map(entry).collect())
    }

    pub fn read_small_text(&self, env: &EnvRef, file: &str, max: u64) -> Option<String> {
        if let EnvRef::Wsl { distro } = env {
            return self
                .ask(distro, "cat", &[file, &max.to_string()], secs(2))
                .filter(|s| !s.is_empty());
        }
        let meta = std::fs::metadata(file).ok()?;
        (meta.is_file() && meta.len() <= max).then(|| std::fs::read_to_string(file).ok())?
    }

    pub fn git_branches(&self, env: &EnvRef, cwd: &str) -> Vec<String> {
        if let EnvRef::Wsl { distro } = env {
            let out = self.ask(distro, "branches", &[cwd], Duration::from_millis(2500));
            return out
                .unwrap_or_default()
                .split('\n')
                .filter(|b| !b.is_empty() && !b.ends_with("/HEAD"))
                .map(String::from)
                .collect();
        }
        branches_of(Path::new(cwd))
    }

    pub fn git_branch(&self, env: &EnvRef, cwd: &str) -> Option<String> {
        if let EnvRef::Wsl { distro } = env {
            return self
                .ask(distro, "branch", &[cwd], secs(2))
                .filter(|s| !s.is_empty());
        }
        crate::shell::git_branch::git_branch_of(cwd)
    }

    pub fn list_executables(&self, env: &EnvRef) -> Vec<String> {
        let (key, path_env) = match env {
            EnvRef::Wsl { distro } => (distro.clone(), String::new()),
            _ => (
                env.kind_name().to_string(),
                std::env::var("PATH").unwrap_or_default(),
            ),
        };
        if let Some((at, path, names)) = self.executables.lock().unwrap().get(&key) {
            if *path == path_env && at.elapsed() < TTL {
                return names.clone();
            }
        }
        let names = match env {
            EnvRef::Wsl { distro } => self
                .ask(distro, "cmds", &[], secs(6))
                .unwrap_or_default()
                .split('\n')
                .filter(|n| !n.is_empty())
                .map(String::from)
                .collect(),
            _ => path_executables(&path_env),
        };
        if !(names.is_empty() && matches!(env, EnvRef::Wsl { .. })) {
            let entry = (Instant::now(), path_env, names.clone());
            self.executables.lock().unwrap().insert(key, entry);
        }
        names
    }

    pub fn home_dir(&self, env: &EnvRef) -> String {
        let EnvRef::Wsl { distro } = env else {
            return home_dir().to_string_lossy().into_owned();
        };
        if let Some(home) = self.homes.lock().unwrap().get(distro) {
            return home.clone();
        }
        let asked = self
            .ask(distro, "home", &[], secs(3))
            .filter(|s| !s.is_empty());
        let home = asked.unwrap_or_else(|| "/root".into());
        self.homes
            .lock()
            .unwrap()
            .insert(distro.clone(), home.clone());
        home
    }

    // ---- git history and standing -----------------------------------------------------------------------------------

    /// git for Windows for a folder on a Windows drive, else the machine's git or the distribution's helper.
    fn query<T>(
        &self,
        env: &EnvRef,
        cwd: &str,
        direct: impl Fn(&str) -> Option<T>,
        helper: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        match env {
            EnvRef::Wsl { distro } => drvfs_to_windows(cwd)
                .and_then(|win| direct(&win))
                .or_else(|| helper(distro)),
            _ => direct(cwd),
        }
    }

    fn marked(
        &self,
        distro: &str,
        op: &str,
        args: &[&str],
        mark: &str,
        seconds: u64,
    ) -> Option<String> {
        let out = self.ask(distro, op, args, secs(seconds))?;
        out.strip_prefix(mark).map(String::from)
    }

    pub fn git_changes(&self, env: &EnvRef, cwd: &str) -> Option<Changes> {
        self.query(env, cwd, local::changes, |d| {
            parse::parse_helper_git_stat(&self.ask(d, "gitstat", &[cwd], secs(20))?)
        })
    }

    pub fn git_refs(&self, env: &EnvRef, cwd: &str) -> Option<Refs> {
        self.query(env, cwd, local::refs, |d| {
            Some(parse::parse_refs(&self.marked(
                d,
                "refs",
                &[cwd],
                "OK",
                4,
            )?))
        })
    }

    pub fn git_log(&self, env: &EnvRef, cwd: &str, limit: u32) -> Option<Vec<Commit>> {
        self.query(
            env,
            cwd,
            |c| local::log(c, limit),
            |d| {
                let out = self.marked(d, "gitlog", &[cwd, &limit.to_string()], "OK", 6)?;
                Some(parse::parse_log(&out))
            },
        )
    }

    pub fn git_commit_files(&self, env: &EnvRef, cwd: &str, hash: &str) -> Option<Vec<CommitFile>> {
        self.query(
            env,
            cwd,
            |c| local::commit_files(c, hash),
            |d| parse::parse_helper_git_show(&self.ask(d, "gitshow", &[cwd, hash], secs(6))?),
        )
    }

    /// The file as it was at `rev`; `None` when it did not exist there.
    pub fn git_rev_text(&self, env: &EnvRef, cwd: &str, rel: &str, rev: &str) -> Option<String> {
        self.query(
            env,
            cwd,
            |c| local::rev_text(c, rel, rev),
            |d| self.marked(d, "headtext", &[cwd, rel, rev], "OK\n", 4),
        )
    }

    pub fn git_head_text(&self, env: &EnvRef, cwd: &str, rel: &str) -> Option<String> {
        self.query(
            env,
            cwd,
            |c| local::head_text(c, rel),
            |d| self.marked(d, "headtext", &[cwd, rel], "OK\n", 4),
        )
    }

    pub fn git_status_all(&self, env: &EnvRef, cwd: &str) -> Option<Vec<FileStatus>> {
        self.query(env, cwd, local::status_all, |d| {
            Some(parse::parse_status(&self.ask(
                d,
                "gitall",
                &[cwd],
                secs(20),
            )?))
        })
    }

    /// The repository's reading for the watcher, from the helper inside the distribution.
    pub fn git_signature(&self, env: &EnvRef, cwd: &str) -> Option<String> {
        let EnvRef::Wsl { distro } = env else {
            return None;
        };
        self.marked(distro, "gitsig", &[cwd], "OK\n", 5)
    }

    // ---- the file panel and editor ----------------------------------------------------------------------------------

    fn read(
        &self,
        env: &EnvRef,
        root: &str,
        abs: &str,
        max: u64,
        seconds: u64,
    ) -> Result<(Vec<u8>, i64, u64), &'static str> {
        if let EnvRef::Wsl { distro } = env {
            let args = [abs, &max.to_string(), &format!("{root}|")];
            let out = self
                .ask(distro, "readfile", &args, secs(seconds))
                .ok_or("failed")?;
            if out.starts_with("ERR") {
                return Err(helper_error(&out));
            }
            let (head, body) = out.split_once('\n').ok_or("failed")?;
            let (ms, size) = stamp(head);
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(body.trim())
                .map_err(|_| "failed")?;
            return Ok((bytes, ms, size));
        }
        if !inside_root(env, root, abs) {
            return Err("denied");
        }
        let meta = std::fs::metadata(abs).map_err(|e| io_error(&e))?;
        if !meta.is_file() {
            return Err("not-found");
        }
        if meta.len() > max {
            return Err("too-large");
        }
        let bytes = std::fs::read(abs).map_err(|e| io_error(&e))?;
        Ok((bytes, mtime_ms(&meta), meta.len()))
    }

    pub fn read_text_file(&self, env: &EnvRef, root: &str, abs: &str) -> Value {
        match self.read(env, root, abs, MAX_EDIT_BYTES, 15) {
            Err(e) => failed(e),
            Ok((bytes, ms, size)) => match files::decode_file(&bytes) {
                None => failed("binary"),
                Some(d) => {
                    json!({ "ok": true, "text": d.text, "eol": if d.crlf { "crlf" } else { "lf" }, "bom": d.bom, "mtimeMs": ms, "size": size })
                }
            },
        }
    }

    pub fn read_image_file(&self, env: &EnvRef, root: &str, abs: &str) -> Value {
        match self.read(env, root, abs, MAX_IMAGE_BYTES, 30) {
            Err(e) => failed(e),
            Ok((bytes, ms, size)) => {
                json!({ "ok": true, "base64": b64_encode(&bytes), "mtimeMs": ms, "size": size })
            }
        }
    }

    pub fn read_binary_file(&self, env: &EnvRef, root: &str, abs: &str, max: u64) -> Value {
        match self.read(env, root, abs, max, 30) {
            Err(e) => failed(e),
            Ok((bytes, ms, size)) => {
                json!({ "ok": true, "data": { "$bytes": b64_encode(&bytes) }, "mtimeMs": ms, "size": size })
            }
        }
    }

    pub fn can_open_external(&self, env: &EnvRef, root: &str, abs: &str) -> bool {
        match env {
            EnvRef::Wsl { .. } => {
                !self.stat_file(env, root, abs).is_null() && self.list_dir(env, abs).is_none()
            }
            _ => inside_root(env, root, abs) && Path::new(abs).is_file(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn write_text_file(
        &self,
        env: &EnvRef,
        root: &str,
        abs: &str,
        text: &str,
        crlf: bool,
        bom: bool,
        expect_ms: Option<i64>,
    ) -> Value {
        let bytes = files::encode_file(text, crlf, bom);
        if bytes.len() as u64 > MAX_EDIT_BYTES {
            return failed("failed");
        }
        let conflict = |ms: i64| json!({ "ok": false, "error": "conflict", "mtimeMs": ms });
        if let EnvRef::Wsl { distro } = env {
            let expect = expect_ms.map(|v| v.to_string()).unwrap_or_default();
            let (data, guard) = (b64_encode(&bytes), format!("{root}|{expect}"));
            let Some(out) = self.ask(distro, "writefile", &[abs, &data, &guard], secs(20)) else {
                return failed("failed");
            };
            let ms = |s: &str| s.trim().parse().unwrap_or(0);
            return if out.starts_with("OK") {
                json!({ "ok": true, "mtimeMs": ms(out.get(3..).unwrap_or_default()) })
            } else if out.starts_with("CONFLICT") {
                conflict(ms(out.get(9..).unwrap_or_default()))
            } else {
                failed(if out.contains("denied") {
                    "denied"
                } else {
                    "failed"
                })
            };
        }
        if !inside_root(env, root, abs) {
            return failed("denied");
        }
        let current = std::fs::metadata(abs).ok();
        if let (Some(meta), Some(expect)) = (&current, expect_ms) {
            if mtime_ms(meta) != expect {
                return conflict(mtime_ms(meta));
            }
        }
        // written beside and renamed over, keeping the file's permissions (and the link's target)
        let real = std::fs::canonicalize(abs).unwrap_or_else(|_| PathBuf::from(abs));
        let tmp = format!("{}.arctri-tmp", real.display());
        let written = std::fs::write(&tmp, &bytes)
            .and_then(|_| match &current {
                Some(meta) => std::fs::set_permissions(&tmp, meta.permissions()),
                None => Ok(()),
            })
            .and_then(|_| std::fs::rename(&tmp, &real))
            .and_then(|_| std::fs::metadata(&real));
        match written {
            Ok(meta) => json!({ "ok": true, "mtimeMs": mtime_ms(&meta) }),
            Err(_) => {
                let _ = std::fs::remove_file(&tmp);
                failed("failed")
            }
        }
    }

    /// `{mtimeMs, size}`, or null.
    pub fn stat_file(&self, env: &EnvRef, root: &str, abs: &str) -> Value {
        let found = if let EnvRef::Wsl { distro } = env {
            let guard = format!("{root}|");
            self.ask(distro, "statfile", &[abs, "", &guard], secs(3))
                .filter(|o| o.starts_with("OK"))
                .map(|o| stamp(&o))
        } else {
            inside_root(env, root, abs)
                .then(|| std::fs::metadata(abs).ok())
                .flatten()
                .map(|m| (mtime_ms(&m), m.len()))
        };
        match found {
            Some((ms, size)) => json!({ "mtimeMs": ms, "size": size }),
            None => Value::Null,
        }
    }

    fn helper_op(&self, distro: &str, op: &str, args: [&str; 3]) -> Result<(), &'static str> {
        let out = self.ask(distro, op, &args, secs(15)).ok_or("failed")?;
        if out.starts_with("OK") {
            Ok(())
        } else {
            Err(helper_error(&out))
        }
    }

    pub fn create_entry(
        &self,
        env: &EnvRef,
        root: &str,
        abs: &str,
        dir: bool,
    ) -> Result<(), &'static str> {
        if let EnvRef::Wsl { distro } = env {
            let op = if dir { "mkdir" } else { "mkfile" };
            return self.helper_op(distro, op, [abs, "", &format!("{root}|")]);
        }
        if !inside_root(env, root, abs) {
            return Err("denied");
        }
        let made = if dir {
            std::fs::create_dir(abs)
        } else {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(abs)
                .map(drop)
        };
        made.map_err(|e| io_error(&e))
    }

    pub fn rename_entry(
        &self,
        env: &EnvRef,
        root: &str,
        from: &str,
        to: &str,
    ) -> Result<(), &'static str> {
        if let EnvRef::Wsl { distro } = env {
            return self.helper_op(distro, "mv", [from, to, &format!("{root}|")]);
        }
        if !inside_root(env, root, from) || !inside_root(env, root, to) {
            return Err("denied");
        }
        // renaming "a.txt" to "A.txt" names the same file on a case-insensitive disk: that is allowed
        if from.to_lowercase() != to.to_lowercase() && std::fs::symlink_metadata(to).is_ok() {
            return Err("exists");
        }
        std::fs::rename(from, to).map_err(|e| io_error(&e))
    }

    pub fn copy_entry(
        &self,
        env: &EnvRef,
        root: &str,
        from: &str,
        to: &str,
    ) -> Result<(), &'static str> {
        if let EnvRef::Wsl { distro } = env {
            return self.helper_op(distro, "cp", [from, to, &format!("{root}|")]);
        }
        let lib = PathStyle::of(env.kind_name());
        if !inside_root(env, root, from) || !inside_root(env, root, to) || lib.is_inside(from, to) {
            return Err("denied");
        }
        // onto itself is a taken name like any other: pasting beside the original gets "copy" added
        if from == to {
            return Err("exists");
        }
        std::fs::symlink_metadata(from).map_err(|_| "not-found")?;
        // a folder would be merged into an existing one, so the name is checked first
        if std::fs::symlink_metadata(to).is_ok() {
            return Err("exists");
        }
        copy_tree(Path::new(from), Path::new(to)).map_err(|e| io_error(&e))
    }

    /// This machine has a trash; a WSL folder has none, so there it is removed for good.
    pub fn delete_entry(
        &self,
        env: &EnvRef,
        root: &str,
        abs: &str,
        desktop: &dyn Desktop,
    ) -> Result<(), &'static str> {
        if let EnvRef::Wsl { distro } = env {
            return self.helper_op(distro, "rm", [abs, "", &format!("{root}|")]);
        }
        if !inside_root(env, root, abs) {
            return Err("denied");
        }
        std::fs::symlink_metadata(abs).map_err(|_| "not-found")?;
        if desktop.trash(Path::new(abs)) {
            Ok(())
        } else {
            Err("failed")
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct Remove;
    impl Desktop for Remove {
        fn open(&self, _: &str) -> bool {
            false
        }
        fn reveal(&self, _: &str) {}
        fn trash(&self, path: &Path) -> bool {
            std::fs::remove_dir_all(path)
                .or_else(|_| std::fs::remove_file(path))
                .is_ok()
        }
    }

    #[test]
    fn reads_writes_and_stays_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "s").unwrap();
        let root = dir.path().to_str().unwrap();
        let at = |n: &str| format!("{root}/{n}");
        std::os::unix::fs::symlink(outside.path(), at("link")).unwrap();
        let q = EnvQuery::default();
        let e = EnvRef::Local;

        assert_eq!(
            q.read_text_file(&e, root, &at("link/secret"))["error"],
            "denied"
        );
        assert_eq!(
            q.write_text_file(&e, root, &at("link/new"), "x", false, false, None)["error"],
            "denied"
        );
        let saved = q.write_text_file(&e, root, &at("a.txt"), "1\n2\n", true, false, None);
        assert_eq!(saved["ok"], true);
        let read = q.read_text_file(&e, root, &at("a.txt"));
        assert_eq!(
            (read["text"].as_str(), read["eol"].as_str()),
            (Some("1\n2\n"), Some("crlf"))
        );
        let stale = q.write_text_file(&e, root, &at("a.txt"), "x", false, false, Some(1));
        assert_eq!(stale["error"], "conflict");
        assert_eq!(q.stat_file(&e, root, &at("a.txt"))["size"], 6);

        assert_eq!(q.create_entry(&e, root, &at("d"), true), Ok(()));
        assert_eq!(q.create_entry(&e, root, &at("a.txt"), false), Err("exists"));
        assert_eq!(q.copy_entry(&e, root, &at("a.txt"), &at("d/b.txt")), Ok(()));
        assert_eq!(
            q.copy_entry(&e, root, &at("d"), &at("d/inside")),
            Err("denied")
        );
        assert_eq!(
            q.rename_entry(&e, root, &at("d/b.txt"), &at("a.txt")),
            Err("exists")
        );
        assert_eq!(q.delete_entry(&e, root, &at("d"), &Remove), Ok(()));
        assert_eq!(
            q.delete_entry(&e, root, &at("gone"), &Remove),
            Err("not-found")
        );
        assert_eq!(q.delete_entry(&e, root, root, &Remove), Err("denied"));
        let names = q.list_dir(&e, root).unwrap();
        assert!(names.iter().any(|n| n.name == "link" && n.is_dir));
        assert!(q.list_dir(&e, &at("nope")).is_none());
    }

    #[test]
    fn reads_branches_from_the_repository_files() {
        let dir = tempfile::tempdir().unwrap();
        let git = dir.path().join(".git");
        std::fs::create_dir_all(git.join("refs/heads/feat")).unwrap();
        std::fs::write(git.join("refs/heads/feat/x"), "a").unwrap();
        std::fs::write(
            git.join("packed-refs"),
            format!(
                "{} refs/heads/main\n{} refs/remotes/origin/HEAD\n",
                "a".repeat(40),
                "b".repeat(40)
            ),
        )
        .unwrap();
        assert_eq!(branches_of(&dir.path().join("sub")), ["feat/x", "main"]);
    }
}
