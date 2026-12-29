//! The contract both UI experiments follow so that one script can measure them.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone)]
pub struct Bench {
    pub cmd: Option<String>,
    pub tabs: usize,
    pub switch_every: Option<Duration>,
}

impl Bench {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let num = |k: &str| {
            var(k)
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| *n > 0)
        };
        Self {
            cmd: var("ARCTRI_BENCH_CMD"),
            tabs: num("ARCTRI_BENCH_TABS").map_or(4, |n| n as usize),
            switch_every: num("ARCTRI_BENCH_SWITCH_MS").map(Duration::from_millis),
        }
    }
}

/// Prints `ARCTRI_READY <ms since the process started>` the first time it is called.
pub fn ready() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !DONE.swap(true, Ordering::Relaxed) {
        println!(
            "ARCTRI_READY {}",
            since_process_start().map_or(0, |d| d.as_millis())
        );
    }
}

/// Uses the kernel's start time, so that loading the binary is counted too.
#[cfg(target_os = "macos")]
fn since_process_start() -> Option<Duration> {
    // SAFETY: proc_pidinfo writes at most `size` bytes into the zeroed struct.
    let info = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let n = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        );
        (n == size).then_some(info)?
    };
    let start =
        Duration::from_secs(info.pbi_start_tvsec) + Duration::from_micros(info.pbi_start_tvusec);
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .checked_sub(start)
}

#[cfg(not(target_os = "macos"))]
fn since_process_start() -> Option<Duration> {
    None
}
