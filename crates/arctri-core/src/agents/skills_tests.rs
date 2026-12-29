//! The cases of `agent-skills.test.ts`, `claude-plugin.test.ts` and `plugin-skills.test.ts`.

use super::*;
use crate::core::Machine;
use crate::store::Store;
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn texts(word: &str) -> Vec<SkillText> {
    let help = format!("---\nname: help\ndescription: Show {word}. Use /arctri:help.\ndisable-model-invocation: true\n---\n\n# /arctri:help\nSee /arctri:spawn.\n");
    let spawn = "---\nname: spawn\ndescription: Hand a task over. Use /arctri:spawn.\n---\n\nRun `arctri spawn`.\n";
    [("help", help), ("spawn", spawn.to_string())]
        .map(|(name, text)| SkillText {
            name: name.into(),
            text,
        })
        .into()
}

fn read(file: PathBuf) -> String {
    std::fs::read_to_string(file).unwrap()
}

fn write(file: PathBuf, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

#[test]
fn turns_a_plugin_skill_into_an_arctri_skill_with_a_marker() {
    let (dir, text) = agent_skill(&texts("x")[0], "v1");
    assert_eq!(dir, "arctri-help");
    assert!(text.starts_with("---\nname: arctri-help\ndescription: Show x. Use arctri-help.\n---\n<!-- Installed by Arctri v1: "));
    assert!(text.contains("See arctri-spawn."));
    assert!(!text.contains("disable-model-invocation"));
    assert!(!text.contains("/arctri:"));
}

#[test]
fn writes_replaces_and_removes_the_skills() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(skills_root(Target::Codex, h), h.join(".agents/skills"));
    assert_eq!(
        skills_root(Target::Antigravity, h),
        h.join(".gemini/config/skills")
    );
    for t in [Target::Codex, Target::Antigravity] {
        assert_eq!(skills_state(t, &texts("a"), "v1", h), SkillState::Missing);
        assert!(install_skills(t, &texts("a"), "v1", h));
        assert_eq!(skills_state(t, &texts("a"), "v1", h), SkillState::Installed);
        assert_eq!(skills_state(t, &texts("b"), "v2", h), SkillState::Outdated);
        assert!(install_skills(t, &texts("b"), "v2", h));
        assert!(read(skills_root(t, h).join("arctri-help/SKILL.md")).contains("Show b."));
        assert!(remove_skills(t, h));
        assert!(!skills_root(t, h).join("arctri-help").exists());
    }
}

#[test]
fn never_touches_a_folder_that_is_not_ours() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let root = skills_root(Target::Codex, h);
    write(root.join("arctri-help/SKILL.md"), "mine");
    write(root.join("other/SKILL.md"), "keep");
    assert!(!install_skills(Target::Codex, &texts("a"), "v1", h));
    assert_eq!(read(root.join("arctri-help/SKILL.md")), "mine");
    assert!(root.join("arctri-spawn/SKILL.md").exists());
    // one of ours that is no longer shipped goes
    install_skills(Target::Codex, &texts("a")[..1], "v1", h);
    assert!(!root.join("arctri-spawn").exists());
    remove_skills(Target::Codex, h);
    assert_eq!(read(root.join("other/SKILL.md")), "keep");
    assert_eq!(read(root.join("arctri-help/SKILL.md")), "mine");
}

const MK: &str = "/Applications/Arctri.app/Contents/Resources/plugin-marketplace";

fn plugin_files(home: &Path, installed: Option<Value>, known: Option<Value>) {
    let dir = home.join(".claude/plugins");
    if let Some(v) = installed {
        write(dir.join("installed_plugins.json"), &v.to_string());
    }
    if let Some(v) = known {
        write(dir.join("known_marketplaces.json"), &v.to_string());
    }
}

fn installed_at(version: &str) -> Value {
    json!({ "version": 2, "plugins": { "arctri@arctri": [{ "scope": "user", "version": version }] } })
}

fn known(path: &str) -> Value {
    json!({ "arctri": { "source": { "source": "directory", "path": path } } })
}

