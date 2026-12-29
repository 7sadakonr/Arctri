//! `agent-skills.ts`, `claude-plugin.ts` and `agent-skills-service.ts`: Arctri's commands (/arctri:spawn, ...) in
//! the agents on this computer. Claude Code gets a plugin (`claude plugin`, user scope); Codex and Antigravity
//! get skill folders in their global skills folder. An agent that is not on this computer gets nothing.

use super::manager::AgentManager;
use crate::persistence::prefs::PrefsStore;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const PLUGIN_NAME: &str = "arctri";
const PLUGIN_ID: &str = "arctri@arctri";
const PREFIX: &str = "arctri-";
const SKILLS: [&str; 5] = ["guide", "help", "spawn", "worktree", "merge"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Codex,
    Antigravity,
}

/// The global skills folder each agent reads (the person's own, not a project's).
pub fn skills_root(target: Target, home: &Path) -> PathBuf {
    match target {
        Target::Codex => home.join(".agents").join("skills"),
        Target::Antigravity => home.join(".gemini").join("config").join("skills"),
    }
}

/// A skill of the plugin: its name (help, spawn, ...) and its SKILL.md as shipped.
#[derive(Debug, Clone)]
pub struct SkillText {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkillState {
    Installed,
    Outdated,
    Missing,
    NotFound,
}

static FRONT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^---\n(.*?)\n---\n?(.*)$").unwrap());
static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/arctri:([a-z]+)").unwrap());
static MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<!-- Installed by Arctri (\S+): ").unwrap());

/// The plugin's skill for an agent without a plugin namespace: folder and name are `arctri-<name>`, `/arctri:x`
/// becomes `arctri-x`, the Claude-only switch is dropped, and a marker says who put it there.
pub fn agent_skill(skill: &SkillText, bundle: &str) -> (String, String) {
    let found = FRONT.captures(&skill.text);
    let part = |i: usize| found.as_ref().and_then(|c| c.get(i)).map(|m| m.as_str());
    let front: Vec<&str> = part(1)
        .unwrap_or("")
        .split('\n')
        .filter(|l| !l.starts_with("disable-model-invocation") && !l.starts_with("name:"))
        .collect();
    let rename = |t: &str| MENTION.replace_all(t, "arctri-${1}").into_owned();
    let body = rename(part(2).unwrap_or(&skill.text));
    let text = format!(
        "---\nname: {PREFIX}{}\n{}\n---\n<!-- Installed by Arctri {bundle}: it is replaced when Arctri updates and removed when you turn the setting off -->\n\n{}\n",
        skill.name,
        rename(&front.join("\n")),
        body.trim()
    );
    (format!("{PREFIX}{}", skill.name), text)
}

/// The version that wrote the folder, when it is one of ours.
fn ours(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    MARKER.captures(&text).map(|c| c[1].to_string())
}

/// `arctri-*` folders that carry the marker. Anything else with that name is the person's and is left alone.
fn our_dirs(root: &Path) -> Vec<(String, PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let bundle = name
                .starts_with(PREFIX)
                .then(|| ours(&e.path()))
                .flatten()?;
            Some((name, e.path(), bundle))
        })
        .collect()
}

pub fn skills_state(target: Target, skills: &[SkillText], bundle: &str, home: &Path) -> SkillState {
    let have = our_dirs(&skills_root(target, home));
    if have.is_empty() {
        return SkillState::Missing;
    }
    let want: Vec<String> = skills
        .iter()
        .map(|s| format!("{PREFIX}{}", s.name))
        .collect();
    let complete = want
        .iter()
        .all(|n| have.iter().any(|h| &h.0 == n && h.2 == bundle));
    if complete && have.iter().all(|h| want.contains(&h.0)) {
        SkillState::Installed
    } else {
        SkillState::Outdated
    }
}

/// Writes the skills, replacing only our own folders. False when one was skipped (it is the person's) or failed.
pub fn install_skills(target: Target, skills: &[SkillText], bundle: &str, home: &Path) -> bool {
    let root = skills_root(target, home);
    let mut ok = true;
    let mut want = Vec::new();
    if std::fs::create_dir_all(&root).is_err() {
        return false;
    }
    for skill in skills {
        let (dir, text) = agent_skill(skill, bundle);
        let path = root.join(&dir);
        want.push(dir);
        if path.exists() && ours(&path).is_none() {
            ok = false;
            continue;
        }
        let tmp = path.join(format!(".SKILL.md.{}.tmp", std::process::id()));
        let written = std::fs::create_dir_all(&path)
            .and_then(|()| std::fs::write(&tmp, text))
            .and_then(|()| std::fs::rename(&tmp, path.join("SKILL.md")));
        if written.is_err() {
            return false;
        }
    }
    for (name, dir, _) in our_dirs(&root) {
        if !want.contains(&name) && std::fs::remove_dir_all(dir).is_err() {
            return false;
        }
    }
    ok
}

