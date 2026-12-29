//! The `fs:`, `git:`, attachment and screen channels.

use crate::core::{answer, args, check, Core};
use crate::files::{self, copy_name, failed, resolve_within, PathStyle, MAX_PDF_BYTES};
use crate::git::{self, sync, GitResult};
use crate::types::{EnvRef, SessionInfo};
use crate::util::b64_encode;
use crate::CoreError;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct FileArgs {
    session_id: String,
    rel: String,
    from: Value,
    to: String,
    to_dir: String,
    dirs: Vec<String>,
    kind: String,
    name: String,
    text: String,
    eol: String,
    bom: bool,
    expect_mtime_ms: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct GitArgs {
    session_id: String,
    paths: Value,
    message: String,
    name: String,
    remote: bool,
    expect_head: Option<String>,
    expect_upstream: Option<String>,
    cwd: Option<Value>,
    rels: Vec<String>,
    limit: u32,
    hash: String,
    rel: String,
    rev: String,
}

fn outcome(r: Result<(), &'static str>) -> Value {
    match r {
        Ok(()) => files::ok(),
        Err(e) => failed(e),
    }
}

/// A tab with a folder.
struct Tab {
    info: SessionInfo,
    cwd: String,
}

impl Tab {
    fn target(&self, rel: &str) -> Option<String> {
        resolve_within(&self.cwd, rel, self.info.env.kind_name())
    }
}

impl Core {
    fn tab(&self, session: &str) -> Option<Tab> {
        let info = self.sessions.get(session)?;
        let cwd = info.cwd.as_ref()?.path().to_string();
        Some(Tab { info, cwd })
    }

    pub(crate) fn files_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        if channel == "fs:pdfAsset" {
            let a: FileArgs = args(payload)?;
            return Ok(self.pdf_asset(&a.kind, &a.name));
        }
        let a: FileArgs = args(payload)?;
        let q = &self.env_query;
        let tab = self.tab(&a.session_id);
        let denied = || Ok(failed("denied"));
        match channel {
            "fs:watch" => {
                let watching = tab.is_some_and(|t| {
                    self.file_watcher
                        .set_dirs(&a.session_id, &t.info.env, &t.cwd, &a.dirs)
                });
                return Ok(json!({ "polling": !watching }));
            }
            "fs:list" => {
                let listed = tab.and_then(|t| q.list_dir(&t.info.env, &t.target(&a.rel)?));
                return Ok(match listed {
                    Some(mut entries) => {
                        entries.sort_by_cached_key(|e| {
                            (
                                !e.is_dir,
                                e.name.to_lowercase(),
                                std::cmp::Reverse(e.name.clone()),
                            )
                        });
                        entries.truncate(600);
                        json!({ "ok": true, "entries": entries })
                    }
                    None => json!({ "ok": false }),
                });
            }
            "fs:move" | "fs:copy" => return self.transfer(channel == "fs:move", &a, tab),
            "fs:reveal" => {
                if let Some(t) = tab {
                    let abs = if a.rel.is_empty() {
                        Some(t.cwd.clone())
                    } else {
                        t.target(&a.rel)
                    };
                    if let Some(abs) = abs {
                        self.reveal(&t, &abs);
                    }
                }
                return Ok(Value::Null);
            }
            _ => {}
        }
        let Some(t) = tab else {
            return match channel {
                "fs:openExternal" => Ok(json!(false)),
                "fs:stat" => Ok(Value::Null),
                _ => denied(),
            };
        };
        let (env, root) = (&t.info.env, t.cwd.as_str());
        let first = if channel == "fs:rename" {
            a.from.as_str().unwrap_or_default()
        } else {
            &a.rel
        };
        let Some(abs) = t.target(first) else {
            return match channel {
                "fs:openExternal" => Ok(json!(false)),
                "fs:stat" => Ok(Value::Null),
                _ => denied(),
            };
        };
        Ok(match channel {
            "fs:read" => q.read_text_file(env, root, &abs),
            "fs:readImage" => q.read_image_file(env, root, &abs),
            "fs:readPdf" => q.read_binary_file(env, root, &abs, MAX_PDF_BYTES),
            "fs:stat" => q.stat_file(env, root, &abs),
            "fs:write" => q.write_text_file(
                env,
                root,
                &abs,
                &a.text,
                a.eol == "crlf",
                a.bom,
                a.expect_mtime_ms.map(|v| v as i64),
            ),
            "fs:create" => outcome(q.create_entry(env, root, &abs, a.kind == "dir")),
            "fs:rename" => match t.target(&a.to) {
                Some(to) => outcome(q.rename_entry(env, root, &abs, &to)),
                None => failed("denied"),
            },
            "fs:delete" => outcome(q.delete_entry(env, root, &abs, self.desktop.as_ref())),
            "fs:openExternal" => {
                let open =
                    files::is_safe_external_open(&abs) && q.can_open_external(env, root, &abs);
                let path = match env {
                    EnvRef::Wsl { distro } => files::unc_of(distro, &abs),
                    _ => abs,
                };
                let opened = open && self.desktop.open(&path);
                if open && !opened {
                    self.logger
                        .warn("openExternal failed", json!({ "path": path }));
                }
                json!(opened)
            }
            _ => return Err(CoreError::Unknown),
        })
    }

    fn reveal(&self, t: &Tab, abs: &str) {
        match &t.info.env {
            // the file manager cannot select an item through the WSL share: open the folder
            EnvRef::Wsl { distro } => {
                let folder = match self.env_query.list_dir(&t.info.env, abs) {
                    Some(_) => abs.to_string(),
                    None => files::POSIX.dirname(abs),
                };
                if !self.desktop.open(&files::unc_of(distro, &folder)) {
                    self.logger.warn("reveal failed", json!({ "path": folder }));
                }
            }
            _ => self.desktop.reveal(abs),
        }
    }

    /// Cut/copy/paste and drag & drop. The answers use paths relative to the tab's folder.
    fn transfer(&self, moving: bool, a: &FileArgs, tab: Option<Tab>) -> Result<Value, CoreError> {
        let from: Vec<String> = args(a.from.clone())?;
        check(from.len() <= 1000, "from")?;
        let to_dir = if a.to_dir.is_empty() { "." } else { &a.to_dir };
        let ready = tab.and_then(|t| {
            let dest = t.target(to_dir)?;
            let sources: Option<Vec<String>> = from.iter().map(|f| t.target(f)).collect();
            Some((t, dest, sources?))
        });
        let Some((t, dest, sources)) = ready else {
            let first = from.first().cloned().unwrap_or_default();
            return Ok(json!({ "ok": false, "results": [{ "from": first, "error": "denied" }] }));
        };
        let (env, root) = (&t.info.env, t.cwd.as_str());
        let lib = PathStyle::of(env.kind_name());
        let mut results = Vec::new();
        let mut all = true;
        for f in sources {
            let name = lib.basename(&f);
            let done = if moving {
                let to = lib.join(&dest, &name);
                if lib.dirname(&f) == dest || f == to {
                    continue; // already there
                }
                // a name already taken there is reported, never replaced
                self.env_query.rename_entry(env, root, &f, &to).map(|()| to)
            } else {
                // a name already taken gets "copy" added, as file managers do
                let mut result = Err("failed");
                for n in 0..100 {
                    let candidate = if n == 0 {
                        name.clone()
                    } else {
                        copy_name(&name, n)
                    };
                    let to = lib.join(&dest, &candidate);
                    match self.env_query.copy_entry(env, root, &f, &to) {
                        Err("exists") => continue,
                        other => {
                            result = other.map(|()| to);
                            break;
                        }
                    }
                }
                result
            };
            let from = lib.relative(root, &f);
            results.push(match done {
                Ok(to) => json!({ "from": from, "to": lib.relative(root, &to) }),
                Err(error) => {
                    all = false;
                    json!({ "from": from, "error": error })
                }
            });
        }
        Ok(json!({ "ok": all, "results": results }))
    }

    /// The fonts and character maps the PDF viewer loads.
    fn pdf_asset(&self, kind: &str, name: &str) -> Value {
        let sub = match kind {
            "cmap" => "cmaps",
            "font" => "standard_fonts",
            "wasm" => "wasm",
            _ => return Value::Null,
        };
        if name.contains("..") || name.contains(['/', '\\']) || name == "." {
            return Value::Null;
        }
        let packaged = self.paths.resources.join("pdfjs").join(sub);
        let dir = if packaged.is_dir() {
            Some(packaged)
        } else {
            // a development build reads them from node_modules
            self.paths
                .resources
                .ancestors()
                .map(|a| a.join("node_modules/pdfjs-dist").join(sub))
                .find(|p| p.is_dir())
        };
        match dir.and_then(|d| std::fs::read(d.join(name)).ok()) {
            Some(bytes) => json!({ "$bytes": b64_encode(&bytes) }),
            None => Value::Null,
        }
    }

    pub(crate) fn attachment_channel(
        &self,
        channel: &str,
        payload: Value,
    ) -> Result<Value, CoreError> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct A {
            session_id: String,
            paths: Vec<String>,
            path: String,
            n: u32,
            agent_session_id: Option<String>,
            request_id: u64,
            text: Option<String>,
        }
        let a: A = args(payload)?;
        let info = self.sessions.get(&a.session_id);
        Ok(match channel {
            "app:attachPaths" => match info {
                Some(i) => json!(self.attachments.for_paths(&i, self.wsl.as_ref(), &a.paths)),
                None => json!([]),
            },
            "agent:pastedImage" => info.map_or(Value::Null, |i| {
                self.attachments
                    .pasted_image(&i, a.agent_session_id.as_deref(), a.n)
            }),
            "app:attachmentImage" => json!(self.attachments.image(&a.path)),
            "app:isHandedOut" => json!(self.attachments.is_handed_out(&a.path)),
            "screen:reply" => {
                self.screens.reply(a.request_id, a.text);
                Value::Null
            }
            _ => return Err(CoreError::Unknown),
        })
    }

    /// The branch labels (and the standing) after a git action.
    fn after_git(&self, session: &str, result: GitResult) -> Value {
        if self.git_sync.repo_of(session).is_some() {
            self.git_sync.invalidate(session, "local");
        } else if let Some(t) = self.tab(session) {
            for other in self.sessions.list() {
                if other.env == t.info.env && other.cwd.as_ref().is_some_and(|c| c.path() == t.cwd)
                {
                    self.sessions.refresh_branch(&other.id);
                }
            }
        }
        git::result_json(result)
    }

    /// Git actions that write go one at a time per worktree, whichever tab asked.
    fn mutate(&self, session: &str, job: impl FnOnce(&Tab) -> Value) -> Value {
        let Some(t) = self.tab(session) else {
            return git::result_json(Err("no folder".into()));
        };
        let repo = self.git_sync.repo_of(session);
        self.git_sync.queue(repo.as_deref(), || job(&t))
    }

    fn branch_preflight(&self, t: &Tab) -> Value {
        let status = git::run(
            &t.info.env,
            &t.cwd,
            &["status", "--porcelain", "--untracked-files=normal"],
            git::Options::default(),
        );
        if status.code != 0 {
            let error = Some(status.stderr).filter(|e| !e.is_empty());
            return json!({ "ok": false, "dirty": false, "error": error.unwrap_or_else(|| "git status failed".into()) });
        }
        json!({ "ok": true, "dirty": !status.stdout.trim().is_empty() })
    }

    pub(crate) fn git_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        let a: GitArgs = args(payload)?;
        let q = &self.env_query;
        let sid = a.session_id.as_str();
        let tab = || self.tab(sid);
        let read = |f: &dyn Fn(&Tab) -> Result<Value, CoreError>| match tab() {
            Some(t) => f(&t),
            None => Ok(Value::Null),
        };
        // 'all' or a list of relative paths
        let paths: Option<Vec<String>> = match channel {
            "git:stage" | "git:unstage" if a.paths != "all" => Some(args(a.paths.clone())?),
            _ => None,
        };
        Ok(match channel {
            "git:changes" => return read(&|t| answer(q.git_changes(&t.info.env, &t.cwd))),
            "git:status" => return read(&|t| answer(q.git_status_all(&t.info.env, &t.cwd))),
            "git:refs" => return read(&|t| answer(q.git_refs(&t.info.env, &t.cwd))),
            "git:log" => {
                check((1..=1000).contains(&a.limit), "limit")?;
                return read(&|t| answer(q.git_log(&t.info.env, &t.cwd, a.limit)));
            }
            "git:commitFiles" => {
                check(a.hash.bytes().all(|b| b.is_ascii_hexdigit()), "hash")?;
                return read(&|t| answer(q.git_commit_files(&t.info.env, &t.cwd, &a.hash)));
            }
            "git:revText" => {
                return read(&|t| {
                    let found = t
                        .target(&a.rel)
                        .and_then(|_| q.git_rev_text(&t.info.env, &t.cwd, &a.rel, &a.rev));
                    answer(found)
                })
            }
            "git:headText" => {
                return read(&|t| {
                    let found = t
                        .target(&a.rel)
                        .and_then(|_| q.git_head_text(&t.info.env, &t.cwd, &a.rel));
                    answer(found)
                })
            }
            "git:branchPreflight" => match tab() {
                Some(t) => self.branch_preflight(&t),
                None => json!({ "ok": false, "dirty": false, "error": "no folder" }),
            },
            "git:stage" => self.mutate(sid, |t| {
                self.after_git(sid, git::stage(&t.info.env, &t.cwd, paths.as_deref()))
            }),
            "git:unstage" => self.mutate(sid, |t| {
                self.after_git(sid, git::unstage(&t.info.env, &t.cwd, paths.as_deref()))
            }),
            "git:commit" => self.mutate(sid, |t| {
                self.after_git(sid, git::commit(&t.info.env, &t.cwd, &a.message))
            }),
            "git:push" => self.mutate(sid, |t| self.after_git(sid, git::push(&t.info.env, &t.cwd))),
            "git:pull" => self.mutate(sid, |t| self.after_git(sid, git::pull(&t.info.env, &t.cwd))),
            "git:createBranch" | "git:switch" => self.mutate(sid, |t| {
                let gate = self.branch_preflight(t);
                if gate["ok"] != true {
                    return json!({ "ok": false, "error": gate["error"] });
                }
                if channel == "git:createBranch" {
                    return self.after_git(sid, git::create_branch(&t.info.env, &t.cwd, &a.name));
                }
                let result = git::switch(&t.info.env, &t.cwd, &a.name, a.remote);
                let switched = result.is_ok();
                let out = self.after_git(sid, result);
                if let Some(repo) = self.git_sync.repo_of(sid) {
                    if switched && self.prefs.bool("gitAutoFetch") {
                        let delay = std::time::Duration::from_secs(2);
                        self.git_sync.schedule_fetch(&repo, false, delay);
                    }
                }
                out
            }),
            "git:fetch" => {
                let Some(t) = tab() else {
                    return Ok(git::result_json(Err("no folder".into())));
                };
                match self.git_sync.repo_of(sid) {
                    None => self.after_git(sid, git::fetch(&t.info.env, &t.cwd)),
                    Some(repo) => {
                        // shares a fetch that is already running
                        let r = self.git_sync.fetch(&repo);
                        self.git_sync.invalidate(sid, "local");
                        git::result_json(r.map(|_| String::new()).map_err(|e| e.1))
                    }
                }
            }
            "git:syncStatus" => json!(self.git_sync.status(sid)),
            "git:syncFetch" => {
                let repo = self
                    .git_sync
                    .repo_of(sid)
                    .or_else(|| self.git_sync.attach(sid));
                sync::result_json(&match repo {
                    Some(repo) => self.git_sync.fetch(&repo),
                    None => Err(("FAILED", "no repository".into())),
                })
            }
            "git:updateSafe" => {
                if self.git_sync.repo_of(sid).is_none() {
                    self.git_sync.attach(sid);
                }
                sync::result_json(&self.git_sync.update_safe(
                    sid,
                    a.expect_head.as_deref(),
                    a.expect_upstream.as_deref(),
                ))
            }
            "git:preWorkCheck" => {
                let cwd = a.cwd.unwrap_or_default();
                let path = cwd["path"].as_str().unwrap_or_default();
                let env = match cwd["env"].as_str() {
                    Some("wsl") => EnvRef::Wsl {
                        distro: cwd["distro"].as_str().unwrap_or_default().into(),
                    },
                    Some("windows") => EnvRef::Windows,
                    Some("local") => EnvRef::Local,
                    _ => return Err(CoreError::Failed("invalid cwd".into())),
                };
                self.git_sync.pre_work(&env, path)
            }
            "git:unsaved" => {
                self.git_sync.report_unsaved(sid, a.rels);
                Value::Null
            }
            _ => return Err(CoreError::Unknown),
        })
    }
}
