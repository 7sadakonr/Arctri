//! Pseudo-terminals: spawning, batching the output and holding the program back while the window is behind.
//!
//! The batching and back-pressure are those of `src/main/pty/data-pump.ts`: output is collected for up to 8 ms or
//! 64 KiB; while more than 2 MiB are unacknowledged nothing more is read, until the window is below 512 KiB.
//! Lengths are UTF-16 units, because that is what the window counts.

pub mod cleanup;

use crate::util::utf16_len;
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(8);
const MAX_BATCH: usize = 64 * 1024;
const HIGH: usize = 2 * 1024 * 1024;
const LOW: usize = 512 * 1024;
/// How long output still arriving after the program exited is waited for.
const DRAIN: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnOptions {
    pub file: String,
    pub args: Vec<String>,
    pub cwd: String,
    /// The whole environment of the program.
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    /// Names the terminal for a backend that outlives the app (the session id).
    pub tag: String,
}

pub struct PtyEvents {
    /// Batches of output, whole characters only, on the terminal's own thread.
    pub on_data: Box<dyn FnMut(String) + Send>,
    /// Runs once, after the last batch.
    pub on_exit: Box<dyn FnOnce(i64) + Send>,
}

pub trait PtyProcess: Send + Sync {
    fn pid(&self) -> u32;
    /// Never blocks.
    fn write(&self, data: &str);
    fn resize(&self, cols: u16, rows: u16);
    /// The window has drawn this many UTF-16 units.
    fn ack(&self, length: usize);
    fn kill(&self);
}

pub trait PtyBackend: Send + Sync {
    fn spawn(
        &self,
        options: SpawnOptions,
        events: PtyEvents,
    ) -> Result<Box<dyn PtyProcess>, String>;
}

/// Bytes sent to the window and not yet acknowledged.
#[derive(Default)]
pub struct Flow {
    state: Mutex<(usize, bool)>, // outstanding, closed
    changed: Condvar,
}

impl Flow {
    /// Counts a batch before it is handed over, so an ack that comes back at once is not lost.
    pub fn sent(&self, len: usize) {
        self.state.lock().unwrap().0 += len;
    }
    /// Holds the pump while the window is too far behind.
    pub fn wait(&self) {
        let mut s = self.state.lock().unwrap();
        if s.0 > HIGH {
            while s.0 >= LOW && !s.1 {
                s = self.changed.wait(s).unwrap();
            }
        }
    }
    pub fn ack(&self, len: usize) {
        let mut s = self.state.lock().unwrap();
        s.0 = s.0.saturating_sub(len);
        self.changed.notify_all();
    }
    pub fn close(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
}

/// Bytes to text across batch boundaries: an unfinished character waits for the next batch.
#[derive(Default)]
pub struct Utf8Stream {
    carry: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, mut bytes: Vec<u8>) -> String {
        if !self.carry.is_empty() {
            let mut joined = std::mem::take(&mut self.carry);
            joined.append(&mut bytes);
            bytes = joined;
        }
        let mut out = String::with_capacity(bytes.len());
        let mut rest = &bytes[..];
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    return out;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    out.push_str(&String::from_utf8_lossy(good));
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            rest = &bad[n..];
                        }
                        None => {
                            self.carry = bad.to_vec();
                            return out;
                        }
                    }
                }
            }
        }
    }

    pub fn finish(&mut self) -> String {
        if self.carry.is_empty() {
            return String::new();
        }
        self.carry.clear();
        '\u{fffd}'.to_string()
    }
}

enum Msg {
    Data(Vec<u8>),
    Exit(i64),
}

/// The terminals of this machine: ConPTY on Windows, a pseudo-terminal elsewhere.
pub struct NativeBackend;

