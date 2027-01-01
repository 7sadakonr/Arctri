//! `src/main/completion/providers.ts`.

use super::rank::{match_score, source_weight};
use super::static_data::*;
use super::{CompletionDeps, CompletionItem, Context};
use crate::persistence::history::HistoryEntry;
use crate::tokenize::{quote_for_shell, TokenizedLine};
use crate::types::{env_key_of, EnvRef};
use crate::util::now_ms;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Branches per folder, kept for a moment so typing does not ask again.
#[derive(Default)]
pub struct BranchCache(Mutex<HashMap<String, (Instant, Vec<String>)>>);

fn windows(c: &Context) -> bool {
    matches!(c.env, EnvRef::Windows)
}

fn looks_like_path(v: &str) -> bool {
    let b = v.as_bytes();
    v.contains(['\\', '/'])
        || v.starts_with(['.', '~'])
        || (b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// Node's `path.resolve` for an absolute `base`: `rel` replaces it when absolute, `.` and `..` are folded.
pub fn resolve(base: &str, rel: &str, windows: bool) -> String {
    let sep = if windows { '\\' } else { '/' };
    let split = |c: char| c == '/' || (windows && c == '\\');
    let drive = |p: &str| {
        let b = p.as_bytes();
        windows && b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':'
    };
    let joined = if drive(rel) {
        rel.to_string()
    } else if rel.starts_with(split) {
        // a rooted path keeps the drive of where we are
        let keep = if drive(base) && !rel.starts_with("\\\\") {
            &base[..2]
        } else {
            ""
        };
        format!("{keep}{rel}")
    } else {
        format!("{base}{sep}{rel}")
    };
    let root = if drive(&joined) {
        format!("{}{sep}", &joined[..2])
    } else if windows && (joined.starts_with("\\\\") || joined.starts_with("//")) {
        "\\\\".into()
    } else {
        sep.to_string()
    };
    let rest = &joined[if drive(&joined) { 2 } else { 0 }..];
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(split) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("{root}{}", parts.join(&sep.to_string()))
}

fn item(
    tok: &TokenizedLine,
    kind: &'static str,
    source: &'static str,
    label: impl Into<String>,
    insert: impl Into<String>,
    score: f64,
) -> CompletionItem {
    CompletionItem {
        label: label.into(),
        insert_text: insert.into(),
        replace: [tok.current.start, tok.current.end],
        kind,
        source,
        score: score * source_weight(kind),
        detail: None,
    }
}

/// Recency, frequency, and having been used in this folder: the same for the list and the grey text.
pub fn history_score(r: &HistoryEntry, now: i64) -> f64 {
    let recent = if now - r.last_at < 86_400_000 {
        5.0
    } else {
        0.0
    };
    let here = if r.in_cwd { 8.0 } else { 0.0 };
    (70.0 + r.count.min(10) as f64 * 1.5 + here + recent) * source_weight("history")
}

pub fn history(d: &dyn CompletionDeps, ctx: &Context) -> Vec<CompletionItem> {
    let length = ctx.line.encode_utf16().count();
    if ctx.cursor != length || ctx.line.trim().is_empty() {
        return Vec::new();
    }
    let key = env_key_of(&ctx.env, ctx.shell);
    let now = now_ms();
    d.history(&key, &ctx.line, 8, &ctx.cwd)
        .into_iter()
        .filter(|r| r.command != ctx.line)
        .map(|r| {
            let first = r.command.split('\n').next().unwrap_or_default();
            let more = if r.command.contains('\n') { " …" } else { "" };
            CompletionItem {
                label: format!("{first}{more}"),
                insert_text: r.command.clone(),
                replace: [0, length],
                kind: "history",
                source: "history",
                score: history_score(&r, now),
                detail: (r.count > 1).then(|| format!("×{}", r.count)),
            }
        })
        .collect()
}

fn best_first(mut out: Vec<CompletionItem>, limit: usize) -> Vec<CompletionItem> {
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out.truncate(limit);
    out
}

pub fn commands(d: &dyn CompletionDeps, ctx: &Context, tok: &TokenizedLine) -> Vec<CompletionItem> {
    let v = &tok.current.value;
    if !tok.is_command_position || v.is_empty() || looks_like_path(v) || tok.current.quote.is_some()
    {
        return Vec::new();
    }
    let builtins = if ctx.shell == crate::types::ShellKind::Cmd {
        CMD_BUILTINS
    } else if ctx.shell.is_powershell() {
        POWERSHELL_COMMANDS
    } else {
        BASH_BUILTINS
    };
    let executables = d.list_executables(&ctx.env);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for name in builtins
        .iter()
        .copied()
        .chain(executables.iter().map(String::as_str))
    {
        let key = if windows(ctx) {
            name.to_lowercase()
        } else {
            name.to_string()
        };
        if seen.contains(&key) {
            continue;
        }
        let s = match_score(name, v, windows(ctx));
        if s < 25.0 {
            continue;
        }
        seen.insert(key);
        out.push(item(
            tok,
            "command",
            "commands",
            name,
            format!("{name} "),
            s,
        ));
    }
    best_first(out, 30)
}

pub fn paths(d: &dyn CompletionDeps, ctx: &Context, tok: &TokenizedLine) -> Vec<CompletionItem> {
    let cur = &tok.current;
    let v = cur.value.as_str();
    if tok.is_command_position && !looks_like_path(v) {
        return Vec::new();
    }
    let win = windows(ctx);
    let last = v.rfind(|c| c == '/' || (win && c == '\\'));
    let (dir_part, prefix) = v.split_at(last.map_or(0, |i| i + 1));
    let sep = if win { "\\" } else { "/" };
    let base = if dir_part.is_empty() {
        ctx.cwd.clone()
    } else if let Some(below) = dir_part.strip_prefix('~') {
        let home = d.home_dir(&ctx.env);
        resolve(&home, below.trim_start_matches(['/', '\\']), win)
    } else {
        resolve(&ctx.cwd, dir_part, win)
    };
    let entries = d.list_dir(&ctx.env, &base);
    // `cd` only ever takes a folder, so files would just push the folders out of the list
    let dir_only = tok.index - tok.command_index == 1
        && tok.words.first().is_some_and(|w| {
            ["cd", "pushd", "chdir", "set-location", "sl"].contains(&w.to_lowercase().as_str())
        });
    let mut out = Vec::new();
    for e in entries {
        if e.name.starts_with('.') && !prefix.starts_with('.') {
            continue;
        }
        if dir_only && !e.is_dir {
            continue;
        }
        let s = match_score(&e.name, prefix, win);
        // paths are matched by prefix or word boundary only
        if s == 0.0 || (!prefix.is_empty() && s < 50.0) {
            continue;
        }
        let tail = if e.is_dir { sep } else { "" };
        let full = format!("{dir_part}{}{tail}", e.name);
        let quoted = quote_for_shell(&full, ctx.shell, cur.quote, !e.is_dir);
        let mut insert = match cur.quote {
            Some(q) => format!("{q}{quoted}"),
            None => quoted,
        };
        if tok.is_command_position && ctx.shell.is_powershell() && insert.starts_with('\'') {
            insert = format!("& {insert}");
        }
        let kind = if e.is_dir { "dir" } else { "path" };
        let score = s + if e.is_dir { 2.0 } else { 0.0 };
        out.push(item(
            tok,
            kind,
            "paths",
            format!("{}{tail}", e.name),
            insert,
            score,
        ));
    }
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    out.truncate(40);
    out
}

pub fn git(
    d: &dyn CompletionDeps,
    cache: &BranchCache,
    ctx: &Context,
    tok: &TokenizedLine,
) -> Vec<CompletionItem> {
    let word = |i: usize| tok.words.get(i).map_or("", String::as_str);
    if word(0) != "git" && word(0) != "git.exe" {
        return Vec::new();
    }
    let v = &tok.current.value;
    let at = tok.index - tok.command_index;
    if v.starts_with('-') {
        return Vec::new();
    }
    if at == 1 {
        return GIT_SUBCOMMANDS
            .iter()
            .filter_map(|(name, detail)| {
                let s = match_score(name, v, false);
                (s >= 25.0).then(|| CompletionItem {
                    detail: Some((*detail).into()),
                    ..item(tok, "git-subcommand", "git", *name, format!("{name} "), s)
                })
            })
            .collect();
    }
    if at < 2 || !GIT_BRANCH_COMMANDS.contains(&word(1)) {
        return Vec::new();
    }
    let place = match &ctx.env {
        EnvRef::Wsl { distro } => distro.as_str(),
        _ => "win",
    };
    let key = format!("{place}:{}", ctx.cwd);
    let known = cache
        .0
        .lock()
        .unwrap()
        .get(&key)
        .filter(|hit| hit.0.elapsed() < Duration::from_secs(10))
        .map(|hit| hit.1.clone());
    let branches = known.unwrap_or_else(|| {
        let found = d.git_branches(&ctx.env, &ctx.cwd);
        cache
            .0
            .lock()
            .unwrap()
            .insert(key, (Instant::now(), found.clone()));
        found
    });
    branches
        .iter()
        .filter_map(|b| {
            let s = match_score(b, v, false);
            let insert = quote_for_shell(b, ctx.shell, tok.current.quote, true);
            (s >= 25.0).then(|| item(tok, "git-branch", "git", b, format!("{insert} "), s))
        })
        .collect()
}

pub fn scripts(d: &dyn CompletionDeps, ctx: &Context, tok: &TokenizedLine) -> Vec<CompletionItem> {
    let runner = tok.words.first().map_or("", String::as_str);
    let sub = tok.words.get(1).map_or("", String::as_str);
    if !SCRIPT_RUNNERS.contains(&runner) {
        return Vec::new();
    }
    let at = tok.index - tok.command_index;
    let v = &tok.current.value;
    let mut out = Vec::new();
    if at == 1 {
        let subs = if runner == "npm" {
            NPM_SUBCOMMANDS
        } else {
            PNPM_SUBCOMMANDS
        };
        for s in subs {
            let m = match_score(s, v, false);
            if m >= 25.0 {
                out.push(item(tok, "command", "scripts", *s, format!("{s} "), m));
            }
        }
    }
    let wants_script =
        (at == 2 && (sub == "run" || sub == "run-script")) || (at == 1 && runner != "npm");
    if !wants_script {
        return out;
    }
    let mut dir = ctx.cwd.clone();
    for _ in 0..8 {
        let file = resolve(&dir, "package.json", windows(ctx));
        if let Some(text) = d
            .read_small_text(&ctx.env, &file, 512 * 1024)
            .filter(|t| !t.is_empty())
        {
            let parsed: Value = serde_json::from_str(&text).unwrap_or_default();
            for (name, body) in parsed["scripts"].as_object().into_iter().flatten() {
                let m = match_score(name, v, false);
                if m < 25.0 {
                    continue;
                }
                let insert = quote_for_shell(name, ctx.shell, tok.current.quote, true);
                let body: String = body.as_str().unwrap_or("").chars().take(80).collect();
                out.push(CompletionItem {
                    detail: (!body.is_empty()).then_some(body),
                    ..item(tok, "script", "scripts", name, format!("{insert} "), m)
                });
            }
            break;
        }
        let parent = resolve(&dir, "..", windows(ctx));
        if parent == dir {
            break;
        }
        dir = parent;
    }
    out
}