#[test]
fn reads_the_plugin_state_from_claudes_files() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at = |v: &str| plugin_status(Path::new(MK), v, h);
    assert_eq!(at("1.0.0"), PluginStatus::default());
    plugin_files(h, Some(installed_at("1.0.0")), Some(known(MK)));
    let s = at("1.0.0");
    assert!(s.installed && !s.outdated && s.marketplace_here);
    assert!(at("1.1.0").outdated);
    plugin_files(h, None, Some(known("/old/place/plugin-marketplace")));
    let moved = at("1.0.0");
    assert!(moved.outdated && moved.marketplace_elsewhere);
    write(
        h.join(".claude/plugins/installed_plugins.json"),
        "{ not json",
    );
    assert!(!at("1.0.0").installed);
}

#[test]
fn brings_the_plugin_up_with_fixed_calls() {
    let none = PluginStatus::default();
    assert_eq!(
        install_steps(none, MK),
        [
            vec!["plugin", "marketplace", "add", MK],
            vec!["plugin", "install", "arctri@arctri", "--scope", "user"]
        ]
    );
    let old = PluginStatus {
        installed: true,
        outdated: true,
        marketplace_elsewhere: false,
        marketplace_here: true,
    };
    assert_eq!(
        install_steps(old, MK),
        [vec!["plugin", "update", "arctri@arctri", "--scope", "user"]]
    );
    let moved = PluginStatus {
        marketplace_elsewhere: true,
        marketplace_here: false,
        ..old
    };
    assert_eq!(install_steps(moved, MK).len(), 3);

    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let calls = RefCell::new(Vec::new());
    let version = RefCell::new("1.0.0".to_string());
    let run = |args: &[&str]| {
        calls.borrow_mut().push(format!("{} {}", args[1], args[2]));
        match (args[1], args[2]) {
            ("marketplace", "add") => plugin_files(h, None, Some(known(args[3]))),
            ("marketplace", "remove") => plugin_files(h, None, Some(json!({}))),
            ("uninstall", _) => plugin_files(h, Some(json!({ "plugins": {} })), None),
            _ => plugin_files(h, Some(installed_at(&version.borrow())), None),
        }
        0
    };
    let take = || calls.borrow_mut().drain(..).collect::<Vec<_>>();
    let mk = Path::new(MK);
    assert!(install_plugin(&run, mk, "1.0.0", h));
    assert_eq!(take(), ["marketplace add", "install arctri@arctri"]);
    assert!(install_plugin(&run, mk, "1.0.0", h));
    assert!(take().is_empty());
    *version.borrow_mut() = "1.1.0".into();
    assert!(install_plugin(&run, mk, "1.1.0", h));
    assert_eq!(take(), ["update arctri@arctri"]);
    assert!(remove_plugin(&run, mk, "1.1.0", h));
    assert_eq!(take(), ["uninstall arctri@arctri", "marketplace remove"]);

    let failures = RefCell::new(0);
    let fail = |_: &[&str]| {
        *failures.borrow_mut() += 1;
        1
    };
    let fresh = tempfile::tempdir().unwrap();
    assert!(!install_plugin(&fail, mk, "1.0.0", fresh.path()));
    assert_eq!(*failures.borrow(), 1);
}

struct Setup {
    home: tempfile::TempDir,
    agents: AgentManager,
    prefs: PrefsStore,
}

