//! `src/main/shell/wt-settings.ts`: the profiles Windows Terminal shows, in its order.

use crate::types::{EnvRef, Integration, ShellKind, ShellProfile};
use serde_json::Value;
use std::path::PathBuf;

/// Removes comments and trailing commas without touching anything inside strings.
pub fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    // position in `out` of a comma that may turn out to be a trailing one
    let mut comma: Option<usize> = None;
    while i < n {
        let c = chars[i];
        if c == '"' {
            comma = None;
            let mut j = i + 1;
            while j < n && chars[j] != '"' {
                j += if chars[j] == '\\' { 2 } else { 1 };
            }
            out.extend(&chars[i..(j + 1).min(n)]);
            i = j + 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < n && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i = (i + 2).min(n);
        } else {
            if c == ',' {
                comma = Some(out.len());
            } else if c == '}' || c == ']' {
                if let Some(at) = comma.take() {
                    out.remove(at);
                }
            } else if !c.is_whitespace() {
                comma = None;
            }
            out.push(c);
            i += 1;
        }
    }
    out
}

pub struct WtSettings {
    pub profiles: Vec<Value>,
    pub default_guid: Option<String>,
}

pub fn parse_wt_settings(text: &str) -> Option<WtSettings> {
    let json: Value =
        serde_json::from_str(&strip_jsonc(text.trim_start_matches('\u{feff}'))).ok()?;
    let raw = match &json["profiles"] {
        Value::Array(a) => a,
        other => other["list"].as_array()?,
    };
    Some(WtSettings {
        profiles: raw.iter().filter(|p| p.is_object()).cloned().collect(),
        default_guid: json["defaultProfile"].as_str().map(String::from),
    })
}

/// Splits a Windows command line into its program and arguments (double quotes group words).
pub fn split_commandline(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        if let Some(quoted) = rest.strip_prefix('"') {
            if let Some(end) = quoted.find('"') {
                out.push(quoted[..end].to_string());
                rest = quoted[end + 1..].trim_start();
                continue;
            }
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        out.push(rest[..end].to_string());
        rest = rest[end..].trim_start();
    }
    out
}

fn expand_env(s: &str) -> String {
    let parts: Vec<&str> = s.split('%').collect();
    let mut out = parts[0].to_string();
    let mut i = 1;
    while i < parts.len() {
        match (parts.get(i), parts.get(i + 1)) {
            (Some(name), Some(after)) if !name.is_empty() => {
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => out.push_str(&format!("%{name}%")),
                }
                out.push_str(after);
                i += 2;
            }
            (Some(part), _) => {
                out.push('%');
                out.push_str(part);
                i += 1;
            }
            _ => break,
        }
    }
    out
}

fn base_name(p: &str) -> String {
    p.rsplit(['\\', '/']).next().unwrap_or(p).to_lowercase()
}

