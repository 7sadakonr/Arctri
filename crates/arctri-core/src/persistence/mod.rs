//! `src/main/persistence`: preferences, history, saved tabs, layouts and Spaces, in the same files and formats as
//! the Electron app, so its data is simply there.

pub mod backup;
pub mod db;
pub mod history;
pub mod prefs;
pub mod sessions;
pub mod spaces;
pub mod workspaces;
