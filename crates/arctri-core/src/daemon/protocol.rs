//! One JSON message per line, between the app and the background process that holds its terminals.

use crate::pty::SpawnOptions;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// Bumped when a message changes in a way an older side cannot understand.
pub const PROTOCOL: u32 = 2;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum ToDaemon {
    Hello {
        token: String,
        protocol: u32,
    },
    Spawn {
        rid: u64,
        opts: SpawnOptions,
    },
    Write {
        sid: String,
        data: String,
    },
    Resize {
        sid: String,
        cols: u16,
        rows: u16,
    },
    /// The window has drawn this much of a terminal's output.
    Ack {
        sid: String,
        length: usize,
    },
    Kill {
        sid: String,
    },
    Forget {
        sid: String,
    },
    /// What the app keeps about a session; the daemon never looks inside.
    Meta {
        sid: String,
        meta: Value,
    },
    List {
        rid: u64,
    },
    /// Follow a terminal the daemon holds: its screen comes first, then the output after it.
    Attach {
        rid: u64,
        sid: String,
    },
    /// Ends every terminal and the daemon.
    Shutdown {
        rid: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub sid: String,
    pub pid: u32,
    pub meta: Value,
    pub exit: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum FromDaemon {
    Hello {
        refused: Option<String>,
        pid: u32,
    },
    Spawned {
        rid: u64,
        pid: u32,
    },
    Failed {
        rid: u64,
        message: String,
    },
    Data {
        sid: String,
        data: String,
    },
    Exit {
        sid: String,
        code: i64,
    },
    List {
        rid: u64,
        sessions: Vec<Row>,
    },
    /// `screen` is `None` when there is no such terminal.
    Attached {
        rid: u64,
        sid: String,
        screen: Option<String>,
        pid: u32,
    },
    Done {
        rid: u64,
    },
}

pub fn send(out: &mut impl Write, message: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    out.write_all(&line)
}

/// The next message; a broken line is skipped. `None` at the end of the stream.
pub fn receive<T: serde::de::DeserializeOwned>(input: &mut impl BufRead) -> Option<T> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        if let Ok(message) = serde_json::from_slice(&line) {
            return Some(message);
        }
    }
}

/// Where the daemon of one user-data folder listens. Kept short: a socket path is limited to about 100 characters.
pub fn endpoint(user_data: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    // SAFETY: getuid cannot fail and touches no memory
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("arctri-{uid}"));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if std::fs::symlink_metadata(&dir)?.uid() != uid {
        return Err(std::io::Error::other("the socket folder is not ours"));
    }
    // FNV-1a: the same in every build, so an updated app finds the daemon of the old one
    let id = user_data
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        });
    Ok(dir.join(format!("{id:016x}-rs.sock")))
}
