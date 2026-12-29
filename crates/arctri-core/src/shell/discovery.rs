//! `src/main/shell/discovery.ts`: Windows shells and the shells of WSL distributions.

use crate::types::{EnvRef, Integration, ShellKind, ShellProfile};
use crate::wsl::{Distro, DistroState, Wsl};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn find_pwsh() -> Option<PathBuf> {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
    let mut candidates = vec![
        Path::new(&pf).join("PowerShell").join("7").join("pwsh.exe"),
        Path::new(&pf)
            .join("PowerShell")
            .join("7-preview")
            .join("pwsh.exe"),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join("pwsh.exe")));
    }
    candidates.into_iter().find(|c| c.exists())
}

fn windows_profile(
    id: &str,
    label: &str,
    shell: ShellKind,
    exe: &Path,
    integration: Integration,
) -> ShellProfile {
    ShellProfile {
        id: id.into(),
        label: label.into(),
        env: EnvRef::Windows,
        shell,
        executable: exe.to_string_lossy().into_owned(),
        args: None,
        auto_shell: false,
        integration,
    }
}

pub fn discover_windows_profiles() -> Vec<ShellProfile> {
    use Integration::{Blocks, CwdOnly};
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let sys = Path::new(&root).join("System32");
    let mut out = Vec::new();
    if let Some(pwsh) = find_pwsh() {
        out.push(windows_profile(
            "pwsh",
            "PowerShell 7",
            ShellKind::Pwsh,
            &pwsh,
            Blocks,
        ));
    }
    let ps5 = sys
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if ps5.exists() {
        out.push(windows_profile(
            "powershell",
            "Windows PowerShell",
            ShellKind::Powershell,
            &ps5,
            Blocks,
        ));
    }
    let cmd = std::env::var_os("ComSpec")
        .map(PathBuf::from)
        .unwrap_or_else(|| sys.join("cmd.exe"));
    if cmd.exists() {
        out.push(windows_profile(
            "cmd",
            "Command Prompt",
            ShellKind::Cmd,
            &cmd,
            CwdOnly,
        ));
    }
    out
}

/// Whether zsh is installed, per distribution; remembered between runs so a stopped distribution is not started to
/// find out.
pub type ZshKnown = BTreeMap<String, bool>;

/// One automatic entry per distribution, plus explicit zsh and bash entries where zsh is known to be installed.
pub fn wsl_profiles_for(distros: &[Distro], wsl_exe: &str, zsh: &ZshKnown) -> Vec<ShellProfile> {
    let mut out = Vec::new();
    for d in distros.iter().filter(|d| !d.hidden) {
        let make = |id: String, label: String, shell, auto_shell| ShellProfile {
            id,
            label,
            env: EnvRef::Wsl {
                distro: d.name.clone(),
            },
            shell,
            executable: wsl_exe.to_string(),
            args: None,
            auto_shell,
            integration: Integration::Blocks,
        };
        let name = &d.name;
        // The shell of the automatic entry is chosen when it starts (see build_shell_launch).
        out.push(make(
            format!("wsl:{name}"),
            name.clone(),
            ShellKind::Bash,
            true,
        ));
        if zsh.get(name) == Some(&true) {
            for (suffix, shell) in [("zsh", ShellKind::Zsh), ("bash", ShellKind::Bash)] {
                out.push(make(
                    format!("wsl:{name}:{suffix}"),
                    format!("{name} · {suffix}"),
                    shell,
                    false,
                ));
            }
        }
    }
    out
}

/// `None` when the answer is unclear: a failed probe must never be taken for "no zsh".
pub fn probe_zsh(wsl: &dyn Wsl, distro: &str) -> Option<bool> {
    let script = "command -v zsh >/dev/null 2>&1 && echo yes || echo no";
    let (_, out) = wsl.exec(distro, &["sh", "-c", script], Duration::from_secs(20));
    match out.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

/// A running distribution is asked again; a stopped one is only started when nothing is known about it yet.
pub fn probe_zsh_all(
    wsl: &dyn Wsl,
    distros: &[Distro],
    mut known: ZshKnown,
    mut save: impl FnMut(&ZshKnown),
) {
    for d in distros {
        if d.hidden || (d.state != DistroState::Running && known.contains_key(&d.name)) {
            continue;
        }
        if let Some(found) = probe_zsh(wsl, &d.name) {
            known.insert(d.name.clone(), found);
            save(&known);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wsl::WslStatus;
    use std::sync::Mutex;

    struct Fake {
        answer: &'static str,
        calls: Mutex<Vec<String>>,
    }
    impl Wsl for Fake {
        fn list(&self) -> (WslStatus, Vec<Distro>) {
            (WslStatus::available(&[]), vec![])
        }
        fn exec(&self, d: &str, _: &[&str], _: Duration) -> (i32, String) {
            self.calls.lock().unwrap().push(d.into());
            (i32::from(self.answer != "yes"), self.answer.into())
        }
        fn to_posix(&self, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    fn distro(name: &str, state: DistroState) -> Distro {
        Distro {
            name: name.into(),
            state,
            version: 2,
            is_default: true,
            hidden: false,
        }
    }

    #[test]
    fn lists_entries_per_distribution() {
        let d = [distro("Ubuntu", DistroState::Stopped)];
        let ids = |zsh: &ZshKnown| -> Vec<String> {
            wsl_profiles_for(&d, "wsl.exe", zsh)
                .into_iter()
                .map(|p| p.id)
                .collect()
        };
        assert_eq!(
            ids(&ZshKnown::from([("Ubuntu".into(), true)])),
            ["wsl:Ubuntu", "wsl:Ubuntu:zsh", "wsl:Ubuntu:bash"]
        );
        assert_eq!(ids(&ZshKnown::new()), ["wsl:Ubuntu"]);
        let mut hidden = d[0].clone();
        hidden.hidden = true;
        assert!(wsl_profiles_for(&[hidden], "wsl.exe", &ZshKnown::new()).is_empty());
    }

    #[test]
    fn trusts_only_a_clear_answer_and_leaves_known_stopped_distributions_alone() {
        let fake = |answer| Fake {
            answer,
            calls: Mutex::default(),
        };
        assert_eq!(probe_zsh(&fake("yes"), "U"), Some(true));
        assert_eq!(probe_zsh(&fake("no"), "U"), Some(false));
        assert_eq!(probe_zsh(&fake(""), "U"), None);
        let f = fake("yes");
        let distros = [
            distro("Known", DistroState::Stopped),
            distro("New", DistroState::Stopped),
            distro("Up", DistroState::Running),
        ];
        let mut saved = ZshKnown::new();
        probe_zsh_all(
            &f,
            &distros,
            ZshKnown::from([("Known".into(), false), ("Up".into(), false)]),
            |k| saved = k.clone(),
        );
        assert_eq!(*f.calls.lock().unwrap(), ["New", "Up"]);
        assert_eq!(saved.get("Up"), Some(&true));
    }
}
