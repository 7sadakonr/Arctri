//! What Electron's `shell` module did for the file panel: open, show in the file manager, move to the trash.

use std::path::Path;

pub trait Desktop: Send + Sync {
    fn open(&self, path: &str) -> bool;
    /// Shows the item selected in the file manager.
    fn reveal(&self, path: &str);
    fn trash(&self, path: &Path) -> bool;
}

pub struct SystemDesktop;

impl SystemDesktop {
    fn start(program: &str, args: &[&str]) -> bool {
        let mut cmd = crate::proc::command(program);
        cmd.args(args);
        let out = crate::proc::run(cmd, None, std::time::Duration::from_secs(15));
        // explorer.exe answers 1 even when it did what was asked
        out.ok() || (program == "explorer" && !out.not_found)
    }
}

impl Desktop for SystemDesktop {
    fn open(&self, path: &str) -> bool {
        if cfg!(windows) {
            Self::start("explorer", &[path])
        } else if cfg!(target_os = "macos") {
            Self::start("open", &[path])
        } else {
            Self::start("xdg-open", &[path])
        }
    }

    fn reveal(&self, path: &str) {
        if cfg!(windows) {
            Self::start("explorer", &[&format!("/select,{path}")]);
        } else if cfg!(target_os = "macos") {
            Self::start("open", &["-R", path]);
        } else if let Some(parent) = Path::new(path).parent() {
            Self::start("xdg-open", &[&parent.to_string_lossy()]);
        }
    }

    fn trash(&self, path: &Path) -> bool {
        #[cfg(target_os = "macos")]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            // the default asks Finder, which needs an automation permission
            let mut context = trash::TrashContext::default();
            context.set_delete_method(DeleteMethod::NsFileManager);
            context.delete(path).is_ok()
        }
        #[cfg(not(target_os = "macos"))]
        {
            trash::delete(path).is_ok()
        }
    }
}
