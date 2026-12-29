//! `src/shared/agents/detect-command.ts`: which interactive agent CLI a typed command starts, if any.

use crate::tokenize::tokenize;
use crate::types::{AgentId, ShellKind};

fn one_shot(agent: AgentId, word: &str) -> bool {
    let list: &[&str] = match agent {
        AgentId::ClaudeCode => &[
            "config",
            "mcp",
            "update",
            "upgrade",
            "doctor",
            "install",
            "setup-token",
            "migrate-installer",
            "plugin",
            "plugins",
        ],
        AgentId::Codex => &[
            "exec",
            "e",
            "login",
            "logout",
            "mcp",
            "mcp-server",
            "app-server",
            "remote-control",
            "completion",
            "apply",
            "a",
            "cloud",
            "features",
            "sandbox",
            "debug",
            "help",
            "proto",
        ],
        AgentId::Antigravity => &[
            "acp",
            "agent",
            "agents",
            "changelog",
            "conversations",
            "help",
            "install",
            "login",
            "logout",
            "mcp",
            "mic-serve",
            "models",
            "plugin",
            "plugins",
            "remote-control",
            "update",
            "usage",
        ],
    };
    list.contains(&word)
}

fn program_of(name: &str) -> Option<AgentId> {
    match name {
        "claude" => Some(AgentId::ClaudeCode),
        "codex" => Some(AgentId::Codex),
        "agy" => Some(AgentId::Antigravity),
        _ => None,
    }
}

/// Splits at unquoted `;`, `&&`, `||`, `|` and newlines. The flag marks a piece whose output is piped away.
fn segments(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut quote = None;
    let mut cur = String::new();
    let push = |cur: &mut String, piped: bool, out: &mut Vec<(String, bool)>| {
        if !cur.trim().is_empty() {
            out.push((cur.clone(), piped));
        }
        cur.clear();
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            cur.push(c);
        } else if c == '\'' || c == '"' {
            quote = Some(c);
            cur.push(c);
        } else if c == '\n' || c == ';' {
            push(&mut cur, false, &mut out);
        } else if (c == '&' || c == '|') && chars.peek() == Some(&c) {
            chars.next();
            push(&mut cur, false, &mut out);
        } else if c == '|' {
            push(&mut cur, true, &mut out);
        } else {
            cur.push(c);
        }
    }
    push(&mut cur, false, &mut out);
    out
}

fn program_name(word: &str) -> String {
    let base = word
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(word)
        .to_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stem) = base.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    base
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn detect_segment(seg: &str, shell: ShellKind) -> Option<AgentId> {
    let words: Vec<String> = tokenize(seg, usize::MAX, shell)
        .tokens
        .into_iter()
        .map(|t| t.value)
        .collect();
    let wrappers = ["command", "exec", "env", "time", "nohup", "builtin"];
    let mut i = 0;
    while i < words.len()
        && (is_assignment(&words[i]) || wrappers.contains(&program_name(&words[i]).as_str()))
    {
        i += 1;
    }
    let first = words.get(i)?;
    let mut args: &[String] = &words[i + 1..];
    let agent = match program_of(&program_name(first)) {
        Some(a) => a,
        None => {
            // package runners: npx / bunx / pnpx <pkg>, pnpm dlx <pkg>, yarn dlx <pkg>, npm exec <pkg>
            let runner = program_name(first);
            let mut r = args;
            let head = r.first().map(String::as_str);
            if (matches!(runner.as_str(), "pnpm" | "yarn") && head == Some("dlx"))
                || (runner == "npm" && head == Some("exec"))
            {
                r = &r[1..];
            } else if !matches!(runner.as_str(), "npx" | "bunx" | "pnpx") {
                return None;
            }
            while r.first().is_some_and(|a| a.starts_with('-') && a != "--") {
                r = &r[1..]; // -y, --yes, --package=...
            }
            if r.first().map(String::as_str) == Some("--") {
                r = &r[1..];
            }
            let mut pkg = r.first()?.as_str();
            // drop a trailing @version
            if let Some(at) = pkg
                .rfind('@')
                .filter(|&at| at > 0 && !pkg[at..].contains('/'))
            {
                pkg = &pkg[..at];
            }
            args = &r[1..];
            match pkg {
                "@anthropic-ai/claude-code" => AgentId::ClaudeCode,
                "@openai/codex" => AgentId::Codex,
                _ => return None,
            }
        }
    };
    let has = |flags: &[&str]| args.iter().any(|a| flags.contains(&a.as_str()));
    if has(&["-v", "-V", "--version", "-h", "--help"])
        || (agent == AgentId::ClaudeCode && has(&["-p", "--print"]))
        || (agent == AgentId::Antigravity && has(&["-p", "--print", "--prompt"]))
    {
        return None;
    }
    let positional = args.iter().find(|a| !a.starts_with('-'));
    if positional.is_some_and(|w| one_shot(agent, w)) {
        return None;
    }
    Some(agent)
}

