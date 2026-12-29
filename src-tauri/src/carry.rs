//! What the Electron app kept in the page's web storage (the workspace that was in front, and each workspace's side
//! panel), carried into the new window once. Chromium keeps it in a LevelDB under the profile; it is read from a copy,
//! so the Electron app's files stay as they are.

use rusty_leveldb::{LdbIterator, Options, DB};
use std::path::Path;

/// The keys the page keeps (`src/renderer/stores/spaces.ts`).
const KEYS: [&str; 2] = ["arctri.lastSpace", "arctri.spaceUi"];
/// Written once a window has had the values, so a later run does not bring old ones back.
const DONE: &str = "web-storage-carried";

/// A script that gives the page the Electron app's values where it has none of its own. `None` when there is nothing
/// to carry, or it has been carried.
pub fn script(user_data: &Path) -> Option<String> {
    if user_data.join(DONE).exists() {
        return None;
    }
    let items = match read(&user_data.join("Local Storage").join("leveldb")) {
        Ok(items) if !items.is_empty() => items,
        Ok(_) => return None,
        Err(why) => {
            eprintln!("could not read the web storage of the earlier Arctri: {why}");
            return None;
        }
    };
    let items = serde_json::to_string(&items).ok()?;
    Some(format!(
        "try {{ for (const [k, v] of {items}) if (localStorage.getItem(k) === null) localStorage.setItem(k, v); }} catch {{}}"
    ))
}

/// The page has started, so it has the values.
pub fn done(user_data: &Path) {
    if user_data.join("Local Storage").is_dir() && !user_data.join(DONE).exists() {
        let _ = std::fs::write(user_data.join(DONE), "");
    }
}

fn read(dir: &Path) -> Result<Vec<(String, String)>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let copy = std::env::temp_dir().join(format!("arctri-web-storage-{}", std::process::id()));
    let result = copy_files(dir, &copy)
        .map_err(|e| e.to_string())
        .and_then(|()| entries(&copy));
    let _ = std::fs::remove_dir_all(&copy);
    result
}

fn copy_files(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        // the lock belongs to whoever has the original open
        if entry.file_type()?.is_file() && entry.file_name() != "LOCK" {
            std::fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn entries(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let options = Options {
        create_if_missing: false,
        ..Options::default()
    };
    let mut db = DB::open(dir, options).map_err(|e| e.to_string())?;
    let mut iter = db.new_iter().map_err(|e| e.to_string())?;
    let mut found: Vec<(String, String)> = Vec::new();
    while let Some((key, value)) = iter.next() {
        // `_<origin>\0<format><key>`; the built app's origin is `file://`
        let Some(rest) = key.strip_prefix(b"_file://") else {
            continue;
        };
        let Some(at) = rest.iter().position(|b| *b == 0) else {
            continue;
        };
        if let (Some(name), Some(value)) = (decode(&rest[at + 1..]), decode(&value)) {
            if KEYS.contains(&name.as_str()) {
                found.push((name, value));
            }
        }
    }
    Ok(found)
}

/// Chromium's strings in this store: a byte saying the encoding, 0 for UTF-16 and 1 for Latin-1, then the text.
fn decode(bytes: &[u8]) -> Option<String> {
    let (format, text) = bytes.split_first()?;
    match format {
        0 => String::from_utf16(
            &text
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        )
        .ok(),
        1 => Some(text.iter().map(|&b| char::from(b)).collect()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_the_pages_keys_once() {
        let dir = std::env::temp_dir().join(format!("arctri-carry-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = dir.join("Local Storage").join("leveldb");
        std::fs::create_dir_all(&store).unwrap();
        {
            let mut db = DB::open(&store, Options::default()).unwrap();
            db.put(b"VERSION", b"1").unwrap();
            db.put(b"_file://\0\x01arctri.lastSpace", b"\x01\"abc\"")
                .unwrap();
            let thai: Vec<u8> = std::iter::once(0)
                .chain("ก".encode_utf16().flat_map(u16::to_le_bytes))
                .collect();
            db.put(b"_file://\0\x01arctri.spaceUi", &thai).unwrap();
            db.put(b"_file://\0\x01other", b"\x01x").unwrap();
            db.put(b"_http://localhost\0\x01arctri.lastSpace", b"\x01dev")
                .unwrap();
            db.flush().unwrap();
        }
        assert_eq!(
            read(&store).unwrap(),
            [
                ("arctri.lastSpace".to_string(), "\"abc\"".to_string()),
                ("arctri.spaceUi".to_string(), "ก".to_string()),
            ]
        );
        assert!(script(&dir).unwrap().contains("arctri.lastSpace"));
        done(&dir);
        assert_eq!(script(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
