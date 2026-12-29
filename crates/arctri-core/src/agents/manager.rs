//! `adapters.ts`, `detect.ts` and `agent-manager.ts`. Only what the installed CLI proves through `--help` becomes a
//! control; nothing here reads an agent's screen.

use super::launch::{hooks_supported, mcp_launch, status_launch, write_private};
use crate::proc;
use crate::session::AgentLaunch;
use crate::shell::launch::{self, Env, LaunchPlan};
use crate::shell::local::{local_cwd, user_shell};
use crate::types::*;
use crate::wsl::{DistroState, Wsl};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const AGENTS: [AgentId; 3] = [AgentId::ClaudeCode, AgentId::Codex, AgentId::Antigravity];

pub fn display_name(a: AgentId) -> &'static str {
    match a {
        AgentId::ClaudeCode => "Claude Code",
        AgentId::Codex => "Codex",
        AgentId::Antigravity => "Antigravity",
    }
}

pub fn command_name(a: AgentId) -> &'static str {
    match a {
        AgentId::ClaudeCode => "claude",
        AgentId::Codex => "codex",
        AgentId::Antigravity => "agy",
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Capabilities {
    pub resume_last: bool,
    pub resume_picker: bool,
    pub model: bool,
    pub permission_mode: bool,
    pub no_alt_screen: Option<bool>,
    pub permission_modes: Vec<&'static str>,
    pub hooks: bool,
}

fn has(help: &str, flag: &str) -> bool {
    help.match_indices(flag).any(|(i, _)| {
        let before = help[..i].chars().next_back();
        let after = help[i + flag.len()..].chars().next();
        before.is_none_or(|c| c.is_whitespace() || c == ',' || c == '[')
            && after.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'))
    })
}

pub fn capabilities(agent: AgentId, help: &str) -> Capabilities {
    let modes = |flag: &str, all: [&'static str; 3]| -> Vec<&'static str> {
        if has(help, flag) {
            all.into_iter().filter(|m| help.contains(m)).collect()
        } else {
            vec![]
        }
    };
    match agent {
        AgentId::ClaudeCode => Capabilities {
            resume_last: has(help, "--continue"),
            resume_picker: has(help, "--resume"),
            model: has(help, "--model"),
            permission_mode: has(help, "--permission-mode"),
            no_alt_screen: None,
            permission_modes: modes("--permission-mode", ["manual", "acceptEdits", "plan"]),
            hooks: has(help, "--settings"),
        },
        AgentId::Codex => {
            static RESUME: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"(?m)^\s*resume\b").unwrap());
            Capabilities {
                resume_last: RESUME.is_match(help),
                resume_picker: RESUME.is_match(help),
                model: has(help, "--model"),
                permission_mode: has(help, "--ask-for-approval"),
                no_alt_screen: Some(has(help, "--no-alt-screen")),
                permission_modes: modes(
                    "--ask-for-approval",
                    ["untrusted", "on-request", "on-failure"],
                ),
                hooks: has(help, "--config"),
            }
        }
        AgentId::Antigravity => Capabilities {
            resume_last: has(help, "--continue"),
            resume_picker: has(help, "--resume"),
            model: has(help, "--model"),
            permission_mode: has(help, "--mode"),
            no_alt_screen: Some(has(help, "--settings")),
            permission_modes: modes("--mode", ["plan", "accept-edits", "auto"]),
            hooks: has(help, "--settings"),
        },
    }
}

fn native_commands(agent: AgentId) -> Value {
    let names: [&str; 4] = match agent {
        AgentId::Codex => ["/model", "/approvals", "/status", "/new"],
        _ => ["/model", "/compact", "/clear", "/help"],
    };
    const HINT: &str = "It only works while the CLI is waiting for input.";
    names
        .iter()
        .map(|n| json!({ "label": n, "text": n, "hint": HINT }))
        .collect()
}

impl Capabilities {
    pub fn to_json(&self, agent: AgentId) -> Value {
        let mut flags = Map::new();
        flags.insert("model".into(), self.model.into());
        flags.insert("permissionMode".into(), self.permission_mode.into());
        flags.insert("extraArgs".into(), true.into());
        if let Some(v) = self.no_alt_screen {
            flags.insert("noAltScreen".into(), v.into());
        }
        json!({
            "resumeLast": self.resume_last, "resumePicker": self.resume_picker, "launchFlags": flags,
            "permissionModes": self.permission_modes,
            "structuredStatus": if self.hooks { "hooks" } else { "none" },
            "nativeCommands": native_commands(agent),
        })
    }
}