pub fn remove_skills(target: Target, home: &Path) -> bool {
    our_dirs(&skills_root(target, home))
        .iter()
        .all(|(_, dir, _)| std::fs::remove_dir_all(dir).is_ok())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PluginStatus {
    pub installed: bool,
    /// From another app version, or from a marketplace folder that is not this app's (the app moved).
    pub outdated: bool,
    pub marketplace_elsewhere: bool,
    pub marketplace_here: bool,
}

fn read_json(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// What Claude Code's own plugin files say (read only; anything unexpected means "not installed").
pub fn plugin_status(marketplace: &Path, version: &str, home: &Path) -> PluginStatus {
    let dir = home.join(".claude").join("plugins");
    let installed = read_json(&dir.join("installed_plugins.json"));
    let known = read_json(&dir.join("known_marketplaces.json"));
    let entry = &installed["plugins"][PLUGIN_ID][0];
    let registered = &known[PLUGIN_NAME];
    let source = &registered["source"];
    let here = source["source"] == "directory"
        && source["path"]
            .as_str()
            .is_some_and(|p| Path::new(p) == marketplace);
    let elsewhere = !registered.is_null() && !here;
    let installed = !entry.is_null();
    PluginStatus {
        installed,
        outdated: installed && (entry["version"] != version || elsewhere),
        marketplace_elsewhere: elsewhere,
        marketplace_here: here,
    }
}

/// The `claude plugin ...` calls that bring the installed plugin to this app's version.
pub fn install_steps(s: PluginStatus, marketplace: &str) -> Vec<Vec<&str>> {
    let mut steps = Vec::new();
    if s.marketplace_elsewhere {
        steps.push(vec!["plugin", "marketplace", "remove", PLUGIN_NAME]);
    }
    if !s.marketplace_here {
        steps.push(vec!["plugin", "marketplace", "add", marketplace]);
    }
    if !s.installed || s.marketplace_elsewhere {
        steps.push(vec!["plugin", "install", PLUGIN_ID, "--scope", "user"]);
    } else if s.outdated {
        steps.push(vec!["plugin", "update", PLUGIN_ID, "--scope", "user"]);
    }
    steps
}

pub fn remove_steps(s: PluginStatus) -> Vec<Vec<&'static str>> {
    let mut steps = Vec::new();
    if s.installed {
        steps.push(vec!["plugin", "uninstall", PLUGIN_ID, "--scope", "user"]);
    }
    if s.marketplace_here || s.marketplace_elsewhere {
        steps.push(vec!["plugin", "marketplace", "remove", PLUGIN_NAME]);
    }
    steps
}

/// Runs `claude <args>` and gives its exit code.
pub type ClaudeRun<'a> = &'a dyn Fn(&[&str]) -> i32;

/// True when the plugin ends up current (or already was). A failing step stops the rest.
pub fn install_plugin(run: ClaudeRun, marketplace: &Path, version: &str, home: &Path) -> bool {
    let current = |s: PluginStatus| s.installed && !s.outdated;
    let before = plugin_status(marketplace, version, home);
    if current(before) {
        return true;
    }
    let folder = marketplace.to_string_lossy();
    let _ = install_steps(before, &folder)
        .iter()
        .all(|args| run(args) == 0);
    current(plugin_status(marketplace, version, home))
}

pub fn remove_plugin(run: ClaudeRun, marketplace: &Path, version: &str, home: &Path) -> bool {
    let _ = remove_steps(plugin_status(marketplace, version, home))
        .iter()
        .all(|args| run(args) == 0);
    !plugin_status(marketplace, version, home).installed
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SkillsStatus {
    pub claude: SkillState,
    pub codex: SkillState,
    pub antigravity: SkillState,
}

impl SkillsStatus {
    fn none_found(&self) -> bool {
        [self.claude, self.codex, self.antigravity]
            .iter()
            .all(|s| *s == SkillState::NotFound)
    }
}

/// Where the agents are and where their files live.
pub struct Skills<'a> {
    /// The folder `claude plugin marketplace add` registers, with the plugin inside.
    pub marketplace: PathBuf,
    pub home: PathBuf,
    pub agents: &'a AgentManager,
    pub prefs: &'a PrefsStore,
}

/// One change at a time: Settings and the automatic step must not run together.
static CHANGING: Mutex<()> = Mutex::new(());

impl Skills<'_> {
    /// `<app version>+<hash of the skills>` from the shipped plugin.json.
    pub fn bundle(&self) -> String {
        let file = self.marketplace.join("plugin/.claude-plugin/plugin.json");
        read_json(&file)["version"]
            .as_str()
            .unwrap_or_default()
            .into()
    }

    fn skills(&self) -> Vec<SkillText> {
        SKILLS
            .iter()
            .filter_map(|name| {
                let file = self.marketplace.join("plugin/skills").join(name);
                let text = std::fs::read_to_string(file.join("SKILL.md")).ok()?;
                Some(SkillText {
                    name: (*name).into(),
                    text,
                })
            })
            .collect()
    }

    /// The path of an agent's command, the one set in Settings first.
    fn find(&self, id: &str, command: &str) -> Option<String> {
        let set = self.prefs.map("agentPaths");
        let custom = set
            .get(&format!("{id}:local"))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        self.agents.find_command(command, custom)
    }

    pub fn status(&self) -> SkillsStatus {
        let (bundle, skills) = (self.bundle(), self.skills());
        let claude = match self.find("claude-code", "claude") {
            None => SkillState::NotFound,
            Some(_) => {
                let c = plugin_status(&self.marketplace, &bundle, &self.home);
                if !c.installed {
                    SkillState::Missing
                } else if c.outdated {
                    SkillState::Outdated
                } else {
                    SkillState::Installed
                }
            }
        };
        let folders = |id: &str, command: &str, target| match self.find(id, command) {
            None => SkillState::NotFound,
            Some(_) => skills_state(target, &skills, &bundle, &self.home),
        };
        SkillsStatus {
            claude,
            codex: folders("codex", "codex", Target::Codex),
            antigravity: folders("antigravity", "agy", Target::Antigravity),
        }
    }

    /// Whether `claude` in an Arctri tab is started with `--plugin-dir`: while the plugin is wanted but not
    /// installed (yet). Switched off: no plugin at all.
    pub fn load_with_tab(&self) -> bool {
        let s = plugin_status(&self.marketplace, &self.bundle(), &self.home);
        self.prefs.bool("claudePluginAuto") && !(s.installed && !s.outdated)
    }

    /// Brings every agent that is here to the shipped version; true when each of them ends up current.
    fn install_all(&self) -> bool {
        let bundle = self.bundle();
        if bundle.is_empty() {
            return false;
        }
        let skills = self.skills();
        let mut ok = true;
        if let Some(claude) = self.find("claude-code", "claude") {
            let run = |args: &[&str]| self.agents.run_in_login_shell(&claude, args, 120);
            ok = install_plugin(&run, &self.marketplace, &bundle, &self.home);
        }
        for (id, command, target) in [
            ("codex", "codex", Target::Codex),
            ("antigravity", "agy", Target::Antigravity),
        ] {
            if self.find(id, command).is_some() {
                ok = install_skills(target, &skills, &bundle, &self.home) && ok;
            }
        }
        ok
    }

    fn remember(&self, patch: Value) {
        let _ = self.prefs.set(&patch);
    }

    pub fn enable(&self) -> bool {
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        self.remember(json!({ "claudePluginAuto": true }));
        let ok = self.install_all();
        if ok {
            self.remember(json!({ "skillsInstalled": self.bundle() }));
        }
        ok
    }

    pub fn disable(&self) -> bool {
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        self.remember(json!({ "claudePluginAuto": false, "skillsInstalled": "" }));
        let mut ok = true;
        if let Some(claude) = self.find("claude-code", "claude") {
            let run = |args: &[&str]| self.agents.run_in_login_shell(&claude, args, 120);
            ok = remove_plugin(&run, &self.marketplace, &self.bundle(), &self.home);
        }
        remove_skills(Target::Codex, &self.home)
            && remove_skills(Target::Antigravity, &self.home)
            && ok
    }

    /// At start: when the switch is on and what was installed is not what this app carries, install again.
    /// `None` when there was nothing to do.
    pub fn auto(&self) -> Option<bool> {
        let bundle = self.bundle();
        let done = self.prefs.get()["skillsInstalled"] == bundle.as_str();
        if !self.prefs.bool("claudePluginAuto") || bundle.is_empty() || done {
            return None;
        }
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let ok = self.install_all();
        if ok {
            self.remember(json!({ "skillsInstalled": bundle }));
        }
        Some(ok)
    }

    /// The step the installer runs once Arctri is copied: install for the agents that are here; when none is,
    /// touch nothing, so the person adds the commands in Settings after installing an agent.
    pub fn install_for_installer(&self) -> SkillsStatus {
        let before = self.status();
        if before.none_found() {
            return before;
        }
        self.enable();
        self.status()
    }
}

#[cfg(all(test, unix))]
#[path = "skills_tests.rs"]
mod tests;
