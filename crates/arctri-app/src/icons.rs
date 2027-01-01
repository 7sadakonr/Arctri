//! The pictures with their own shapes: file types (Material Icon Theme) and the agents' logos, served next to the
//! lucide set. Which icon a file gets follows `src/renderer/lib/file-icon.ts`.
use gpui::{AssetSource, SharedString};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

include!(concat!(env!("OUT_DIR"), "/file_icons.rs"));

const AGENTS: [(&str, &[u8]); 3] = [
    (
        "claude-code.svg",
        include_bytes!("../assets/agents/claude-code.svg"),
    ),
    ("codex.svg", include_bytes!("../assets/agents/codex.svg")),
    (
        "antigravity.svg",
        include_bytes!("../assets/agents/antigravity.svg"),
    ),
];

/// Lucide draws outlines; a pinned tab shows its pin filled.
const PIN_FILLED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="black" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/></svg>"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IconMap {
    file: String,
    folder: String,
    folder_open: String,
    ext: HashMap<String, String>,
    names: HashMap<String, String>,
    dirs: HashMap<String, String>,
    dirs_open: HashMap<String, String>,
}

static MAP: LazyLock<IconMap> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/renderer/lib/file-icon-map.json"))
        .expect("the icon map")
});

/// Name of the icon for a file or folder, chosen like VS Code does.
fn icon_name(name: &str, is_dir: bool, open: bool) -> &'static str {
    let m = &*MAP;
    let lower = name.to_lowercase();
    if is_dir {
        let (own, plain) = if open {
            (&m.dirs_open, &m.folder_open)
        } else {
            (&m.dirs, &m.folder)
        };
        return own.get(&lower).unwrap_or(plain);
    }
    if let Some(icon) = m.names.get(&lower) {
        return icon;
    }
    // longest extension first: "a.test.ts" -> "test.ts" -> "ts"
    lower
        .match_indices('.')
        .find_map(|(i, _)| m.ext.get(&lower[i + 1..]))
        .unwrap_or(&m.file)
}

/// The asset path of that icon, for `gpui::img`, which keeps its colours.
pub fn file_icon(name: &str, is_dir: bool, open: bool) -> SharedString {
    format!("file-icons/{}.svg", icon_name(name, is_dir, open)).into()
}

/// Our own pictures first, then everything gpui-component draws with.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path == "icons/pin-filled.svg" {
            return Ok(Some(Cow::Borrowed(PIN_FILLED)));
        }
        let table = match path.split_once('/') {
            Some(("file-icons", name)) => Some((FILE_ICONS, name)),
            Some(("agents", name)) => Some((&AGENTS[..], name)),
            _ => None,
        };
        match table {
            Some((table, name)) => Ok(table
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, bytes)| Cow::Borrowed(*bytes))),
            None => gpui_kit_assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        gpui_kit_assets::AllAssets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str) -> &'static str {
        icon_name(n, false, false)
    }

    #[test]
    fn chooses_like_the_renderer() {
        assert_ne!(name("package.json"), name("other.json"));
        assert_ne!(name("a.test.ts"), name("a.ts"));
        assert_eq!(name("README.MD"), name("readme.md"));
        assert_eq!(name("zzz.unknownext"), "file");
        assert_ne!(icon_name("src", true, true), icon_name("src", true, false));
        assert_eq!(icon_name("constructor", true, false), "folder");
        assert_eq!(name("toString"), "file");
    }

    #[test]
    fn every_icon_the_map_names_is_embedded() {
        let m = &*MAP;
        let all = [&m.file, &m.folder, &m.folder_open]
            .into_iter()
            .chain(m.ext.values())
            .chain(m.names.values())
            .chain(m.dirs.values())
            .chain(m.dirs_open.values());
        for icon in all {
            let path = format!("file-icons/{icon}.svg");
            assert!(Assets.load(&path).unwrap().is_some(), "{path} is missing");
        }
        for (agent, _) in AGENTS {
            assert!(Assets.load(&format!("agents/{agent}")).unwrap().is_some());
        }
    }
}