/// Lower-case letters and digits only, so "Ubuntu22.04LTS" and "Ubuntu-22.04" compare alike.
pub fn normalize_distro(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

const GUID_PS5: &str = "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}";
const GUID_CMD: &str = "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}";

#[derive(Debug, Default)]
pub struct WtResult {
    /// Windows profiles, in Windows Terminal order.
    pub windows: Vec<ShellProfile>,
    /// Lower-cased ids (including `wsl:<distro>`) in Windows Terminal order.
    pub order: Vec<String>,
    pub default_id: Option<String>,
}

/// The distribution named by a Store package source `<Publisher>.<Distro>_<13 letters or digits>`.
fn appx_distro(source: &str) -> Option<&str> {
    let (name, hash) = source.rsplit_once('_')?;
    if hash.len() != 13 || !hash.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let (publisher, distro) = name.split_once('.')?;
    (!publisher.is_empty() && !distro.is_empty()).then_some(distro)
}

pub fn map_wt_profiles(
    wt: &WtSettings,
    known: &[ShellProfile],
    git_bash: &dyn Fn() -> Option<String>,
) -> WtResult {
    let mut r = WtResult::default();
    for p in &wt.profiles {
        if p["hidden"].as_bool() == Some(true) {
            continue;
        }
        let guid = p["guid"].as_str();
        let name = p["name"].as_str();
        let source = p["source"].as_str();
        let cmdline = p["commandline"]
            .as_str()
            .map(|c| split_commandline(&expand_env(c)))
            .unwrap_or_default();
        let exe = cmdline.first().map(|c| base_name(c)).unwrap_or_default();
        let mut add = |id: String, profile: Option<ShellProfile>| {
            let low = id.to_lowercase();
            if r.order.contains(&low) {
                return;
            }
            r.order.push(low);
            r.windows.extend(profile);
            if guid.is_some() && guid == wt.default_guid.as_deref() {
                r.default_id = Some(id);
            }
        };
        let wsl_distro = if source == Some("Windows.Terminal.Wsl") {
            name.map(String::from)
        } else if exe == "wsl.exe" || exe == "wsl" {
            cmdline
                .iter()
                .position(|a| a == "-d" || a == "--distribution")
                .and_then(|i| cmdline.get(i + 1).cloned())
        } else {
            None
        };
        if let Some(d) = wsl_distro.filter(|d| !d.is_empty()) {
            add(format!("wsl:{d}"), None);
            continue;
        }
        // A distribution installed from the Store: which one it starts is only known once WSL has listed them.
        if let Some(distro) = source
            .filter(|s| !s.starts_with("Windows.Terminal."))
            .and_then(appx_distro)
        {
            add(format!("wslapp:{}", normalize_distro(distro)), None);
            continue;
        }
        let known_id = if source == Some("Windows.Terminal.PowershellCore") || exe == "pwsh.exe" {
            Some("pwsh")
        } else if guid == Some(GUID_PS5) || exe == "powershell.exe" {
            Some("powershell")
        } else if guid == Some(GUID_CMD) || exe == "cmd.exe" {
            Some("cmd")
        } else {
            None
        };
        if let Some(id) = known_id {
            if let Some(k) = known.iter().find(|k| k.id == id) {
                add(id.to_string(), Some(k.clone()));
            }
            continue;
        }
        let label = name.or(guid).unwrap_or("Shell").to_string();
        let other = |id: String, executable: String, args: Vec<String>| ShellProfile {
            id,
            label: label.clone(),
            env: EnvRef::Windows,
            shell: ShellKind::Other,
            executable,
            args: Some(args),
            auto_shell: false,
            integration: Integration::None,
        };
        if source == Some("Git") {
            if let Some(bash) = git_bash() {
                let args = vec!["--login".into(), "-i".into()];
                add("gitbash".into(), Some(other("gitbash".into(), bash, args)));
            }
            continue;
        }
        if let Some((first, rest)) = cmdline.split_first() {
            let id = format!("wt:{}", guid.unwrap_or(&label));
            add(id.clone(), Some(other(id, first.clone(), rest.to_vec())));
        }
    }
    r
}

fn settings_files() -> Vec<PathBuf> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    let package = |name: &str| {
        local
            .join("Packages")
            .join(name)
            .join("LocalState")
            .join("settings.json")
    };
    vec![
        package("Microsoft.WindowsTerminal_8wekyb3d8bbwe"),
        package("Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe"),
        local
            .join("Microsoft")
            .join("Windows Terminal")
            .join("settings.json"),
    ]
}

fn find_git_bash() -> Option<String> {
    let dirs = [
        std::env::var_os("ProgramFiles").map(PathBuf::from),
        std::env::var_os("ProgramFiles(x86)").map(PathBuf::from),
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs")),
    ];
    dirs.into_iter()
        .flatten()
        .map(|d| d.join("Git").join("bin").join("bash.exe"))
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
}

/// `None` when Windows Terminal is not installed or its settings cannot be read.
pub fn load_windows_terminal_profiles(base: &[ShellProfile]) -> Option<WtResult> {
    settings_files()
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .filter_map(|t| parse_wt_settings(&t))
        .map(|wt| map_wt_profiles(&wt, base, &find_git_bash))
        .find(|r| !r.order.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_comments_and_trailing_commas_outside_strings() {
        let text = "{ // c\n \"a\": \"//x,]\", /* b */ \"l\": [1, 2, ], }";
        let v: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(v["a"], "//x,]");
        assert_eq!(v["l"], serde_json::json!([1, 2]));
    }

    #[test]
    fn maps_profiles_in_terminal_order() {
        let text = r#"{ "defaultProfile": "{u}", "profiles": { "list": [
            { "guid": "{g}", "name": "Git Bash", "source": "Git" },
            { "guid": "{u}", "name": "Ubuntu", "source": "Windows.Terminal.Wsl" },
            { "guid": "{h}", "name": "x", "hidden": true },
            { "guid": "{s}", "name": "Store", "source": "CanonicalGroupLimited.Ubuntu22.04LTS_79rhkp1fndgsc" },
            { "guid": "{d}", "name": "Deb", "commandline": "wsl.exe -d Debian" },
            { "name": "Node", "commandline": "\"C:\\n od\\node.exe\" -i" }
        ] } }"#;
        let wt = parse_wt_settings(text).unwrap();
        let r = map_wt_profiles(&wt, &[], &|| Some("bash.exe".into()));
        assert_eq!(
            r.order,
            [
                "gitbash",
                "wsl:ubuntu",
                "wslapp:ubuntu2204lts",
                "wsl:debian",
                "wt:node"
            ]
        );
        assert_eq!(r.default_id.as_deref(), Some("wsl:Ubuntu"));
        assert_eq!(r.windows[1].executable, "C:\\n od\\node.exe");
        assert_eq!(r.windows[1].args.as_deref(), Some(&["-i".to_string()][..]));
    }
}
