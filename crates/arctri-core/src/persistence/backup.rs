//! What 1.0.0 does with the data of an earlier Arctri: it uses the same files, after keeping a copy of them once.
//! Running it again changes nothing.

use std::path::{Path, PathBuf};

/// The copy of the data as the Electron app left it.
pub const BACKUP_DIR: &str = "backup-before-1.0";

const FILES: [&str; 5] = [
    "preferences.json",
    "arctri.db",
    "arctri.db-wal",
    "ui.db",
    "ui.db-wal",
];

/// Copies the existing data before anything opens it. Returns where the copy is when one was made now.
/// The copy is built beside its place and renamed into it, so an interrupted one is made again.
pub fn backup_once(user_data: &Path) -> std::io::Result<Option<PathBuf>> {
    let target = user_data.join(BACKUP_DIR);
    if target.exists() {
        return Ok(None);
    }
    let found: Vec<&str> = FILES
        .into_iter()
        .filter(|f| user_data.join(f).is_file())
        .collect();
    let partial = user_data.join(format!("{BACKUP_DIR}.partial"));
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial)?;
    for f in &found {
        std::fs::copy(user_data.join(f), partial.join(f))?;
    }
    // also made (empty) for a fresh profile, so what 1.0.0 writes is never taken for old data later
    std::fs::rename(&partial, &target)?;
    Ok((!found.is_empty()).then_some(target))
}

/// Carries preferences and history over from the pre-rename "AgentDock" profile, once. The old folder is left
/// untouched.
pub fn migrate_agentdock(new_dir: &Path, app_data: &Path) -> std::io::Result<bool> {
    let old = app_data.join("AgentDock");
    if !old.is_dir()
        || new_dir.join("arctri.db").exists()
        || new_dir.join("preferences.json").exists()
    {
        return Ok(false);
    }
    std::fs::create_dir_all(new_dir)?;
    for (from, to) in [
        ("preferences.json", "preferences.json"),
        ("agentdock.db", "arctri.db"),
        ("agentdock.db-wal", "arctri.db-wal"),
        ("agentdock.db-shm", "arctri.db-shm"),
    ] {
        if old.join(from).is_file() {
            std::fs::copy(old.join(from), new_dir.join(to))?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backs_up_once_and_never_overwrites_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("preferences.json"), "old").unwrap();
        std::fs::write(p("arctri.db"), "db").unwrap();
        let at = backup_once(dir.path()).unwrap().unwrap();
        std::fs::write(p("preferences.json"), "new").unwrap();
        assert_eq!(backup_once(dir.path()).unwrap(), None);
        assert_eq!(
            std::fs::read_to_string(at.join("preferences.json")).unwrap(),
            "old"
        );
        assert!(at.join("arctri.db").exists() && !at.join("ui.db").exists());

        let fresh = tempfile::tempdir().unwrap();
        assert_eq!(backup_once(fresh.path()).unwrap(), None);
        assert!(fresh.path().join(BACKUP_DIR).is_dir());
    }

    #[test]
    fn copies_an_agentdock_profile_only_into_an_empty_one() {
        let data = tempfile::tempdir().unwrap();
        let old = data.path().join("AgentDock");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("agentdock.db"), "h").unwrap();
        let new = data.path().join("arctri");
        assert!(migrate_agentdock(&new, data.path()).unwrap());
        assert_eq!(std::fs::read_to_string(new.join("arctri.db")).unwrap(), "h");
        assert!(!migrate_agentdock(&new, data.path()).unwrap());
        assert!(old.join("agentdock.db").exists());
    }
}
