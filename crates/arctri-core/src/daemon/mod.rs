//! The background process (`src/main/daemon`): the app starts its own executable again with `--arctri-daemon`, and
//! that copy holds the terminals so they keep running when the app is closed. It shows nothing.
//!
//! The app's `main` must hand over to [`run`] before doing anything else when it gets [`DAEMON_FLAG`].
//! macOS and Linux only; on Windows the terminals run inside the app.

pub mod client;
pub mod protocol;
mod screen;
mod server;

use crate::pty::NativeBackend;
pub use client::Client;
use client::Refusal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DAEMON_FLAG: &str = "--arctri-daemon";

#[derive(Serialize, Deserialize)]
struct DaemonFile {
    token: String,
    endpoint: PathBuf,
}

fn log(user_data: &Path, message: &str) {
    let line = format!("{} {message}\n", crate::log::iso_now());
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(user_data.join("daemon.log"));
    // a log is a convenience
    let _ = file.and_then(|mut f| f.write_all(line.as_bytes()));
}

/// The daemon itself. Returns the exit code of the process, once there is nothing left to hold.
pub fn run() -> i32 {
    let take = |name: &str| {
        let value = std::env::var(name).unwrap_or_default();
        // the token is a secret: nothing started from here may inherit it
        std::env::remove_var(name);
        value
    };
    let user_data = PathBuf::from(take("ARCTRI_DAEMON_USERDATA"));
    let endpoint = PathBuf::from(take("ARCTRI_DAEMON_ENDPOINT"));
    let token = take("ARCTRI_DAEMON_TOKEN");
    let idle = take("ARCTRI_DAEMON_IDLE_MS").parse().unwrap_or(60_000);
    if user_data.as_os_str().is_empty() || endpoint.as_os_str().is_empty() || token.is_empty() {
        return 2;
    }
    let _ = std::env::set_current_dir(crate::util::home_dir());
    let listening = || {
        log(
            &user_data,
            &format!("listening, pid {}", std::process::id()),
        )
    };
    let served = server::Server::serve(
        Arc::new(NativeBackend),
        token,
        &endpoint,
        Duration::from_millis(idle),
        listening,
    );
    match served {
        Ok(()) => {
            log(&user_data, "ending: nothing left to hold");
            0
        }
        Err(e) => {
            log(&user_data, &format!("could not listen: {e}"));
            3
        }
    }
}

pub struct Connect<'a> {
    pub user_data: &'a Path,
    /// The program that becomes the daemon and its arguments (this executable and [`DAEMON_FLAG`]).
    pub command: &'a [String],
    pub idle_ms: Option<String>,
}

/// Finds the daemon that holds this profile's terminals, or starts one. When anything goes wrong the app runs its
/// terminals itself; the reason is the error.
pub fn connect(o: &Connect) -> Result<Client, String> {
    let file = o.user_data.join("daemon.json");
    let endpoint = protocol::endpoint(o.user_data).map_err(|e| e.to_string())?;
    let known: Option<DaemonFile> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if let Some(known) = known {
        match Client::connect(&endpoint, &known.token) {
            Ok(client) => return Ok(client),
            Err(Refusal::Refused(why)) => {
                return Err(format!(
                    "a background process is running but will not talk to this version: {why}"
                ))
            }
            // a file left by one that ended is no reason to stop
            Err(Refusal::Nobody) => {}
        }
    }
    let token = crate::util::hex(&crate::util::random_bytes::<24>());
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut f| {
            let content = json!({ "token": token, "endpoint": endpoint });
            f.write_all(content.to_string().as_bytes())
        });
    written.map_err(|e| e.to_string())?;
    let (program, args) = o.command.split_first().ok_or("no command to start it")?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env("ARCTRI_DAEMON_USERDATA", o.user_data)
        .env("ARCTRI_DAEMON_ENDPOINT", &endpoint)
        .env("ARCTRI_DAEMON_TOKEN", &token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // signals sent to the app's group do not reach it
        .process_group(0);
    if let Some(ms) = &o.idle_ms {
        command.env("ARCTRI_DAEMON_IDLE_MS", ms);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(client) = Client::connect(&endpoint, &token) {
            return Ok(client);
        }
    }
    Err("the background process did not answer in time".into())
}

#[cfg(test)]
pub(crate) mod tests;
