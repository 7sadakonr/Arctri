//! What is put on an agent's command line and in its environment: `status/launch.ts`, `status/shell-env.ts` and
//! `spaces/mcp/launch.ts`. The files and variables are exactly the Electron app's.

use crate::shell::launch::Env;
use crate::types::{AgentId, EnvRef, ShellKind};
use serde_json::{json, Map, Value};
use std::path::Path;

/// Hooks are injected only where a POSIX `sh` runs them: macOS, Linux and WSL.
pub fn hooks_supported(env: &EnvRef) -> bool {
    *env != EnvRef::Windows
}

pub fn is_safe_hook_path(p: &str) -> bool {
    !p.is_empty()
        && !p.contains("..")
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/@+=,~ -".contains(c))
}

const CLAUDE_EVENTS: [&str; 15] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Elicitation",
    "ElicitationResult",
    "Notification",
    "Stop",
    "SessionEnd",
    "SubagentStart",
    "SubagentStop",
    "TeammateIdle",
    "TaskCreated",
];

/// A settings file for `claude --settings`: it adds to the person's own settings and never replaces them.
pub fn claude_settings(script: &str) -> String {
    let command = format!("sh '{script}' claude");
    let hooks: Map<String, Value> = CLAUDE_EVENTS
        .iter()
        .map(|e| {
            let entry = json!([{ "hooks": [{ "type": "command", "command": command }] }]);
            (e.to_string(), entry)
        })
        .collect();
    json!({ "hooks": hooks }).to_string()
}

pub fn antigravity_settings(script: &str, keep_main_screen: bool) -> String {
    let mut out = json!({ "title": { "type": "command", "command": format!("sh '{script}' antigravity-title") } });
    if keep_main_screen {
        out["altScreenMode"] = "never".into();
    }
    out.to_string()
}

/// The arguments that make the CLI report its status, and the settings file it needs. `script` and `settings` are
/// paths as the agent sees them.
pub fn status_launch(
    agent: AgentId,
    script: &str,
    settings: &str,
    keep_main_screen: bool,
) -> (Vec<String>, Option<String>) {
    if !is_safe_hook_path(script) || !is_safe_hook_path(settings) {
        return (vec![], None);
    }
    let file_args = || vec!["--settings".to_string(), settings.to_string()];
    match agent {
        AgentId::ClaudeCode => (file_args(), Some(claude_settings(script))),
        AgentId::Codex => (
            vec![
                "-c".into(),
                format!("notify=[\"sh\",\"{script}\",\"codex\"]"),
            ],
            None,
        ),
        AgentId::Antigravity => (
            file_args(),
            Some(antigravity_settings(script, keep_main_screen)),
        ),
    }
}

#[derive(Debug, Default)]
pub struct McpLaunch {
    pub args: Vec<String>,
    /// Claude reads its servers from a file: these are its contents, for the path that was given.
    pub file: Option<String>,
    pub env: Env,
}

fn safe_mcp(url: &str, token: &str) -> bool {
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|r| r.strip_suffix("/mcp"));
    port.is_some_and(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
        && token.len() == 48
        && token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// How an agent CLI is told about Arctri's MCP server. Codex gets the token from the environment, so it never
/// appears in a process listing.
pub fn mcp_launch(agent: AgentId, url: &str, token: &str, file_path: &str) -> McpLaunch {
    if !safe_mcp(url, token) {
        return McpLaunch::default();
    }
    let env: Env = [("ARCTRI_MCP_URL", url), ("ARCTRI_MCP_TOKEN", token)]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let (args, file) = match agent {
        AgentId::ClaudeCode => (
            vec![format!("--mcp-config={file_path}")],
            Some(
                json!({ "mcpServers": { "arctri": { "type": "http", "url": url,
                    "headers": { "Authorization": format!("Bearer {token}") } } } })
                .to_string(),
            ),
        ),
        AgentId::Codex => (
            vec![
                "-c".into(),
                format!("mcp_servers.arctri.url=\"{url}\""),
                "-c".into(),
                "mcp_servers.arctri.bearer_token_env_var=\"ARCTRI_MCP_TOKEN\"".into(),
            ],
            None,
        ),
        AgentId::Antigravity => (vec![], None),
    };
    McpLaunch { args, file, env }
}

/// Writes a file only its owner can read.
pub fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(path)?, contents.as_bytes())
}

