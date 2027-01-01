//! The channels about the agents on this computer (their skills and settings files) and `app:diagnostics`.

use crate::agents::config_edits::{
    antigravity_backup_name, antigravity_status, codex_backup_name, disable_antigravity_hooks,
    enable_antigravity_hooks, enable_tui_notifications, tui_notifications_enabled,
};
use crate::agents::launch::is_safe_hook_path;
use crate::agents::manager::AgentManager;
use crate::agents::skills::{Skills, SkillsStatus};
use crate::core::{answer, args, Core, Machine};
use crate::persistence::prefs::PrefsStore;
use crate::shell::launch::Env;
use crate::store::Store;
use crate::types::EnvRef;
use crate::util::now_ms;
use crate::{proc, CoreError, Paths};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// The person's home as their shells see it, which tests replace.
pub(crate) fn home_of(env: &Env) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .iter()
        .find_map(|n| env.get(*n))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// `Arctri --install-agent-skills`, run by the installer: puts Arctri's commands in the agents found on this
/// computer and answers how each one ended. No window and no `Core` is needed; `paths.user_data` is the app's
/// own, so Settings shows the same state afterwards. Print the answer as JSON.
pub fn install_agent_skills(paths: &Paths, machine: &Machine) -> Option<SkillsStatus> {
    let store = Arc::new(Store::open(&paths.user_data));
    let prefs = PrefsStore::open(store);
    let agents = AgentManager::new(
        machine.wsl.clone(),
        paths.resources.clone(),
        machine.env.clone(),
    );
    let skills = Skills {
        marketplace: paths.resources.join("plugin-marketplace"),
        home: home_of(&machine.env)?,
        agents: &agents,
        prefs: &prefs,
    };
    Some(skills.install_for_installer())
}

/// Reads a settings file of an agent: `None` when it cannot be read, `Some(None)` when there is none yet.
fn read_config(file: &Path) -> Option<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Some(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// Writes it, keeping the old file under a timestamped name.
fn write_config(file: &Path, content: &str, backup: &str) -> bool {
    let Some(dir) = file.parent() else {
        return false;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    // no old file, nothing to keep
    let _ = std::fs::copy(file, dir.join(backup));
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".arctri-tmp");
    std::fs::write(&tmp, content)
        .and_then(|()| std::fs::rename(&tmp, file))
        .is_ok()
}

#[derive(Clone, Copy)]
enum Config {
    Codex,
    AntigravityHooks,
}

fn os_version() -> String {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("sw_vers", &["-productVersion"])
    } else if cfg!(windows) {
        ("cmd", &["/c", "ver"])
    } else {
        ("uname", &["-r"])
    };
    let mut cmd = proc::command(program);
    cmd.args(args);
    let out = proc::run(cmd, None, Duration::from_secs(5)).text();
    let out = out.trim();
    // `ver` says "Microsoft Windows [Version 10.0.22631.1]"
    out.split_once("[Version ")
        .and_then(|(_, v)| v.split_once(']'))
        .map_or(out, |(v, _)| v)
        .to_string()
}

