//! `src/main/shell/launch.ts`: the program, arguments, folder and environment a shell tab starts with.

use super::local::local_cwd;
use crate::types::{EnvPath, EnvRef, Integration, ShellKind, ShellProfile};
use crate::util::b64_encode;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type Env = BTreeMap<String, String>;

pub struct LaunchContext<'a> {
    pub session_id: &'a str,
    pub nonce: &'a str,
    /// true: the shell clears the screen after each command (block presentation).
    pub blocks: bool,
    pub cwd: Option<&'a EnvPath>,
    /// The app's resources folder.
    pub resources: &'a Path,
    /// The app's own environment.
    pub inherited: &'a Env,
    /// Converts a Windows path to a path inside a distribution.
    pub to_posix: &'a dyn Fn(&str, &str) -> Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaunchPlan {
    pub file: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Env,
    /// Set when a requested folder could not be used.
    pub note: Option<String>,
}

pub const WSL_ENV_FORWARD: [&str; 5] = [
    "ARCTRI_NONCE",
    "ARCTRI_BLOCKS",
    "ARCTRI_SESSION",
    "TERM_PROGRAM",
    "COLORTERM",
];

/// Variables a tab's status reporting sets; never inherited from an outer Arctri.
pub const SHELL_STATUS_VARS: [&str; 9] = [
    "ARCTRI_STATUS_EVENTS",
    "ARCTRI_STATUS_SESSION",
    "ARCTRI_STATUS_SCRIPT",
    "ARCTRI_STATUS_SETTINGS",
    "ARCTRI_STATUS_AGY_SETTINGS",
    "ARCTRI_PLUGIN_DIR",
    "ARCTRI_MCP_CONFIG",
    "ARCTRI_MCP_URL",
    "ARCTRI_MCP_TOKEN",
];

/// Per-tab values Arctri itself puts into a shell: an app started from an Arctri tab must not pass them on.
const OWN_TAB_VARS: [&str; 5] = [
    "ARCTRI_NONCE",
    "ARCTRI_BLOCKS",
    "ARCTRI_NO_ALT_SCREEN",
    "ARCTRI_SPACE",
    "ARCTRI_SPACE_SLOT",
];

pub fn process_env() -> Env {
    std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// The name the variable has in this environment; Windows ignores case (`Path`).
fn key_of(env: &Env, name: &str) -> String {
    if cfg!(windows) {
        if let Some(k) = env.keys().find(|k| k.eq_ignore_ascii_case(name)) {
            return k.clone();
        }
    }
    name.to_string()
}

pub fn base_env(
    inherited: &Env,
    session_id: &str,
    nonce: &str,
    with_integration: bool,
    blocks: bool,
) -> Env {
    let mut env = inherited.clone();
    // the outer Arctri sets both together; on its own the variable is the user's
    if env.contains_key("ARCTRI_NO_ALT_SCREEN") {
        env.remove("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN");
    }
    for k in OWN_TAB_VARS.iter().chain(SHELL_STATUS_VARS.iter()) {
        env.remove(*k);
    }
    env.insert("TERM_PROGRAM".into(), "Arctri".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env.insert("ARCTRI_SESSION".into(), session_id.into());
    if with_integration {
        env.insert("ARCTRI_NONCE".into(), nonce.into());
        env.insert(
            "ARCTRI_BLOCKS".into(),
            if blocks { "1" } else { "0" }.into(),
        );
    }
    env
}

/// Adds names to `WSLENV`, so the variables cross into the distribution.
pub fn forward_to_wsl<'a>(env: &mut Env, names: impl IntoIterator<Item = &'a str>) {
    let mut joined = env.get("WSLENV").cloned().unwrap_or_default();
    for name in names {
        if !joined.is_empty() {
            joined.push(':');
        }
        joined.push_str(name);
    }
    env.insert("WSLENV".into(), joined);
}

/// `PATH` with Arctri's `bin` first, so `arctri` works in every tab on this computer.
pub fn path_with_arctri_bin(resources: &Path, path: Option<&str>) -> String {
    let bin = resources.join("bin");
    let rest = std::env::split_paths(path.unwrap_or(""))
        .filter(|p| !p.as_os_str().is_empty() && *p != bin);
    let all: Vec<PathBuf> = std::iter::once(bin.clone()).chain(rest).collect();
    std::env::join_paths(all)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| bin.to_string_lossy().into_owned())
}

/// The folder inside a distribution for a requested folder of any environment.
pub fn resolve_linux_cwd(
    distro: &str,
    cwd: Option<&EnvPath>,
    to_posix: &dyn Fn(&str, &str) -> Option<String>,
) -> (String, Option<String>) {
    match cwd {
        None => ("~".into(), None),
        Some(EnvPath::Wsl { distro: d, path }) if d == distro => (path.clone(), None),
        Some(EnvPath::Wsl { .. }) => ("~".into(), None),
        Some(other) => match to_posix(distro, other.path()) {
            Some(mapped) => (mapped, None),
            None => ("~".into(), Some("cwd-unmapped".into())),
        },
    }
}

