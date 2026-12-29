//! `src/main/wsl`: listing distributions and running fixed commands inside them. Only Windows has WSL; elsewhere
//! everything answers "not installed".

use crate::proc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DistroState {
    Running,
    Stopped,
    Installing,
    Converting,
    Uninstalling,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Distro {
    pub name: String,
    pub state: DistroState,
    pub version: u8,
    pub is_default: bool,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WslStatus {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_distro: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl WslStatus {
    pub fn available(distros: &[Distro]) -> Self {
        let visible = || distros.iter().filter(|d| !d.hidden);
        Self {
            available: true,
            default_distro: visible()
                .find(|d| d.is_default)
                .or_else(|| visible().next())
                .map(|d| d.name.clone()),
            reason: None,
            detail: None,
        }
    }
    pub fn unavailable(reason: &str, detail: Option<String>) -> Self {
        Self {
            available: false,
            default_distro: None,
            reason: Some(reason.into()),
            detail,
        }
    }
}

/// `wsl.exe -l -v` is UTF-16LE on older builds and UTF-8 when WSL_UTF8=1.
pub fn decode_output(buf: &[u8]) -> String {
    let utf16 = |b: &[u8]| {
        let (pairs, _) = b.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    let text = if buf.starts_with(&[0xff, 0xfe]) {
        utf16(&buf[2..])
    } else if buf.contains(&0) {
        utf16(buf)
    } else {
        String::from_utf8_lossy(buf).into_owned()
    };
    text.trim_start_matches('\u{feff}').replace('\0', "")
}

pub fn parse_list(text: &str) -> Vec<Distro> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .skip(1)
        .filter_map(|line| {
            let line = line.trim();
            let (is_default, line) = match line.strip_prefix('*') {
                Some(rest) => (true, rest.trim_start()),
                None => (false, line),
            };
            let (rest, version) = line.rsplit_once(char::is_whitespace)?;
            let version = match version {
                "1" => 1,
                "2" => 2,
                _ => return None,
            };
            let (name, state) = rest.trim_end().rsplit_once(char::is_whitespace)?;
            let name = name.trim_end().to_string();
            let state = match state {
                "Running" => DistroState::Running,
                "Stopped" => DistroState::Stopped,
                "Installing" => DistroState::Installing,
                "Converting" => DistroState::Converting,
                "Uninstalling" => DistroState::Uninstalling,
                _ => DistroState::Unknown,
            };
            let hidden = name.to_lowercase().starts_with("docker-desktop");
            Some(Distro {
                name,
                state,
                version,
                is_default,
                hidden,
            })
        })
        .collect()
}

pub fn exe_path() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{root}\\System32\\wsl.exe")
}

/// What the rest of the core needs from WSL; replaceable in tests.
pub trait Wsl: Send + Sync {
    /// Lists the distributions (never starts one).
    fn list(&self) -> (WslStatus, Vec<Distro>);
    /// Runs a fixed argv inside a distribution: exit code and stdout.
    fn exec(&self, distro: &str, argv: &[&str], timeout: Duration) -> (i32, String);
    /// Windows path -> path inside the distribution (honours custom automount roots).
    fn to_posix(&self, distro: &str, win_path: &str) -> Option<String>;
}

#[derive(Default)]
pub struct WslManager {
    posix: Mutex<HashMap<(String, String), String>>,
}

fn run(args: &[&str], timeout: Duration) -> proc::Output {
    let mut c = proc::command(&exe_path());
    c.args(args).env("WSL_UTF8", "1");
    proc::run(c, None, timeout)
}

impl Wsl for WslManager {
    fn list(&self) -> (WslStatus, Vec<Distro>) {
        let none = |reason: &str, detail| (WslStatus::unavailable(reason, detail), Vec::new());
        // ARCTRI_FAKE_WSL lets tests exercise the "WSL is not installed" path on a machine that has it.
        if std::env::var("ARCTRI_FAKE_WSL").as_deref() == Ok("missing")
            || !cfg!(windows)
            || !std::path::Path::new(&exe_path()).exists()
        {
            return none("not-installed", None);
        }
        let r = run(&["--list", "--verbose"], Duration::from_secs(15));
        let text = decode_output(&r.stdout);
        if !r.ok() {
            let err = decode_output(&r.stderr);
            let detail = if err.is_empty() { &text } else { &err };
            let detail: String = detail.trim().chars().take(300).collect();
            let low = detail.to_lowercase();
            let disabled = ["not enabled", "virtual machine platform", "wsl 2 requires"]
                .iter()
                .any(|m| low.contains(m));
            return none(if disabled { "disabled" } else { "error" }, Some(detail));
        }
        let distros = parse_list(&text);
        if distros.is_empty() {
            return none("no-distros", None);
        }
        (WslStatus::available(&distros), distros)
    }

    fn exec(&self, distro: &str, argv: &[&str], timeout: Duration) -> (i32, String) {
        let mut args = vec!["-d", distro, "--exec"];
        args.extend_from_slice(argv);
        let r = run(&args, timeout);
        (r.code, r.text())
    }

    fn to_posix(&self, distro: &str, win_path: &str) -> Option<String> {
        let key = (distro.to_string(), win_path.to_string());
        if let Some(hit) = self.posix.lock().unwrap().get(&key) {
            return Some(hit.clone());
        }
        let (code, out) = self.exec(
            distro,
            &["wslpath", "-u", win_path],
            Duration::from_secs(20),
        );
        let out = out.trim().to_string();
        if code != 0 || !out.starts_with('/') {
            return None;
        }
        self.posix.lock().unwrap().insert(key, out.clone());
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_in_both_encodings() {
        let text = "  NAME                   STATE           VERSION\r\n* Ubuntu 22.04           Running         2\r\n  docker-desktop         Stopped         2\r\n  old                    Frozen          1\r\n";
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        for buf in [text.as_bytes().to_vec(), utf16] {
            let list = parse_list(&decode_output(&buf));
            assert_eq!(list.len(), 3);
            assert_eq!(list[0].name, "Ubuntu 22.04");
            assert!(list[0].is_default && !list[0].hidden);
            assert!(list[1].hidden);
            assert_eq!((list[2].state, list[2].version), (DistroState::Unknown, 1));
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn says_not_installed_elsewhere() {
        let (status, list) = WslManager::default().list();
        assert_eq!(status.reason.as_deref(), Some("not-installed"));
        assert!(list.is_empty());
    }
}