fn safe_value(v: &str) -> bool {
    static SAFE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:/@+-]{0,99}$").unwrap());
    SAFE.is_match(v)
}

/// Flags that switch permission or approval checks off. Arctri never sets them itself.
pub fn is_unsafe_args(args: &[String]) -> bool {
    const FLAGS: [&str; 4] = [
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
        "--dangerously-bypass-approvals-and-sandbox",
        "--yolo",
    ];
    args.iter().any(|a| {
        FLAGS.contains(&a.split('=').next().unwrap_or(a))
            || a.contains("bypassPermissions")
            || a.contains("danger-full-access")
    })
}

pub fn build_args(agent: AgentId, caps: &Capabilities, o: &LaunchOptions) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let resume = o.resume.as_deref();
    let last = resume == Some("last") && caps.resume_last;
    let picker = resume == Some("picker") && caps.resume_picker;
    if agent != AgentId::Codex {
        if last {
            args.push("--continue".into());
        } else if picker {
            args.push("--resume".into());
        }
    }
    if let Some(m) = o.model.as_ref().filter(|m| caps.model && safe_value(m)) {
        args.extend(["--model".into(), m.clone()]);
    }
    if let Some(m) = o
        .permission_mode
        .as_ref()
        .filter(|m| caps.permission_modes.contains(&m.as_str()))
    {
        let flag = match agent {
            AgentId::ClaudeCode => "--permission-mode",
            AgentId::Codex => "--ask-for-approval",
            AgentId::Antigravity => "--mode",
        };
        args.extend([flag.into(), m.clone()]);
    }
    args.extend(o.extra_args.iter().flatten().cloned());
    // flags come before the subcommand: `codex [flags] resume --last`
    if agent == AgentId::Codex {
        if last {
            args.extend(["resume".into(), "--last".into()]);
        } else if picker {
            args.push("resume".into());
        }
    }
    args
}

fn normal_buffer_args(agent: AgentId, caps: &Capabilities) -> Vec<String> {
    match (agent, caps.no_alt_screen) {
        (AgentId::Codex, Some(true)) => vec!["--no-alt-screen".into()],
        (AgentId::Antigravity, Some(true)) => {
            vec!["--settings".into(), "{\"altScreenMode\":\"never\"}".into()]
        }
        _ => vec![],
    }
}

pub fn parse_version(out: &str) -> Option<String> {
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d+\.\d+\.\d+(?:[-+.][0-9A-Za-z_.]+)?").unwrap());
    VERSION.find(out).map(|m| m.as_str().to_string())
}

fn is_cmd_shim(path: &str) -> bool {
    let p = path.to_lowercase();
    p.ends_with(".cmd") || p.ends_with(".bat")
}

fn executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// A native .exe wins over an npm .cmd shim.
fn find_on_windows_path(command: &str, path_env: &str, custom: Option<&str>) -> Option<String> {
    if let Some(o) = custom {
        return Path::new(o).is_file().then(|| o.to_string());
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(path_env).collect();
    [".exe", ".com", ".cmd", ".bat"].iter().find_map(|ext| {
        dirs.iter()
            .map(|d| d.join(format!("{command}{ext}")))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    })
}

struct Output {
    code: i32,
    out: String,
}

fn run(program: &str, args: &[&str], env: &Env, seconds: u64) -> Output {
    let mut cmd = proc::command(program);
    cmd.args(args).env_clear().envs(env);
    let r = proc::run(cmd, None, Duration::from_secs(seconds));
    Output {
        code: r.code,
        out: format!("{}\n{}", r.text(), String::from_utf8_lossy(&r.stderr)),
    }
}

fn last_absolute_line(out: &str) -> Option<String> {
    out.lines()
        .map(str::trim)
        .rfind(|l| l.starts_with('/'))
        .map(String::from)
}

#[derive(Debug, Clone, Default)]
struct Detected {
    path: Option<String>,
    version: Option<String>,
    source: &'static str,
    capabilities: Option<Capabilities>,
    stopped: bool,
}

/// What the session manager knows about the tab before its process exists.
pub struct LaunchContext<'a> {
    pub id: &'a str,
    pub nonce: &'a str,
    pub events_dir: &'a Path,
    pub settings_path: &'a Path,
    /// Where the MCP server listens and the token this session presents.
    pub mcp: Option<(String, String)>,
}

