//! `src/main/completion/engine.ts`: suggestions for the block editor. Nothing here is ever sent to a shell.

mod providers;
pub mod rank;
mod static_data;

use crate::env_query::DirEntry;
use crate::persistence::history::HistoryEntry;
use crate::tokenize::tokenize;
use crate::types::{env_key_of, EnvRef, SessionInfo, SessionKind, ShellKind, ShellPhase};
use crate::util::now_ms;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    /// UTF-16 range of the line that the text replaces.
    pub replace: [usize; 2],
    pub kind: &'static str,
    pub source: &'static str,
    pub score: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub request_id: i64,
    pub session_id: String,
    pub line: String,
    pub cursor: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub request_id: i64,
    pub items: Vec<CompletionItem>,
    /// The full line to show as grey text after the caret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ghost: Option<String>,
}

pub struct Context {
    pub env: EnvRef,
    pub shell: ShellKind,
    pub cwd: String,
    pub line: String,
    pub cursor: usize,
}

/// What the suggestions are made from.
pub trait CompletionDeps: Send + Sync {
    fn history(&self, env_key: &str, prefix: &str, limit: u32, cwd: &str) -> Vec<HistoryEntry>;
    fn list_dir(&self, env: &EnvRef, dir: &str) -> Vec<DirEntry>;
    fn read_small_text(&self, env: &EnvRef, file: &str, max: u64) -> Option<String>;
    fn git_branches(&self, env: &EnvRef, cwd: &str) -> Vec<String>;
    fn list_executables(&self, env: &EnvRef) -> Vec<String>;
    fn home_dir(&self, env: &EnvRef) -> String;
}

pub struct CompletionEngine {
    deps: Arc<dyn CompletionDeps>,
    branches: Arc<providers::BranchCache>,
    /// The newest request of each session.
    latest: Mutex<HashMap<String, u64>>,
    provider_timeout: Duration,
}

impl CompletionEngine {
    pub fn new(deps: Arc<dyn CompletionDeps>, provider_timeout: Duration) -> Self {
        Self {
            deps,
            branches: Arc::default(),
            latest: Mutex::default(),
            provider_timeout,
        }
    }

    /// `info` is the session the request names, if there is one.
    pub fn query(&self, req: &Request, info: Option<SessionInfo>) -> Response {
        let empty = Response {
            request_id: req.request_id,
            items: Vec::new(),
            ghost: None,
        };
        // for the editor of a shell prompt only; never for agents or running programs
        let Some(info) = info.filter(|i| {
            i.kind == SessionKind::Shell
                && matches!(i.phase, ShellPhase::Prompt | ShellPhase::Editing)
        }) else {
            return empty;
        };
        let Some(cwd) = &info.cwd else { return empty };
        // a newer keystroke supersedes the previous request of this session
        let turn = {
            let mut latest = self.latest.lock().unwrap();
            let turn = latest.entry(req.session_id.clone()).or_default();
            *turn += 1;
            *turn
        };
        let ctx = Arc::new(Context {
            env: info.env.clone(),
            shell: info.shell,
            cwd: cwd.path().into(),
            line: req.line.clone(),
            cursor: req.cursor,
        });
        let tok = Arc::new(tokenize(&req.line, req.cursor, info.shell));

        // Each provider has its own time limit: a slow one (a first scan of a huge PATH) costs only its own
        // suggestions, never those of the providers that already answered.
        let running: Vec<_> = (0..5)
            .map(|which| {
                let (deps, cache) = (self.deps.clone(), self.branches.clone());
                let (ctx, tok) = (ctx.clone(), tok.clone());
                let (answer, rx) = channel();
                std::thread::spawn(move || {
                    let d = deps.as_ref();
                    let out = match which {
                        0 => providers::history(d, &ctx),
                        1 => providers::commands(d, &ctx, &tok),
                        2 => providers::paths(d, &ctx, &tok),
                        3 => providers::git(d, &cache, &ctx, &tok),
                        _ => providers::scripts(d, &ctx, &tok),
                    };
                    let _ = answer.send(out);
                });
                rx
            })
            .collect();
        let deadline = Instant::now() + self.provider_timeout;
        let found: Vec<CompletionItem> = running
            .into_iter()
            .filter_map(|rx| {
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .ok()
            })
            .flatten()
            .collect();
        if self.latest.lock().unwrap().get(&req.session_id) != Some(&turn) {
            return empty;
        }
        let items = rank::rank_items(found, 50);
        let ghost = (req.cursor == req.line.encode_utf16().count())
            .then(|| self.ghost_for(&ctx, &items))
            .flatten();
        Response {
            request_id: req.request_id,
            items,
            ghost,
        }
    }

    /// A command run before wins (best by folder, frequency and recency); otherwise the best suggestion that
    /// really extends what is typed, e.g. `cd Des` -> `cd Desktop/`.
    fn ghost_for(&self, ctx: &Context, items: &[CompletionItem]) -> Option<String> {
        let line = ctx.line.as_str();
        if line.trim().is_empty() {
            return None;
        }
        let length = line.encode_utf16().count();
        let now = now_ms();
        let key = env_key_of(&ctx.env, ctx.shell);
        let mut best: Option<(f64, String)> = None;
        for h in self.deps.history(&key, line, 8, &ctx.cwd) {
            if h.command.encode_utf16().count() <= length || h.command.contains('\n') {
                continue;
            }
            let score = providers::history_score(&h, now);
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, h.command));
            }
        }
        if let Some((_, command)) = best {
            return Some(command);
        }
        items.iter().find_map(|it| {
            if it.kind == "history" || it.replace[1] != length {
                return None;
            }
            let at = byte_of(line, it.replace[0]);
            let typed = &line[at..];
            (!typed.is_empty()
                && it.insert_text.len() > typed.len()
                && it.insert_text.starts_with(typed)
                && !it.insert_text.contains('\n'))
            .then(|| format!("{}{}", &line[..at], it.insert_text))
        })
    }
}

/// The byte position of a UTF-16 position.
fn byte_of(s: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in s.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    s.len()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