/// Based on the command text the shell integration reports, never on what is drawn on screen.
pub fn detect_agent_command(text: &str, shell: ShellKind) -> Option<AgentId> {
    segments(text)
        .iter()
        .rev()
        .filter(|(_, piped)| !piped)
        .find_map(|(seg, _)| detect_segment(seg, shell))
}

/// A word that can be typed back into a shell as it is.
pub fn is_alias_name(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

#[derive(Debug, PartialEq, Eq)]
pub struct AgentRun {
    pub agent_id: AgentId,
    /// Set when the agent was reached through a shell alias; the inner name is there when typing it again starts
    /// the same thing.
    pub via_alias: Option<Option<String>>,
}

/// Like `detect_agent_command`, and also sees through aliases.
pub fn detect_agent_run(typed: &str, expanded: Option<&str>, shell: ShellKind) -> Option<AgentRun> {
    if let Some(agent_id) = detect_agent_command(typed, shell) {
        return Some(AgentRun {
            agent_id,
            via_alias: None,
        });
    }
    let expanded = expanded.filter(|e| !e.is_empty())?;
    let agent_id = detect_agent_command(expanded, shell)?;
    let word = typed.split_whitespace().next()?;
    // the first word is the alias only if it is the one command of the line and the shell replaced it
    let named = segments(typed).len() == 1
        && is_alias_name(word)
        && expanded.split_whitespace().next() != Some(word);
    Some(AgentRun {
        agent_id,
        via_alias: Some(named.then(|| word.to_string())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentId::{Antigravity as Agy, ClaudeCode as Claude, Codex};
    use ShellKind::{Bash, Powershell, Pwsh, Zsh};

    #[test]
    fn recognises_invocations() {
        for (cmd, shell, want) in [
            ("claude", Zsh, Claude),
            ("codex resume --last", Pwsh, Codex),
            ("claude \"แก้บั๊กหน้า login\"", Zsh, Claude),
            ("codex --model gpt-5 \"fix it\"", Powershell, Codex),
            ("agy -i \"fix it\"", Zsh, Agy),
            ("/home/me/.local/bin/claude", Bash, Claude),
            ("C:\\Users\\Me\\AppData\\codex.exe", Pwsh, Codex),
            ("& \"C:\\tools\\codex.cmd\"", Pwsh, Codex),
            ("FOO=1 BAR=2 claude", Bash, Claude),
            ("env NODE_ENV=dev codex", Bash, Codex),
            ("cd proj && claude", Bash, Claude),
            ("echo a\ncodex", Bash, Codex),
            ("git pull || claude", Bash, Claude),
            ("npx -y @openai/codex@latest", Bash, Codex),
            (
                "yarn dlx @anthropic-ai/claude-code@1.2.3 --resume",
                Bash,
                Claude,
            ),
            ("npm exec @openai/codex", Bash, Codex),
        ] {
            assert_eq!(detect_agent_command(cmd, shell), Some(want), "{cmd}");
        }
    }

    #[test]
    fn ignores_one_shot_look_alikes_and_piped_output() {
        for cmd in [
            "claude -p \"hi\"",
            "claude --version",
            "claude mcp list",
            "codex exec \"run tests\"",
            "codex login",
            "npx @openai/codex --version",
            "agy --prompt \"hi\"",
            "agy models",
            "claudette",
            "echo claude",
            "echo \"cd x; claude\"",
            "which claude",
            "claude | tee out.txt",
            "npx cowsay hi",
            "",
        ] {
            assert_eq!(detect_agent_command(cmd, Bash), None, "{cmd}");
        }
    }

    #[test]
    fn sees_through_aliases() {
        let work = "CLAUDE_CONFIG_DIR=\"$HOME/.claude-work\" claude";
        let run = |typed: &str, exp: &str| detect_agent_run(typed, Some(exp), Zsh);
        assert_eq!(
            run("claude-work", work),
            Some(AgentRun {
                agent_id: Claude,
                via_alias: Some(Some("claude-work".into()))
            })
        );
        assert_eq!(run("claude", "claude --verbose").unwrap().via_alias, None);
        assert_eq!(run("claude-work -p hi", &format!("{work} -p hi")), None);
        for (typed, exp) in [
            ("cd x && claude-work", format!("cd x && {work}")),
            ("FOO=1 claude-work", format!("FOO=1 {work}")),
            ("./start claude-work", "claude".to_string()),
        ] {
            assert_eq!(run(typed, &exp).unwrap().via_alias, Some(None), "{typed}");
        }
    }
}
