//! Where the app keeps its things: the same folder the Electron app used, so existing data is found.
use std::path::PathBuf;

pub fn user_data() -> PathBuf {
    if let Some(dir) = std::env::var_os("ARCTRI_USER_DATA") {
        return dir.into();
    }
    // a build installed beside Arctri (ARCTRI_FLAVOR at compile time) keeps its data apart, so neither writes the other's
    let dir = app_data().join(match option_env!("ARCTRI_FLAVOR") {
        Some(flavor) => format!("Arctri {flavor}"),
        None => "Arctri".to_string(),
    });
    if !cfg!(debug_assertions) {
        return dir;
    }
    // a development build typed into a Space's terminal gets a profile of its own too
    let space: String = std::env::var("ARCTRI_SPACE")
        .unwrap_or_default()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(40)
        .collect();
    let suffix = match space.trim_matches('-') {
        "" => "-dev".to_string(),
        space => format!("-dev-{space}"),
    };
    PathBuf::from(format!("{}{suffix}", dir.display()))
}

/// Electron's `appData`.
fn app_data() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"))
    }
}

/// The folder with `bin`, `agent-hooks`, `plugin-marketplace` and `shell-integration`: in the bundle, or in the
/// repository for a build run from `target`.
pub fn resources() -> PathBuf {
    let exe = std::env::current_exe().ok();
    let beside = exe.as_deref().and_then(|e| e.parent()).and_then(|dir| {
        if cfg!(target_os = "macos") {
            Some(dir.parent()?.join("Resources"))
        } else {
            Some(dir.to_path_buf())
        }
    });
    beside
        .filter(|d| d.join("shell-integration").is_dir())
        .unwrap_or_else(|| repository_resources(env!("CARGO_MANIFEST_DIR")))
}

/// `resources` of the repository a development build was made from. No `..` in the result: the core refuses to
/// hand such a path to an agent, which would then report no status at all.
fn repository_resources(manifest_dir: &str) -> PathBuf {
    let dir = std::path::Path::new(manifest_dir);
    let root = dir.parent().and_then(|p| p.parent()).unwrap_or(dir);
    root.join("resources")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_are_a_path_an_agent_hook_accepts() {
        let dir = resources();
        assert!(dir.join("agent-hooks/arctri-hook.sh").is_file(), "{dir:?}");
        assert!(!dir.components().any(|c| c.as_os_str() == ".."), "{dir:?}");
    }
}