/// The preferences a launch depends on.
pub struct Settings {
    pub overrides: BTreeMap<String, String>,
    pub keep_main_screen: bool,
    /// The plugin is loaded per run (`--plugin-dir`); false when the person turned it off.
    pub load_plugin: bool,
}

pub struct Launched {
    pub launch: AgentLaunch,
    /// Why the tab's status will stay unknown; `None` when the agent reports it.
    pub no_hooks: Option<&'static str>,
}

pub struct AgentManager {
    wsl: Arc<dyn Wsl>,
    resources: PathBuf,
    /// Where `claude` etc. are also looked for, and the PATH they get.
    env: Env,
    shell: String,
    cache: Mutex<(HashMap<String, Detected>, Option<Instant>)>,
}

fn override_key(a: AgentId, env: &EnvRef) -> String {
    format!("{}:{}", a.as_str(), env_setting_key(env))
}

impl AgentManager {
    pub fn new(wsl: Arc<dyn Wsl>, resources: PathBuf, env: Env) -> Self {
        Self {
            wsl,
            resources,
            env,
            shell: user_shell(),
            cache: Mutex::default(),
        }
    }

    /// Replaces the login shell (tests).
    pub fn with_shell(mut self, shell: impl Into<String>) -> Self {
        self.shell = shell.into();
        self
    }

    /// Where a command is on this machine (macOS and Linux; Windows tabs have no `arctri` command).
    pub(crate) fn find_command(&self, command: &str, custom: Option<&str>) -> Option<String> {
        if cfg!(windows) {
            return None;
        }
        self.find_local(command, custom).map(|found| found.0)
    }

    /// Runs a command of an agent the way the agent is launched (a login shell, so `node` is found).
    pub(crate) fn run_in_login_shell(&self, path: &str, args: &[&str], seconds: u64) -> i32 {
        let mut all = vec!["-lic", "exec \"$0\" \"$@\"", path];
        all.extend(args);
        run(&self.shell, &all, &self.env, seconds).code
    }

    fn well_known_dirs(&self) -> Vec<PathBuf> {
        let home = self.env.get("HOME").map(PathBuf::from).unwrap_or_default();
        let mut dirs: Vec<PathBuf> = [".local/bin", ".claude/local", ".bun/bin", ".npm-global/bin"]
            .iter()
            .map(|d| home.join(d))
            .collect();
        dirs.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
        dirs
    }

    /// An app started from Finder has a minimal PATH, so the usual install folders are looked at too, and last
    /// the login shell is asked, because tools from nvm are set up in its startup files.
    fn find_local(&self, command: &str, custom: Option<&str>) -> Option<(String, &'static str)> {
        if let Some(o) = custom {
            return executable(Path::new(o)).then(|| (o.to_string(), "path"));
        }
        let path_env = self.env.get("PATH").cloned().unwrap_or_default();
        let found = std::env::split_paths(&path_env)
            .chain(self.well_known_dirs())
            .map(|d| d.join(command))
            .find(|p| executable(p));
        if let Some(p) = found {
            return Some((p.to_string_lossy().into_owned(), "path"));
        }
        let r = run(
            &self.shell,
            &["-lic", "command -v \"$0\"", command],
            &self.env,
            15,
        );
        let line = last_absolute_line(&r.out)?;
        (r.code == 0 && executable(Path::new(&line))).then_some((line, "login-shell"))
    }

    /// A login shell first, then an interactive one: nvm and ~/.local/bin are often set up in ~/.bashrc only.
    fn find_in_wsl(
        &self,
        distro: &str,
        command: &str,
        custom: Option<&str>,
    ) -> Option<(String, &'static str)> {
        if let Some(o) = custom {
            let argv = ["sh", "-c", "test -x \"$1\" && printf %s \"$1\"", "sh", o];
            let (code, out) = self.wsl.exec(distro, &argv, Duration::from_secs(8));
            return (code == 0 && !out.trim().is_empty()).then(|| (o.to_string(), "path"));
        }
        [("-lc", "path"), ("-lic", "login-shell")]
            .iter()
            .find_map(|(flags, source)| {
                let argv = ["bash", flags, "command -v \"$0\"", command];
                let (code, out) = self.wsl.exec(distro, &argv, Duration::from_secs(15));
                (code == 0).then(|| Some((last_absolute_line(&out)?, *source)))?
            })
    }

