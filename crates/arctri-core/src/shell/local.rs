//! `src/main/shell/local.ts`: the shells of a Mac (or any non-Windows host).

use crate::proc;
use crate::types::{EnvPath, EnvRef, Integration, ShellKind, ShellProfile};
use std::path::Path;
use std::time::Duration;

#[cfg(unix)]
fn passwd_shell() -> Option<String> {
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the sizes given; pw_shell points into `buf`, which outlives its use.
    unsafe {
        let rc = libc::getpwuid_r(
            libc::getuid(),
            entry.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &mut found,
        );
        if rc != 0 || found.is_null() || (*found).pw_shell.is_null() {
            return None;
        }
        Some(
            std::ffi::CStr::from_ptr((*found).pw_shell)
                .to_string_lossy()
                .into_owned(),
        )
    }
}

#[cfg(not(unix))]
fn passwd_shell() -> Option<String> {
    None
}

/// The user's login shell: what the system says, then $SHELL, then zsh (the macOS default).
pub fn user_shell() -> String {
    [passwd_shell(), std::env::var("SHELL").ok()]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty() && Path::new(s).exists())
        .unwrap_or_else(|| "/bin/zsh".into())
}

/// Working folder for a shell on this machine: the requested one when it is local, else the home folder.
pub fn local_cwd(cwd: Option<&EnvPath>) -> String {
    match cwd {
        Some(EnvPath::Local { path }) => path.clone(),
        _ => crate::util::home_dir().to_string_lossy().into_owned(),
    }
}

/// `[major, minor]` of a bash; the bash that macOS ships is 3.2.
fn bash_version(path: &str) -> Option<(u32, u32)> {
    let mut c = proc::command(path);
    c.args(["-c", "echo \"${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}\""]);
    let out = proc::run(c, None, Duration::from_secs(3)).text();
    let mut w = out.split_whitespace().map(str::parse);
    Some((w.next()?.ok()?, w.next()?.ok()?))
}

/// Command blocks need bash 4.4 or newer (the integration uses PS0).
pub fn bash_has_blocks(v: Option<(u32, u32)>) -> bool {
    v.is_some_and(|v| v >= (4, 4))
}

pub fn discover_with(
    exists: impl Fn(&str) -> bool,
    version_of: impl Fn(&str) -> Option<(u32, u32)>,
    login: &str,
) -> Vec<ShellProfile> {
    let mut out = Vec::new();
    let mut add = |id: &str, label: &str, shell, path: &str, blocks: bool| {
        out.push(ShellProfile {
            id: id.into(),
            label: label.into(),
            env: EnvRef::Local,
            shell,
            executable: path.into(),
            args: None,
            auto_shell: false,
            integration: if blocks {
                Integration::Blocks
            } else {
                Integration::CwdOnly
            },
        });
    };
    if exists("/bin/zsh") {
        add("local:zsh", "zsh", ShellKind::Zsh, "/bin/zsh", true);
    }
    for (id, path) in [
        ("local:bash", "/bin/bash"),
        ("local:bash-homebrew", "/opt/homebrew/bin/bash"),
        ("local:bash-homebrew-intel", "/usr/local/bin/bash"),
    ] {
        if exists(path) {
            let label = if id == "local:bash" {
                "bash"
            } else {
                "bash (Homebrew)"
            };
            let blocks = bash_has_blocks(version_of(path));
            add(id, label, ShellKind::Bash, path, blocks);
        }
    }
    // the login shell is listed first
    if let Some(i) = out.iter().position(|p| p.executable == login) {
        out[..=i].rotate_right(1);
    }
    out
}

pub fn discover_local_profiles() -> Vec<ShellProfile> {
    discover_with(|p| Path::new(p).exists(), bash_version, &user_shell())
}

/// The profile that matches the user's login shell: the default for a new tab.
pub fn default_local_profile_id(profiles: &[ShellProfile], login: &str) -> Option<String> {
    profiles
        .iter()
        .find(|p| p.executable == login)
        .or_else(|| profiles.first())
        .map(|p| p.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_login_shell_first_and_checks_bash_versions() {
        let found = discover_with(
            |p| p != "/usr/local/bin/bash",
            |p| Some(if p == "/bin/bash" { (3, 2) } else { (5, 2) }),
            "/opt/homebrew/bin/bash",
        );
        let ids: Vec<&str> = found.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["local:bash-homebrew", "local:zsh", "local:bash"]);
        assert_eq!(found[2].integration, Integration::CwdOnly);
        assert_eq!(found[0].integration, Integration::Blocks);
        let def = default_local_profile_id(&found, "/bin/zsh");
        assert_eq!(def.as_deref(), Some("local:zsh"));
        assert_eq!(
            default_local_profile_id(&found, "/bin/fish").as_deref(),
            Some("local:bash-homebrew")
        );
        assert!(!bash_has_blocks(Some((4, 3))) && bash_has_blocks(Some((4, 4))));
    }
}