struct NativePty {
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: mpsc::Sender<Vec<u8>>,
    killer: Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
    flow: Arc<Flow>,
    pid: u32,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.max(2),
        rows: rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl PtyBackend for NativeBackend {
    fn spawn(&self, o: SpawnOptions, events: PtyEvents) -> Result<Box<dyn PtyProcess>, String> {
        let fail = |e: &dyn std::fmt::Display| e.to_string();
        let pair = native_pty_system()
            .openpty(size(o.cols, o.rows))
            .map_err(|e| fail(&e))?;
        let mut cmd = CommandBuilder::new(&o.file);
        cmd.args(&o.args);
        cmd.cwd(&o.cwd);
        cmd.env_clear();
        for (k, v) in &o.env {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        // as node-pty does: a shell in a symlinked folder keeps the path it was started with
        #[cfg(unix)]
        cmd.env("PWD", &o.cwd);
        let mut reader = pair.master.try_clone_reader().map_err(|e| fail(&e))?;
        let mut writer = pair.master.take_writer().map_err(|e| fail(&e))?;
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| fail(&e))?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let pid = child.process_id().unwrap_or(0);
        let flow = Arc::new(Flow::default());

        // writing can block when the program does not read, so it has a thread of its own
        let (input, pending) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(data) = pending.recv() {
                if writer
                    .write_all(&data)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });

        // bounded, so a paused consumer stops the reads, and with them the program
        let (tx, rx) = mpsc::sync_channel::<Msg>(16);
        let exit_tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if tx.send(Msg::Data(buf[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let code = child.wait().map(|s| i64::from(s.exit_code())).unwrap_or(1);
            let _ = exit_tx.send(Msg::Exit(code));
        });

        let pump = flow.clone();
        std::thread::spawn(move || pump_output(rx, pump, events));

        Ok(Box::new(NativePty {
            master: Mutex::new(pair.master),
            input,
            killer: Mutex::new(killer),
            flow,
            pid,
        }))
    }
}

fn pump_output(rx: mpsc::Receiver<Msg>, flow: Arc<Flow>, mut events: PtyEvents) {
    let mut text = Utf8Stream::default();
    let mut exit: Option<i64> = None;
    let mut deliver = |s: String, flow: &Flow| {
        if !s.is_empty() {
            flow.sent(utf16_len(&s));
            (events.on_data)(s);
        }
    };
    loop {
        // after the exit, only what is already on its way is read
        let first = match exit {
            None => rx.recv().ok(),
            Some(_) => rx.recv_timeout(DRAIN).ok(),
        };
        let mut batch = match first {
            Some(Msg::Data(d)) => d,
            Some(Msg::Exit(code)) => {
                exit = Some(code);
                continue;
            }
            None => break,
        };
        let deadline = Instant::now() + INTERVAL;
        while batch.len() < MAX_BATCH {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Msg::Data(more)) => batch.extend(more),
                Ok(Msg::Exit(code)) => exit = Some(code),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        deliver(text.push(batch), &flow);
        if exit.is_none() {
            flow.wait();
        }
    }
    deliver(text.finish(), &flow);
    (events.on_exit)(exit.unwrap_or(1));
}

impl PtyProcess for NativePty {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn write(&self, data: &str) {
        let _ = self.input.send(data.as_bytes().to_vec());
    }
    fn resize(&self, cols: u16, rows: u16) {
        // fails only when the process is already gone
        let _ = self.master.lock().unwrap().resize(size(cols, rows));
    }
    fn ack(&self, length: usize) {
        self.flow.ack(length);
    }
    fn kill(&self) {
        let _ = self.killer.lock().unwrap().kill();
        self.flow.close();
    }
}

impl Drop for NativePty {
    fn drop(&mut self) {
        self.flow.close();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> SpawnOptions {
        SpawnOptions {
            file: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: "/".into(),
            env: BTreeMap::from([("PATH".into(), "/usr/bin:/bin".into())]),
            cols: 80,
            rows: 24,
            tag: "t".into(),
        }
    }

    type Events = mpsc::Receiver<Result<String, i64>>;

    fn start(script: &str) -> (Box<dyn PtyProcess>, Events) {
        let (tx, rx) = mpsc::channel();
        let exit = tx.clone();
        let pty = NativeBackend
            .spawn(
                sh(script),
                PtyEvents {
                    on_data: Box::new(move |d| drop(tx.send(Ok(d)))),
                    on_exit: Box::new(move |c| drop(exit.send(Err(c)))),
                },
            )
            .unwrap();
        (pty, rx)
    }

    #[test]
    fn delivers_output_then_exit_code() {
        let (_pty, rx) = start("printf สวัสดี; exit 3");
        let mut out = String::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Ok(d) => out.push_str(&d),
                Err(code) => {
                    assert_eq!(code, 3);
                    break;
                }
            }
        }
        assert_eq!(out, "สวัสดี");
    }

    #[test]
    fn a_symlinked_folder_keeps_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("/usr", &link).unwrap();
        let mut o = sh("pwd");
        o.cwd = link.to_str().unwrap().into();
        let (tx, rx) = mpsc::channel();
        let _pty = NativeBackend
            .spawn(
                o,
                PtyEvents {
                    on_data: Box::new(move |d| drop(tx.send(d))),
                    on_exit: Box::new(|_| {}),
                },
            )
            .unwrap();
        let mut out = String::new();
        while !out.contains('\n') {
            out.push_str(&rx.recv_timeout(Duration::from_secs(10)).unwrap());
        }
        assert_eq!(out.trim_end(), link.to_str().unwrap());
    }

    #[test]
    fn keeps_a_character_split_across_reads() {
        let mut s = Utf8Stream::default();
        let bytes = "ก😀".as_bytes();
        assert_eq!(s.push(bytes[..2].to_vec()), "");
        assert_eq!(s.push(bytes[2..5].to_vec()), "ก");
        assert_eq!(s.push(bytes[5..].to_vec()), "😀");
        assert_eq!(s.push(vec![0xff, b'a']), "\u{fffd}a");
        assert_eq!(s.push(vec![0xe0]), "");
        assert_eq!(s.finish(), "\u{fffd}");
    }

    #[test]
    fn counts_an_ack_that_arrives_during_delivery() {
        let flow = Flow::default();
        flow.sent(HIGH + 1);
        flow.ack(HIGH + 1);
        flow.wait();
        assert_eq!(flow.state.lock().unwrap().0, 0);
    }

    #[test]
    fn an_ack_of_everything_resumes_and_a_late_one_counts_nothing() {
        let flow = Flow::default();
        flow.sent(HIGH + 1);
        flow.ack(usize::MAX);
        flow.wait();
        flow.ack(200);
        flow.sent(1);
        assert_eq!(flow.state.lock().unwrap().0, 1);
    }

    #[test]
    fn pauses_without_acks_and_resumes_with_them() {
        let (pty, rx) = start("head -c 8000000 /dev/zero; sleep 5");
        let mut got = 0;
        while let Ok(Ok(d)) = rx.recv_timeout(Duration::from_millis(500)) {
            got += d.len();
        }
        assert!(
            got > HIGH && got < HIGH + MAX_BATCH * 2,
            "paused after {got}"
        );
        pty.ack(got);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        pty.kill();
    }

    #[test]
    fn writing_to_a_program_that_does_not_read_returns_at_once() {
        let (pty, _rx) = start("sleep 3");
        let at = Instant::now();
        for _ in 0..64 {
            pty.write(&"x".repeat(100_000));
        }
        assert!(at.elapsed() < Duration::from_secs(2));
        pty.kill();
    }
}
