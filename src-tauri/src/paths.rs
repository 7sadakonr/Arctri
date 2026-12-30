//! Where the app keeps its things: the same folder the Electron app used, so existing data is found.

use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// A test run or a development build: not the installed app, and never its data.
pub fn custom_profile() -> bool {
    cfg!(debug_assertions) || std::env::var_os("ARCTRI_USER_DATA").is_some()
}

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

/// The folder with `bin`, `agent-hooks`, `plugin-marketplace` and `shell-integration`.
pub fn resources(app: &AppHandle) -> PathBuf {
    let bundled = app.path().resource_dir().ok();
    let bundled = bundled.filter(|d| d.join("shell-integration").is_dir());
    bundled.unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("src-tauri is inside the repository")
            .join("resources")
    })
}