    fn probe(&self, a: AgentId, env: &EnvRef, settings: &Settings) -> Detected {
        let key = override_key(a, env);
        let custom = settings
            .overrides
            .get(&key)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let command = command_name(a);
        let found = match env {
            EnvRef::Local => self.find_local(command, custom),
            EnvRef::Windows => {
                let path_env = self.env.get("PATH").or_else(|| self.env.get("Path"));
                find_on_windows_path(command, path_env.map_or("", String::as_str), custom)
                    .map(|p| (p, "path"))
            }
            EnvRef::Wsl { distro } => self.find_in_wsl(distro, command, custom),
        };
        let Some((path, source)) = found else {
            return Detected::default();
        };
        let ask = |flag: &str, seconds: u64| match env {
            // through a login shell, the way it will be launched, so `node` is found
            EnvRef::Local => {
                let args = ["-lic", "exec \"$0\" \"$@\"", &path, flag];
                run(&self.shell, &args, &self.env, seconds).out
            }
            EnvRef::Windows if is_cmd_shim(&path) => {
                let comspec = self.env.get("ComSpec").cloned();
                let comspec = comspec.unwrap_or_else(|| "C:\\Windows\\System32\\cmd.exe".into());
                run(&comspec, &["/d", "/c", &path, flag], &self.env, seconds).out
            }
            EnvRef::Windows => run(&path, &[flag], &self.env, seconds).out,
            EnvRef::Wsl { distro } => {
                let argv = ["bash", "-lic", "exec \"$0\" \"$@\"", &path, flag];
                self.wsl.exec(distro, &argv, Duration::from_secs(seconds)).1
            }
        };
        let (version, help) = std::thread::scope(|s| {
            let v = s.spawn(|| ask("--version", 15));
            let h = s.spawn(|| ask("--help", 20));
            (v.join().unwrap_or_default(), h.join().unwrap_or_default())
        });
        Detected {
            path: Some(path),
            version: parse_version(&version),
            source: if custom.is_some() {
                "user-configured"
            } else {
                source
            },
            capabilities: Some(capabilities(a, &help)),
            stopped: false,
        }
    }

    /// `agents:detect`.
    pub fn detect(&self, refresh: bool, settings: &Settings) -> Value {
        let distros = if cfg!(windows) {
            self.wsl.list().1
        } else {
            vec![]
        };
        let envs: Vec<EnvRef> = if cfg!(windows) {
            std::iter::once(EnvRef::Windows)
                .chain(distros.iter().map(|d| EnvRef::Wsl {
                    distro: d.name.clone(),
                }))
                .collect()
        } else {
            vec![EnvRef::Local]
        };
        let todo: Vec<(AgentId, EnvRef)> = {
            let cache = self.cache.lock().unwrap();
            let stale = cache
                .1
                .is_none_or(|at| at.elapsed() > Duration::from_secs(60));
            AGENTS
                .iter()
                .flat_map(|&a| envs.iter().map(move |e| (a, e.clone())))
                .filter(|(a, e)| refresh || stale || !cache.0.contains_key(&override_key(*a, e)))
                .collect()
        };
        // a distribution that is not running is not started just to look for agents
        let running = |env: &EnvRef| match env {
            EnvRef::Wsl { distro } => distros
                .iter()
                .any(|d| d.name == *distro && d.state == DistroState::Running),
            _ => true,
        };
        let found: Vec<(String, Detected)> = std::thread::scope(|s| {
            let threads: Vec<_> = todo
                .iter()
                .map(|(a, env)| {
                    let running = running(env);
                    s.spawn(move || {
                        let d = if running {
                            self.probe(*a, env, settings)
                        } else {
                            Detected {
                                stopped: true,
                                ..Default::default()
                            }
                        };
                        (override_key(*a, env), d)
                    })
                })
                .collect();
            threads.into_iter().filter_map(|t| t.join().ok()).collect()
        });
        let mut cache = self.cache.lock().unwrap();
        cache.0.extend(found);
        cache.1 = Some(Instant::now());
        AGENTS
            .iter()
            .map(|&a| {
                let environments: Vec<Value> = envs
                    .iter()
                    .map(|env| {
                        let key = override_key(a, env);
                        let d = cache.0.get(&key).cloned().unwrap_or_default();
                        let installation = d.path.as_ref().map(|path| {
                            let mut i = json!({ "id": key, "adapterId": a, "env": env, "command": command_name(a),
                                "resolvedPath": path, "source": d.source });
                            if let Some(v) = &d.version {
                                i["version"] = v.clone().into();
                            }
                            i
                        });
                        let mut out = json!({ "env": env, "installation": installation });
                        if let Some(c) = &d.capabilities {
                            out["capabilities"] = c.to_json(a);
                        }
                        if d.stopped {
                            out["stopped"] = true.into();
                        }
                        out
                    })
                    .collect();
                json!({ "adapterId": a, "displayName": display_name(a), "environments": environments })
            })
            .collect()
    }