impl Setup {
    /// Stand-ins for `codex` and `agy`; every agent's command is set to a path so none of the person's is found.
    fn new(codex: bool, agy: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let mut paths = HashMap::new();
        for (id, name, here) in [
            ("claude-code", "claude", false),
            ("codex", "codex", codex),
            ("antigravity", "agy", agy),
        ] {
            let file = h.join(name);
            if here {
                write(file.clone(), "#!/bin/sh\nexit 0\n");
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            paths.insert(format!("{id}:local"), file.to_string_lossy().into_owned());
        }
        let store = Arc::new(Store::open(&h.join("data")));
        let prefs = PrefsStore::open(store);
        prefs.set(&json!({ "agentPaths": paths })).unwrap();
        let env = [("HOME".to_string(), h.to_string_lossy().into_owned())].into();
        let agents = AgentManager::new(Machine::default().wsl, h.to_path_buf(), env);
        let s = Self {
            home,
            agents,
            prefs,
        };
        s.ship("1.0.0+aaaa", "a");
        s
    }

    fn ship(&self, version: &str, word: &str) {
        let mk = self.home.path().join("mk/plugin");
        let plugin = json!({ "name": "arctri", "version": version });
        write(mk.join(".claude-plugin/plugin.json"), &plugin.to_string());
        for s in texts(word) {
            write(mk.join("skills").join(s.name).join("SKILL.md"), &s.text);
        }
    }

    fn skills(&self) -> Skills<'_> {
        Skills {
            marketplace: self.home.path().join("mk"),
            home: self.home.path().into(),
            agents: &self.agents,
            prefs: &self.prefs,
        }
    }

    fn file(&self, target: Target, name: &str) -> PathBuf {
        skills_root(target, self.home.path()).join(name)
    }
}

#[test]
fn the_installer_step_installs_for_the_agents_that_are_here_only() {
    let none = Setup::new(false, false);
    assert!(none.skills().install_for_installer().none_found());
    assert_eq!(none.prefs.get()["skillsInstalled"], "");

    let some = Setup::new(true, true);
    let out = serde_json::to_value(some.skills().install_for_installer()).unwrap();
    assert_eq!(
        out,
        json!({ "claude": "not-found", "codex": "installed", "antigravity": "installed" })
    );
    assert!(some.file(Target::Codex, "arctri-help/SKILL.md").exists());
}

#[test]
fn installs_once_and_again_when_a_skill_text_changes() {
    let s = Setup::new(true, false);
    assert_eq!(s.skills().auto(), Some(true));
    assert!(s.file(Target::Codex, "arctri-help/SKILL.md").exists());
    assert!(!s.file(Target::Antigravity, "arctri-help").exists());
    assert_eq!(s.skills().status().antigravity, SkillState::NotFound);
    assert_eq!(s.skills().status().codex, SkillState::Installed);
    assert_eq!(s.prefs.get()["skillsInstalled"], "1.0.0+aaaa");
    assert_eq!(s.skills().auto(), None);
    s.ship("1.0.0+bbbb", "b");
    assert_eq!(s.skills().status().codex, SkillState::Outdated);
    s.skills().auto();
    assert!(read(s.file(Target::Codex, "arctri-help/SKILL.md")).contains("Show b."));
}

#[test]
fn does_nothing_when_off_and_removes_everything_when_turned_off() {
    let s = Setup::new(true, true);
    s.prefs.set(&json!({ "claudePluginAuto": false })).unwrap();
    assert_eq!(s.skills().auto(), None);
    assert!(!s.home.path().join(".agents").exists());
    s.prefs.set(&json!({ "claudePluginAuto": true })).unwrap();
    s.skills().auto();
    assert!(s
        .file(Target::Antigravity, "arctri-spawn/SKILL.md")
        .exists());
    assert!(s.skills().load_with_tab());
    assert!(s.skills().disable());
    assert_eq!(s.prefs.get()["skillsInstalled"], "");
    assert!(!s.file(Target::Codex, "arctri-spawn").exists());
    assert!(!s.skills().load_with_tab());
}

#[test]
fn the_shipped_plugin_skills_carry_their_guides() {
    let root = crate::core::tests::resources();
    for (name, guide) in [
        ("guide", "guide.md"),
        ("help", "guide-help.md"),
        ("spawn", "guide-spawn.md"),
        ("worktree", "guide-worktree.md"),
        ("merge", "guide-merge.md"),
    ] {
        let file = root.join("plugin-marketplace/plugin/skills").join(name);
        let skill = read(file.join("SKILL.md"));
        assert!(
            skill.contains(read(root.join("bin").join(guide)).trim()),
            "{name}"
        );
        assert!(!skill.contains("__internal"));
    }
}
