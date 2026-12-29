//! PTY shared by the two UI experiments, with the batching and back-pressure of `src/main/pty/data-pump.ts`.
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(8);
const MAX_BATCH: usize = 64 * 1024;
const HIGH: usize = 2 * 1024 * 1024;
const LOW: usize = 512 * 1024;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

pub struct SpawnOptions {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

/// Bytes sent to the UI and not yet acknowledged.
#[derive(Default)]
struct Flow {
    state: Mutex<(usize, bool)>, // outstanding, closed
    changed: Condvar,
}

impl Flow {
    /// Counts a batch before it is handed over, so an ack that comes back at once is not lost.
    fn sent(&self, len: usize) {
        self.state.lock().unwrap().0 += len;
    }
    /// Holds the pump while the UI is too far behind.
    fn wait(&self) {
        let mut s = self.state.lock().unwrap();
        if s.0 > HIGH {
            while s.0 >= LOW && !s.1 {
                s = self.changed.wait(s).unwrap();
            }
        }
    }
    fn ack(&self, len: usize) {
        let mut s = self.state.lock().unwrap();
        s.0 = s.0.saturating_sub(len);
        self.changed.notify_all();
    }
    fn close(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
}

pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    flow: Arc<Flow>,
    pid: Option<u32>,
}

impl Pty {
    /// `on_data` runs on its own thread with batches of output; the UI must `ack` their length once drawn.
    /// `on_exit` runs after the last batch.
    pub fn spawn(
        o: SpawnOptions,
        mut on_data: impl FnMut(Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce(u32) + Send + 'static,
    ) -> Result<Self, Error> {
        let pair = native_pty_system().openpty(size(o.cols, o.rows))?;
        let mut cmd = CommandBuilder::new(o.program);
        cmd.args(o.args);
        if let Some(cwd) = o.cwd {
            cmd.cwd(cwd);
        }
        for (k, v) in o.env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let pid = child.process_id();
        let mut reader = pair.master.try_clone_reader()?;
        let flow = Arc::new(Flow::default());
        // the channel is bounded so a paused consumer stops the reads, and with them the program
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(16);
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let pump = flow.clone();
        std::thread::spawn(move || {
            while let Ok(mut batch) = rx.recv() {
                let deadline = Instant::now() + INTERVAL;
                while batch.len() < MAX_BATCH {
                    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(more) => batch.extend(more),
                        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
                    }
                }
                pump.sent(batch.len());
                on_data(batch);
                pump.wait();
            }
            on_exit(child.wait().map(|s| s.exit_code()).unwrap_or(1));
        });
        Ok(Self {
            writer: pair.master.take_writer()?,
            master: pair.master,
            killer,
            flow,
            pid,
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        self.writer.write_all(data)?;
        Ok(self.writer.flush()?)
    }
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), Error> {
        Ok(self.master.resize(size(cols.max(2), rows.max(1)))?)
    }
    pub fn ack(&self, len: usize) {
        self.flow.ack(len);
    }
    pub fn kill(&mut self) {
        let _ = self.killer.kill();
        self.flow.close();
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.kill();
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols,
        rows,
        pixel_width: 0,
        pixel_height: 0,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> SpawnOptions {
        SpawnOptions {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: None,
            env: vec![],
            cols: 80,
            rows: 24,
        }
    }

    #[test]
    fn delivers_output_then_exit_code() {
        let (tx, rx) = mpsc::channel();
        let exit = tx.clone();
        let _pty = Pty::spawn(
            sh("printf สวัสดี; exit 3"),
            move |d| tx.send(Ok(d)).unwrap(),
            move |c| exit.send(Err(c)).unwrap(),
        )
        .unwrap();
        let mut out = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Ok(d) => out.extend(d),
                Err(code) => {
                    assert_eq!(code, 3);
                    break;
                }
            }
        }
        assert_eq!(String::from_utf8(out).unwrap(), "สวัสดี");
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
    fn pauses_without_acks_and_resumes_with_them() {
        let (tx, rx) = mpsc::channel();
        let pty = Pty::spawn(
            sh("head -c 8000000 /dev/zero"),
            move |d| tx.send(d.len()).unwrap(),
            |_| {},
        )
        .unwrap();
        let mut got = 0;
        while let Ok(n) = rx.recv_timeout(Duration::from_millis(500)) {
            got += n;
        }
        assert!(
            got > HIGH && got < HIGH + MAX_BATCH * 2,
            "paused after {got}"
        );
        pty.ack(got);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }
}
