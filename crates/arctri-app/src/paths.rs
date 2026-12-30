//! Where the app keeps its things: the same folder the Electron app used, so existing data is found.
use std::path::PathBuf;

pub fn user_data() -> PathBuf {
    if let Some(dir) = std::env::var_os("ARCTRI_USER_DATA") {
        return dir.into();
    }
    // a development build typed into a Space's terminal gets a profile of its own
    let development =
        cfg!(debug_assertions).then(|| std::env::var("ARCTRI_SPACE").unwrap_or_default());
    app_data().join(folder_name(
        option_env!("ARCTRI_FLAVOR"),
        development.as_deref(),
    ))
}

/// The name of the data folder. A release without a flavour is plain `Arctri`, the folder the Electron and Tauri
/// apps used, so upgrading needs no migration. A flavour (a build installed beside Arctri, ARCTRI_FLAVOR at compile
/// time) and a development build (`development` holds the Space it was started from, or nothing) are kept apart.
fn folder_name(flavor: Option<&str>, development: Option<&str>) -> String {
    let name = match flavor {
        Some(flavor) => format!("Arctri {flavor}"),
        None => "Arctri".to_string(),
    };
    let Some(space) = development else {
        return name;
    };
    let space: String = space
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(40)
        .collect();
    match space.trim_matches('-') {
        "" => format!("{name}-dev"),
        space => format!("{name}-dev-{space}"),
    }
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
    fn a_release_as_arctri_opens_the_folder_of_the_earlier_apps() {
        assert_eq!(folder_name(None, None), "Arctri");
        assert_eq!(folder_name(Some("GPUI"), None), "Arctri GPUI");
        assert_eq!(folder_name(None, Some("")), "Arctri-dev");
        assert_eq!(folder_name(None, Some("Proj 2")), "Arctri-dev-proj-2");
    }

    #[test]
    fn resources_are_a_path_an_agent_hook_accepts() {
        let dir = resources();
        assert!(dir.join("agent-hooks/arctri-hook.sh").is_file(), "{dir:?}");
        assert!(!dir.components().any(|c| c.as_os_str() == ".."), "{dir:?}");
    }
}