impl Core {
    pub(crate) fn skills(&self) -> Skills<'_> {
        Skills {
            marketplace: self.paths.resources.join("plugin-marketplace"),
            // with no home there is nowhere to write: a folder that does not exist
            home: home_of(&self.env).unwrap_or_else(|| self.paths.user_data.join("no-home")),
            agents: &self.agents,
            prefs: &self.prefs,
        }
    }

    /// Once per run, a few seconds after the window first loads: brings the installed skills up to date.
    pub(crate) fn auto_install_skills(&self) {
        if self.skills_checked.swap(true, Ordering::SeqCst) {
            return;
        }
        // A development build or a separate profile must not repoint the person's own agents at itself. Tests set
        // ARCTRI_E2E and give the agents a home of their own.
        let set = |name: &str| self.env.get(name).is_some_and(|v| !v.is_empty());
        let side_by_side = option_env!("ARCTRI_FLAVOR").is_some();
        if (cfg!(debug_assertions) || side_by_side || set("ARCTRI_USER_DATA")) && !set("ARCTRI_E2E")
        {
            return;
        }
        let core = self.me.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            let Some(core) = core.upgrade() else { return };
            if let Some(ok) = core.skills().auto() {
                core.logger.info("agent skills auto", json!({ "ok": ok }));
            }
        });
    }

    fn config_file(&self, which: Config) -> Option<PathBuf> {
        match which {
            Config::Codex => self
                .env
                .get("CODEX_HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from)
                .or_else(|| home_of(&self.env).map(|h| h.join(".codex")))
                .map(|d| d.join("config.toml")),
            Config::AntigravityHooks => {
                home_of(&self.env).map(|h| h.join(".gemini/config/hooks.json"))
            }
        }
    }

    fn read_agent_config(&self, env: &EnvRef, which: Config) -> Option<Option<String>> {
        if let EnvRef::Wsl { distro } = env {
            let op = match which {
                Config::Codex => "codexcfg",
                Config::AntigravityHooks => "agyhooks",
            };
            let out = self
                .env_query
                .ask(distro, op, &[], Duration::from_secs(3))?;
            return Some(out.strip_prefix("EXISTS\n").map(String::from));
        }
        read_config(&self.config_file(which)?)
    }

    fn write_agent_config(&self, env: &EnvRef, which: Config, content: &str) -> bool {
        let backup = match which {
            Config::Codex => codex_backup_name(now_ms()),
            Config::AntigravityHooks => antigravity_backup_name(now_ms()),
        };
        if let EnvRef::Wsl { distro } = env {
            let op = match which {
                Config::Codex => "codexcfgw",
                Config::AntigravityHooks => "agyhooksw",
            };
            let out = self
                .env_query
                .ask(distro, op, &[content, &backup], Duration::from_secs(5));
            return out.as_deref() == Some("OK");
        }
        self.config_file(which)
            .is_some_and(|file| write_config(&file, content, &backup))
    }

    fn codex_notifications(&self, session: &str, action: &str) -> Value {
        let unavailable = json!({ "enabled": false, "available": false });
        let Some(info) = self.sessions.get(session) else {
            return unavailable;
        };
        let Some(text) = self.read_agent_config(&info.env, Config::Codex) else {
            return unavailable;
        };
        let enabled = text.as_deref().is_some_and(tui_notifications_enabled);
        if action == "status" || enabled {
            return json!({ "enabled": enabled, "available": true });
        }
        let ok = enable_tui_notifications(text.as_deref().unwrap_or(""))
            .is_ok_and(|next| self.write_agent_config(&info.env, Config::Codex, &next));
        json!({ "enabled": ok, "available": true, "changed": ok })
    }

    fn antigravity_hooks(&self, env: &EnvRef, action: &str) -> Value {
        let unavailable = json!({ "enabled": false, "outdated": false, "available": false });
        if *env == EnvRef::Windows {
            return unavailable;
        }
        let script = self.paths.resources.join("agent-hooks/arctri-hook.sh");
        let script = script.to_string_lossy();
        let script = match env {
            EnvRef::Wsl { distro } => self.wsl.to_posix(distro, &script),
            _ => Some(script.into_owned()),
        };
        let Some(script) = script.filter(|s| is_safe_hook_path(s)) else {
            return unavailable;
        };
        let Some(text) = self.read_agent_config(env, Config::AntigravityHooks) else {
            return unavailable;
        };
        let text = text.as_deref();
        let now = antigravity_status(text, &script);
        let said = |s: crate::agents::config_edits::HooksStatus| json!({ "enabled": s.enabled, "outdated": s.outdated, "available": true });
        if action == "status" {
            return said(now);
        }
        let next = if action == "enable" {
            enable_antigravity_hooks(text, &script)
        } else {
            disable_antigravity_hooks(text)
        };
        let mut out = said(now);
        let mut changed = false;
        if let Ok(next) = next {
            if self.write_agent_config(env, Config::AntigravityHooks, &next) {
                out = said(antigravity_status(Some(&next), &script));
                changed = true;
            }
        }
        out["changed"] = changed.into();
        out
    }

    fn diagnostics(&self) -> Value {
        let snapshot = self.registry.snapshot();
        let ids: Vec<&str> = snapshot.profiles.iter().map(|p| p.id.as_str()).collect();
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            other => other,
        };
        let set = |name| self.env.get(name).is_some_and(|v| !v.is_empty());
        json!({
            "app": env!("CARGO_PKG_VERSION"),
            "e2e": set("ARCTRI_E2E"),
            "welcome": set("ARCTRI_E2E_WELCOME"),
            "os": os_version(), "arch": arch,
            "conptyMode": self.prefs.get()["conptyMode"],
            "profiles": ids, "wsl": snapshot.wsl,
            "agentStatus": { "droppedEvents": self.agent_status.dropped() }
        })
    }

    pub(crate) fn agents_extra_channel(
        &self,
        channel: &str,
        payload: Value,
    ) -> Result<Value, CoreError> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct A {
            session_id: String,
            action: String,
            env: Option<EnvRef>,
        }
        let a: Option<A> = args(payload)?;
        let a = a.unwrap_or_default();
        match channel {
            "app:diagnostics" => Ok(self.diagnostics()),
            "agents:codexNotifications" => Ok(self.codex_notifications(&a.session_id, &a.action)),
            "agents:antigravityHooks" => {
                let env = a
                    .env
                    .ok_or_else(|| CoreError::Failed("invalid request: env".into()))?;
                Ok(self.antigravity_hooks(&env, &a.action))
            }
            "agents:agentSkills" => {
                let skills = self.skills();
                let changed = match a.action.as_str() {
                    "status" => return answer(skills.status()),
                    "enable" => skills.enable(),
                    "disable" => skills.disable(),
                    _ => return Err(CoreError::Failed("invalid request: action".into())),
                };
                self.logger
                    .info("agent skills", json!({ "action": a.action, "ok": changed }));
                let mut out = answer(skills.status())?;
                out["changed"] = changed.into();
                Ok(out)
            }
            _ => Err(CoreError::Unknown),
        }
    }
}
