//! `preferences.json` in the data folder, the file `electron-store` wrote: one JSON object of named values.
//! Keys this version does not know are kept.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Store {
    file: PathBuf,
    data: Mutex<Map<String, Value>>,
}

impl Store {
    pub fn open(user_data: &Path) -> Self {
        let file = user_data.join("preferences.json");
        let data = match std::fs::read(&file) {
            Ok(bytes) => match serde_json::from_slice::<Map<String, Value>>(&bytes) {
                Ok(map) => map,
                Err(_) => {
                    // unreadable: keep it aside instead of writing over it
                    let _ = std::fs::copy(&file, file.with_extension("json.corrupt"));
                    Map::new()
                }
            },
            Err(_) => Map::new(),
        };
        Self {
            file,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.data.lock().unwrap().get(key).cloned()
    }

    pub fn get_as<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_value(self.get(key)?).ok()
    }

    pub fn set(&self, key: &str, value: impl serde::Serialize) -> std::io::Result<()> {
        let value = serde_json::to_value(value)?;
        let mut data = self.data.lock().unwrap();
        data.insert(key.to_string(), value);
        let text = serde_json::to_string_pretty(&*data)?;
        crate::util::write_atomic(&self.file, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_unknown_keys_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("preferences.json"),
            r#"{"__internal__":{"x":1},"prefs":{"theme":"light"}}"#,
        )
        .unwrap();
        let s = Store::open(dir.path());
        s.set("wslZsh", json!({ "Ubuntu": true })).unwrap();
        let again = Store::open(dir.path());
        assert_eq!(again.get("__internal__"), Some(json!({ "x": 1 })));
        assert_eq!(again.get("prefs"), Some(json!({ "theme": "light" })));
        assert_eq!(again.get("wslZsh"), Some(json!({ "Ubuntu": true })));
    }

    #[test]
    fn a_broken_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("preferences.json"), "{oops").unwrap();
        let s = Store::open(dir.path());
        assert_eq!(s.get("prefs"), None);
        assert!(dir.path().join("preferences.json.corrupt").exists());
    }
}