pub struct ShellStatusInput<'a> {
    pub env: &'a EnvRef,
    pub shell: ShellKind,
    pub nonce: &'a str,
    pub events_dir: &'a Path,
    pub settings_path: &'a Path,
    pub agy_settings_path: &'a Path,
    pub keep_main_screen: bool,
    pub script: &'a Path,
    /// Arctri's MCP server: url, token and where the Claude config goes.
    pub mcp: Option<(&'a str, &'a str, &'a Path)>,
    /// The plugin with the /arctri:... commands; it needs the `arctri` command, so only local tabs get it.
    pub plugin_dir: Option<&'a Path>,
}

/// The environment that lets `claude`, `codex` and `agy` typed into a bash or zsh tab report their status.
/// `None` where hooks are not offered or a path cannot be used safely.
pub fn shell_status_env(
    i: &ShellStatusInput,
    to_posix: &dyn Fn(&str, &str) -> Option<String>,
) -> Option<Env> {
    if !hooks_supported(i.env) || !matches!(i.shell, ShellKind::Bash | ShellKind::Zsh) {
        return None;
    }
    let convert = |p: &Path| {
        let text = p.to_str()?;
        match i.env {
            EnvRef::Wsl { distro } => to_posix(distro, text),
            _ => Some(text.to_string()),
        }
    };
    let dir = convert(i.events_dir)?;
    let settings = convert(i.settings_path)?;
    let script = convert(i.script)?;
    if !is_safe_hook_path(&script) || !is_safe_hook_path(&settings) {
        return None;
    }
    write_private(i.settings_path, &claude_settings(&script)).ok()?;
    let mut vars: Env = [
        ("ARCTRI_EVENTS_DIR", dir),
        ("ARCTRI_EVENT_TOKEN", i.nonce.to_string()),
        ("ARCTRI_HOOK_SCRIPT", script.clone()),
        ("ARCTRI_CLAUDE_SETTINGS", settings),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    if let Some(agy) = convert(i.agy_settings_path).filter(|p| is_safe_hook_path(p)) {
        let contents = antigravity_settings(&script, i.keep_main_screen);
        write_private(i.agy_settings_path, &contents).ok()?;
        vars.insert("ARCTRI_AGY_SETTINGS".into(), agy);
    }
    if let Some((url, token, file)) = i.mcp {
        if let Some(seen) = convert(file).filter(|p| is_safe_hook_path(p)) {
            if let Some(contents) = mcp_launch(AgentId::ClaudeCode, url, token, &seen).file {
                write_private(file, &contents).ok()?;
                vars.insert("ARCTRI_MCP_CONFIG".into(), seen);
                vars.insert("ARCTRI_MCP_URL".into(), url.into());
                vars.insert("ARCTRI_MCP_TOKEN".into(), token.into());
            }
        }
    }
    if let Some(plugin) = i.plugin_dir.and_then(Path::to_str) {
        if *i.env == EnvRef::Local && is_safe_hook_path(plugin) {
            vars.insert("ARCTRI_PLUGIN_DIR".into(), plugin.into());
        }
    }
    Some(vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_status_and_mcp_without_touching_the_persons_files() {
        let (args, file) = status_launch(AgentId::ClaudeCode, "/r/h.sh", "/u/s.json", false);
        assert_eq!(args, ["--settings", "/u/s.json"]);
        let v: Value = serde_json::from_str(&file.unwrap()).unwrap();
        assert_eq!(
            v["hooks"]["Stop"][0]["hooks"][0]["command"],
            "sh '/r/h.sh' claude"
        );
        let (args, file) = status_launch(AgentId::Codex, "/r/h.sh", "/u/s.json", false);
        assert_eq!(
            (args[1].as_str(), file),
            ("notify=[\"sh\",\"/r/h.sh\",\"codex\"]", None)
        );
        assert!(
            status_launch(AgentId::ClaudeCode, "/r/'x.sh", "/u/s", false)
                .0
                .is_empty()
        );

        let token = "a".repeat(48);
        let url = "http://127.0.0.1:5000/mcp";
        let claude = mcp_launch(AgentId::ClaudeCode, url, &token, "/f.json");
        assert_eq!(claude.args, ["--mcp-config=/f.json"]);
        assert!(claude.file.unwrap().contains(&format!("Bearer {token}")));
        let codex = mcp_launch(AgentId::Codex, url, &token, "/f.json");
        assert!(!codex.args.join(" ").contains(&token) && codex.env.len() == 2);
        assert!(mcp_launch(AgentId::Codex, "http://evil/mcp", &token, "/f")
            .env
            .is_empty());
    }
}