    /// Builds the PTY launch for an agent session. Arguments are always an argv array.
    pub fn launch(
        &self,
        spec: &SessionSpec,
        profile: &ShellProfile,
        ctx: &LaunchContext,
        settings: &Settings,
    ) -> Result<Launched, String> {
        let agent = spec.agent.as_ref().ok_or("Missing agent options")?;
        let a = agent.adapter_id;
        let env = &profile.env;
        let env_name = env_label(env);
        let key = override_key(a, env);
        let cached = self.cache.lock().unwrap().0.get(&key).cloned();
        let d = match cached.filter(|d| d.path.is_some()) {
            Some(d) => d,
            None => {
                let d = self.probe(a, env, settings);
                self.cache.lock().unwrap().0.insert(key, d.clone());
                d
            }
        };
        let (Some(program), Some(caps)) = (d.path, d.capabilities) else {
            return Err(format!(
                "{} is not installed in {env_name}.",
                display_name(a)
            ));
        };
        let o = &agent.options;
        let extra: &[String] = o.extra_args.as_deref().unwrap_or_default();
        if extra
            .iter()
            .any(|x| x.len() > 500 || x.contains(['\0', '\r', '\n']))
        {
            return Err("Invalid launch argument".into());
        }
        let mut vars = launch::base_env(&self.env, ctx.id, "", false, false);
        let to_agent = |p: &Path| {
            let text = p.to_str()?;
            match env {
                EnvRef::Wsl { distro } => self.wsl.to_posix(distro, text),
                _ => Some(text.to_string()),
            }
        };

        // Structured status: hooks, `notify` or `--settings`, only where a POSIX sh runs them and `--help` shows it.
        let own_settings = a == AgentId::Antigravity
            && extra
                .iter()
                .any(|x| x == "--settings" || x.starts_with("--settings="));
        let mut status_args = Vec::new();
        let mut status_env = false;
        if hooks_supported(env) && caps.hooks {
            let script = self.resources.join("agent-hooks").join("arctri-hook.sh");
            if let Some(dir) = to_agent(ctx.events_dir) {
                if !own_settings {
                    if let (Some(script), Some(seen)) =
                        (to_agent(&script), to_agent(ctx.settings_path))
                    {
                        let (args, file) =
                            status_launch(a, &script, &seen, settings.keep_main_screen);
                        let written =
                            file.is_none_or(|f| write_private(ctx.settings_path, &f).is_ok());
                        if !args.is_empty() && written {
                            status_args = args;
                        }
                    }
                }
                // with its own `--settings`, the variables still serve an opted-in hooks.json
                if !status_args.is_empty() || own_settings {
                    vars.insert("ARCTRI_EVENTS_DIR".into(), dir);
                    vars.insert("ARCTRI_EVENT_TOKEN".into(), ctx.nonce.into());
                    status_env = true;
                }
            }
        }

        // Arctri's MCP server, so the agent can hand work to agents in other worktrees.
        let mut mcp_args = Vec::new();
        let mut mcp_names = Vec::new();
        if let Some((url, token)) = &ctx.mcp {
            if !(*env == EnvRef::Windows && is_cmd_shim(&program)) {
                let file = ctx
                    .settings_path
                    .with_file_name(format!("mcp-{}.json", ctx.id));
                let seen = to_agent(&file).unwrap_or_default();
                let m = mcp_launch(a, url, token, &seen);
                mcp_names = m.env.keys().cloned().collect();
                vars.extend(m.env);
                let written = match &m.file {
                    Some(f) => !seen.is_empty() && write_private(&file, f).is_ok(),
                    None => true,
                };
                if written {
                    mcp_args = m.args;
                }
            }
        }

        // the status `--settings` file already keeps the main screen; never pass `--settings` twice
        let status_owns_settings = a == AgentId::Antigravity && !status_args.is_empty();
        let mut args = Vec::new();
        if settings.keep_main_screen && !own_settings && !status_owns_settings {
            args.extend(normal_buffer_args(a, &caps));
        }
        let built = build_args(a, &caps, o);
        let summary = built.join(" ");
        args.extend(built);
        let hooked = !status_args.is_empty();
        args.extend(status_args);
        args.extend(mcp_args);
        // the /arctri:... commands: loaded for this run only, nothing written to the person's Claude folders
        if a == AgentId::ClaudeCode && *env == EnvRef::Local && settings.load_plugin {
            let plugin = self.resources.join("plugin-marketplace").join("plugin");
            if plugin.is_dir() {
                args.push(format!("--plugin-dir={}", plugin.display()));
            }
        }

        let exec = "exec \"$0\" \"$@\"";
        let plan = match env {
            EnvRef::Local => {
                let path = launch::path_with_arctri_bin(
                    &self.resources,
                    vars.get("PATH").map(String::as_str),
                );
                vars.insert("PATH".into(), path);
                // through a login shell: an app started from Finder has a minimal PATH
                let mut argv: Vec<String> = vec!["-lic".into(), exec.into(), program];
                argv.extend(args);
                LaunchPlan {
                    file: self.shell.clone(),
                    args: argv,
                    cwd: local_cwd(spec.cwd.as_ref()),
                    env: vars,
                    note: None,
                }
            }
            EnvRef::Windows => {
                let cwd = launch::windows_cwd(spec.cwd.as_ref());
                if is_cmd_shim(&program) {
                    // only values cmd.exe cannot interpret may reach a .cmd shim
                    let safe = |x: &String| {
                        x.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "._:/\\@+=,-".contains(c))
                    };
                    if !args.iter().all(safe) {
                        return Err(format!(
                            "{} is installed as a .cmd shim, which cannot take these arguments safely.",
                            display_name(a)
                        ));
                    }
                    let comspec = self.env.get("ComSpec").cloned();
                    let mut argv: Vec<String> = vec!["/d".into(), "/c".into(), program];
                    argv.extend(args);
                    LaunchPlan {
                        file: comspec.unwrap_or_else(|| "C:\\Windows\\System32\\cmd.exe".into()),
                        args: argv,
                        cwd,
                        env: vars,
                        note: None,
                    }
                } else {
                    LaunchPlan {
                        file: program,
                        args,
                        cwd,
                        env: vars,
                        note: None,
                    }
                }
            }
            EnvRef::Wsl { distro } => {
                let (cwd, note) = launch::resolve_linux_cwd(distro, spec.cwd.as_ref(), &|d, p| {
                    self.wsl.to_posix(d, p)
                });
                let mut forward: Vec<String> = vars.get("WSLENV").cloned().into_iter().collect();
                forward.extend(launch::WSL_ENV_FORWARD.map(String::from));
                if status_env {
                    forward.extend(["ARCTRI_EVENTS_DIR".into(), "ARCTRI_EVENT_TOKEN".into()]);
                }
                forward.extend(mcp_names);
                forward.retain(|v| !v.is_empty());
                vars.insert("WSLENV".into(), forward.join(":"));
                let mut argv: Vec<String> =
                    ["-d", distro, "--cd", &cwd, "--exec", "bash", "-lic", exec]
                        .map(String::from)
                        .into();
                argv.push(program);
                argv.extend(args);
                LaunchPlan {
                    file: crate::wsl::exe_path(),
                    args: argv,
                    cwd: self
                        .env
                        .get("USERPROFILE")
                        .cloned()
                        .unwrap_or_else(|| ".".into()),
                    env: vars,
                    note,
                }
            }
        };
        let no_hooks = if hooked {
            None
        } else if *env == EnvRef::Windows {
            Some("no-hooks-windows")
        } else if own_settings {
            Some("no-hooks-antigravity")
        } else {
            Some("no-hooks-cli")
        };
        Ok(Launched {
            no_hooks,
            launch: AgentLaunch {
                plan,
                agent_id: a,
                title: format!("{} · {env_name}", display_name(a)),
                env: env.clone(),
                summary: Some(summary),
                unsafe_launch: is_unsafe_args(extra),
                capabilities: Some(caps.to_json(a)),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = "  -c, --continue\n  --resume [id]\n  --model <m>\n  --permission-mode <mode> (acceptEdits, plan)\n  --settings <file>\n";

    #[test]
    fn offers_only_what_help_shows() {
        let caps = capabilities(AgentId::ClaudeCode, HELP);
        assert!(caps.resume_last && caps.hooks);
        assert_eq!(caps.permission_modes, ["acceptEdits", "plan"]);
        assert!(!capabilities(AgentId::ClaudeCode, "--models --continued").model);
        let o = LaunchOptions {
            resume: Some("last".into()),
            model: Some("bad value".into()),
            permission_mode: Some("bypassPermissions".into()),
            extra_args: Some(vec!["--x".into()]),
        };
        assert_eq!(
            build_args(AgentId::ClaudeCode, &caps, &o),
            ["--continue", "--x"]
        );
        let codex = capabilities(
            AgentId::Codex,
            "  resume  Resume\n --model\n --no-alt-screen\n",
        );
        let o = LaunchOptions {
            resume: Some("last".into()),
            model: Some("gpt".into()),
            ..Default::default()
        };
        assert_eq!(
            build_args(AgentId::Codex, &codex, &o),
            ["--model", "gpt", "resume", "--last"]
        );
        assert!(is_unsafe_args(&["--yolo".into()]) && !is_unsafe_args(&["--yes".into()]));
        assert_eq!(parse_version("claude 2.1.3 (x)").as_deref(), Some("2.1.3"));
    }

    #[cfg(unix)]
    #[test]
    fn launches_a_found_agent_with_status_hooks() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("claude");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\n[ \"$1\" = --version ] && echo 9.8.7 && exit\ncat <<'E'\n{HELP}E\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env: Env = [
            ("PATH", dir.path().to_str().unwrap()),
            ("HOME", dir.path().to_str().unwrap()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .chain([(
            "PATH".to_string(),
            format!("{}:/bin:/usr/bin", dir.path().display()),
        )])
        .collect();
        let manager = AgentManager::new(
            Arc::new(crate::wsl::WslManager::default()),
            "/res".into(),
            env,
        )
        .with_shell("/bin/sh");
        let settings = Settings {
            overrides: BTreeMap::new(),
            keep_main_screen: false,
            load_plugin: true,
        };
        let listed = manager.detect(true, &settings);
        let claude = &listed[0]["environments"][0];
        assert_eq!(claude["installation"]["version"], "9.8.7", "{listed}");
        let profile = ShellProfile {
            id: "local:sh".into(),
            label: "sh".into(),
            shell: ShellKind::Bash,
            env: EnvRef::Local,
            executable: "/bin/sh".into(),
            args: None,
            auto_shell: false,
            integration: Integration::Blocks,
        };
        let spec: SessionSpec =
            serde_json::from_value(json!({ "profileId": "local:sh", "kind": "agent",
            "agent": { "adapterId": "claude-code", "options": {} }, "cols": 80, "rows": 24 }))
            .unwrap();
        let ctx = LaunchContext {
            id: "s1",
            nonce: "n",
            events_dir: &dir.path().join("events/s1"),
            settings_path: &dir.path().join("events/s1.settings.json"),
            mcp: None,
        };
        let launched = manager.launch(&spec, &profile, &ctx, &settings).unwrap();
        assert_eq!(launched.no_hooks, None);
        let plan = launched.launch.plan;
        assert_eq!(
            plan.args[3..],
            [
                "--settings".to_string(),
                ctx.settings_path.display().to_string()
            ]
        );
        assert_eq!(plan.env["ARCTRI_EVENT_TOKEN"], "n");
        assert!(plan.env["PATH"].starts_with("/res/bin:"));
    }
}