pub fn windows_cwd(cwd: Option<&EnvPath>) -> String {
    match cwd {
        Some(EnvPath::Windows { path }) => path.clone(),
        _ => crate::util::home_dir().to_string_lossy().into_owned(),
    }
}

/// -EncodedCommand is not subject to execution policy and needs no quoting.
fn ps_encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    b64_encode(&bytes)
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn build_shell_launch(
    profile: &ShellProfile,
    ctx: &LaunchContext,
) -> Result<LaunchPlan, String> {
    let with_integration = profile.integration != Integration::None;
    let mut env = base_env(
        ctx.inherited,
        ctx.session_id,
        ctx.nonce,
        with_integration,
        ctx.blocks,
    );
    let dir = ctx.resources.join("shell-integration");
    let plan = |file: &str, args: Vec<String>, cwd: String, env: Env| LaunchPlan {
        file: file.to_string(),
        args,
        cwd,
        env,
        note: None,
    };

    match &profile.env {
        EnvRef::Windows => {
            let cwd = windows_cwd(ctx.cwd);
            match profile.shell {
                ShellKind::Cmd => {
                    // cmd cannot report command boundaries; PROMPT only reports the working directory.
                    env.insert(
                        "PROMPT".into(),
                        format!("$E]6973;{};cwdp;$P$E\\$P$G", ctx.nonce),
                    );
                    Ok(plan(&profile.executable, vec![], cwd, env))
                }
                ShellKind::Other => {
                    let args = profile.args.clone().unwrap_or_default();
                    Ok(plan(&profile.executable, args, cwd, env))
                }
                _ => {
                    let script = std::fs::read_to_string(dir.join("arctri.ps1"))
                        .map_err(|e| format!("shell integration script: {e}"))?;
                    let args = vec![
                        "-NoLogo".into(),
                        "-NoExit".into(),
                        "-EncodedCommand".into(),
                        ps_encoded(&script),
                    ];
                    Ok(plan(&profile.executable, args, cwd, env))
                }
            }
        }
        EnvRef::Local => {
            let key = key_of(&env, "PATH");
            let path = path_with_arctri_bin(ctx.resources, env.get(&key).map(String::as_str));
            env.insert(key, path);
            // Finder starts apps without a UTF-8 locale; the terminal needs one
            let unset = |k: &str| env.get(k).is_none_or(String::is_empty);
            if unset("LANG") && unset("LC_ALL") {
                env.insert("LANG".into(), "en_US.UTF-8".into());
            }
            let cwd = local_cwd(ctx.cwd);
            let args: Vec<String> = match profile.shell {
                ShellKind::Zsh => {
                    // zsh reads $ZDOTDIR/.zshenv first; that shim hands ZDOTDIR back to the user straight away.
                    let user = ctx
                        .inherited
                        .get("ZDOTDIR")
                        .cloned()
                        .unwrap_or_else(|| text(&crate::util::home_dir()));
                    env.insert("USER_ZDOTDIR".into(), user);
                    env.insert("ZDOTDIR".into(), text(&dir.join("zsh")));
                    vec!["-l".into(), "-i".into()]
                }
                ShellKind::Bash => vec![
                    "--rcfile".into(),
                    text(&dir.join("arctri.bash")),
                    "-i".into(),
                ],
                _ => profile.args.clone().unwrap_or_else(|| vec!["-l".into()]),
            };
            Ok(plan(&profile.executable, args, cwd, env))
        }
        EnvRef::Wsl { distro } => {
            // wsl.exe hands the PTY to a Linux shell in the chosen distribution.
            forward_to_wsl(&mut env, WSL_ENV_FORWARD);
            let (linux_cwd, note) = resolve_linux_cwd(distro, ctx.cwd, ctx.to_posix);
            let mut args: Vec<String> = ["-d", distro, "--cd", &linux_cwd, "--exec"]
                .map(String::from)
                .to_vec();
            let mapped = |file: &str| {
                (ctx.to_posix)(distro, &text(&dir.join(file)))
                    .ok_or_else(|| format!("Cannot map integration scripts into {distro}"))
            };
            if profile.auto_shell {
                let shim = mapped("zsh")?;
                let rc = mapped("arctri.bash")?;
                // zsh when it is installed and the user uses it, otherwise bash.
                let script = concat!(
                    "if command -v zsh >/dev/null 2>&1; then use=; ",
                    "case \"$(getent passwd \"$(id -un)\" | cut -d: -f7)\" in */zsh) use=1;; esac; ",
                    "[ -f \"${ZDOTDIR:-$HOME}/.zshrc\" ] && use=1; ",
                    "if [ -n \"$use\" ]; then USER_ZDOTDIR=\"${ZDOTDIR:-$HOME}\" ZDOTDIR=\"$1\" exec zsh -i; fi; fi; ",
                    "exec bash --rcfile \"$2\" -i"
                );
                args.extend(["sh", "-c", script, "sh"].map(String::from));
                args.extend([shim, rc]);
            } else if profile.shell == ShellKind::Zsh {
                let shim = mapped("zsh")?;
                let script = "USER_ZDOTDIR=\"${ZDOTDIR:-$HOME}\" ZDOTDIR=\"$1\" exec zsh -i";
                args.extend(["sh", "-c", script, "sh"].map(String::from));
                args.push(shim);
            } else {
                let rc = mapped("arctri.bash")?;
                args.extend(["bash".into(), "--rcfile".into(), rc, "-i".into()]);
            }
            let mut p = plan(
                &profile.executable,
                args,
                text(&crate::util::home_dir()),
                env,
            );
            p.note = note;
            Ok(p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(env: EnvRef, shell: ShellKind, exe: &str) -> ShellProfile {
        ShellProfile {
            id: "p".into(),
            label: "P".into(),
            env,
            shell,
            executable: exe.into(),
            args: None,
            auto_shell: false,
            integration: Integration::Blocks,
        }
    }

    fn build(p: &ShellProfile, inherited: &[(&str, &str)], cwd: Option<EnvPath>) -> LaunchPlan {
        let inherited: Env = inherited
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let resources = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(resources.path().join("shell-integration")).unwrap();
        std::fs::write(resources.path().join("shell-integration/arctri.ps1"), "x").unwrap();
        build_shell_launch(
            p,
            &LaunchContext {
                session_id: "s1",
                nonce: "n1",
                blocks: true,
                cwd: cwd.as_ref(),
                resources: resources.path(),
                inherited: &inherited,
                to_posix: &|_, p| Some(format!("/mnt/{p}")),
            },
        )
        .unwrap()
    }

    #[test]
    fn a_local_zsh_gets_the_shim_and_the_command_on_path() {
        let p = profile(EnvRef::Local, ShellKind::Zsh, "/bin/zsh");
        let plan = build(
            &p,
            &[
                ("PATH", "/usr/bin"),
                ("ZDOTDIR", "/me"),
                ("ARCTRI_MCP_TOKEN", "outer"),
                ("ARCTRI_NO_ALT_SCREEN", "1"),
                ("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN", "1"),
            ],
            Some(EnvPath::Local {
                path: "/tmp/x".into(),
            }),
        );
        assert_eq!(plan.args, ["-l", "-i"]);
        assert_eq!(plan.cwd, "/tmp/x");
        assert_eq!(plan.env["USER_ZDOTDIR"], "/me");
        assert!(plan.env["ZDOTDIR"].ends_with("shell-integration/zsh") || cfg!(windows));
        assert!(plan.env["PATH"].split(':').next().unwrap().ends_with("bin") || cfg!(windows));
        assert_eq!(plan.env["ARCTRI_NONCE"], "n1");
        assert_eq!(plan.env["ARCTRI_SESSION"], "s1");
        assert_eq!(plan.env["LANG"], "en_US.UTF-8");
        assert!(!plan.env.contains_key("ARCTRI_MCP_TOKEN"));
        assert!(!plan
            .env
            .contains_key("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN"));
    }

    #[test]
    fn cmd_reports_its_folder_and_powershell_gets_the_encoded_script() {
        let cmd = profile(EnvRef::Windows, ShellKind::Cmd, "cmd.exe");
        assert!(build(&cmd, &[], None).env["PROMPT"].contains("6973;n1;cwdp"));
        let ps = profile(EnvRef::Windows, ShellKind::Pwsh, "pwsh.exe");
        let plan = build(&ps, &[], None);
        assert_eq!(plan.args, ["-NoLogo", "-NoExit", "-EncodedCommand", "eAA="]);
    }

    #[test]
    fn wsl_forwards_variables_and_maps_folders() {
        let p = profile(
            EnvRef::Wsl {
                distro: "Ubuntu".into(),
            },
            ShellKind::Bash,
            "wsl.exe",
        );
        let plan = build(
            &p,
            &[("WSLENV", "X")],
            Some(EnvPath::Windows {
                path: "C:\\a".into(),
            }),
        );
        assert_eq!(&plan.args[..4], ["-d", "Ubuntu", "--cd", "/mnt/C:\\a"]);
        assert!(plan.env["WSLENV"].starts_with("X:ARCTRI_NONCE:"));
        assert_eq!(plan.args.last().unwrap(), "-i");
        let other = Some(EnvPath::Wsl {
            distro: "Debian".into(),
            path: "/x".into(),
        });
        assert_eq!(build(&p, &[], other).args[3], "~");
    }
}
