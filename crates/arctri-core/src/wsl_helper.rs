//! `src/main/env-query/wsl-helper.ts`: one long-lived `sh` per distribution. Requests carry only fixed operation
//! names and base64 data, so nothing a user types is ever executed. Only reachable on Windows.

use crate::util::{b64_decode_text, b64_encode};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Pending = Arc<Mutex<HashMap<u64, Sender<String>>>>;

#[derive(Default)]
struct State {
    proc: Option<(Child, ChildStdin, Pending)>,
    seq: u64,
    starts: Vec<Instant>,
}

pub struct WslHelper {
    distro: String,
    login: bool,
    script: PathBuf,
    state: Mutex<State>,
}

impl WslHelper {
    pub fn new(distro: &str, login: bool, resources: &std::path::Path) -> Self {
        Self {
            distro: distro.to_string(),
            login,
            script: resources.join("shell-integration").join("wsl-helper.sh"),
            state: Mutex::default(),
        }
    }

    fn start(&self, state: &mut State) -> Option<()> {
        if let Some((child, _, _)) = &mut state.proc {
            if matches!(child.try_wait(), Ok(None)) {
                return Some(());
            }
            state.proc = None;
        }
        // restarted if it dies, at most three times a minute
        state
            .starts
            .retain(|t| t.elapsed() < Duration::from_secs(60));
        if state.starts.len() >= 3 {
            return None;
        }
        state.starts.push(Instant::now());
        let script = std::fs::read_to_string(&self.script).ok()?;
        let mut cmd = crate::proc::command(&crate::wsl::exe_path());
        cmd.args(["-d", &self.distro, "--exec", "bash"])
            .arg(if self.login { "-lc" } else { "-c" })
            .arg("eval \"$(printf %s \"$0\" | base64 -d)\"")
            .arg(b64_encode(script.as_bytes()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().ok()?;
        let stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let pending = Pending::default();
        let waiting = pending.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some((id, data)) = line.split_once('\t') else {
                    continue;
                };
                let Ok(id) = id.parse::<u64>() else { continue };
                if let Some(tx) = waiting.lock().unwrap().remove(&id) {
                    let _ = tx.send(b64_decode_text(data));
                }
            }
            // gone: whoever still waits gets nothing
            waiting.lock().unwrap().clear();
        });
        state.proc = Some((child, stdin, pending));
        Some(())
    }

    /// The decoded output, or `None` on timeout or when the helper is unavailable.
    pub fn request(&self, op: &str, args: &[&str], timeout: Duration) -> Option<String> {
        let (rx, id, pending) = {
            let mut state = self.state.lock().unwrap();
            self.start(&mut state)?;
            state.seq += 1;
            let id = state.seq;
            let (_, stdin, pending) = state.proc.as_mut()?;
            // an empty field would be collapsed by `read` and shift the later ones: '=' decodes to empty
            let arg = |i: usize| match args.get(i) {
                Some(a) if !a.is_empty() => b64_encode(a.as_bytes()),
                _ => "=".to_string(),
            };
            let line = format!("{id}\t{op}\t{}\t{}\t{}\n", arg(0), arg(1), arg(2));
            let (tx, rx) = channel();
            pending.lock().unwrap().insert(id, tx);
            stdin.write_all(line.as_bytes()).ok()?;
            (rx, id, pending.clone())
        };
        let out = rx.recv_timeout(timeout).ok();
        pending.lock().unwrap().remove(&id);
        out
    }
}

impl Drop for WslHelper {
    fn drop(&mut self) {
        if let Some((mut child, _, _)) = self.state.lock().unwrap().proc.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
