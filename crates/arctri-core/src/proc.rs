//! Running a helper program with a time limit, without a window flashing up on Windows.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Output beyond this is dropped (Node's `maxBuffer` role).
const MAX_OUTPUT: u64 = 32 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct Output {
    /// 1 when the program could not be run, was killed by a signal or ran out of time.
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    /// The program could not be started at all.
    pub not_found: bool,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn error_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

pub fn run(mut cmd: Command, stdin: Option<&[u8]>, timeout: Duration) -> Output {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Output {
                code: 1,
                stderr: e.to_string().into_bytes(),
                not_found: e.kind() == std::io::ErrorKind::NotFound,
                ..Output::default()
            }
        }
    };
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        });
    }
    fn reader(pipe: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(mut pipe) = pipe {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = (&mut pipe).take(MAX_OUTPUT).read_to_end(&mut buf);
                // keep draining, so a program that prints more is not stuck on a full pipe
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
                let _ = tx.send(buf);
            });
        }
        rx
    }
    let out = reader(child.stdout.take());
    let err = reader(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_micros(500);
    let (code, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.code().unwrap_or(1), false),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break (1, true);
            }
        }
    };
    // a grandchild may still hold the pipes: what has arrived shortly after the exit is enough
    let grace = Duration::from_secs(1);
    Output {
        code,
        stdout: out.recv_timeout(grace).unwrap_or_default(),
        stderr: err.recv_timeout(grace).unwrap_or_default(),
        timed_out,
        not_found: false,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(s: &str) -> Command {
        let mut c = command("/bin/sh");
        c.args(["-c", s]);
        c
    }

    #[test]
    fn returns_code_and_output_and_enforces_the_limit() {
        let o = run(
            sh("cat; echo e >&2; exit 3"),
            Some(b"in"),
            Duration::from_secs(5),
        );
        assert_eq!(
            (o.code, o.text().as_str(), o.error_text().as_str()),
            (3, "in", "e\n")
        );
        let slow = run(sh("sleep 5"), None, Duration::from_millis(100));
        assert!(slow.timed_out && !slow.ok());
        assert!(run(command("/no/such"), None, Duration::from_secs(1)).not_found);
    }
}
