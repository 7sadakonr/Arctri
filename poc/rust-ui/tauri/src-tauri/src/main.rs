//! Tauri side of the Rust UI experiment: the webview runs React and xterm, the PTYs live here.

mod snapshot;

use arctri_pty_poc::{Error, Pty, SpawnOptions};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Manager, State};

#[derive(Default)]
struct Ptys {
    next: AtomicU32,
    open: Mutex<HashMap<u32, Pty>>,
    ready: AtomicBool,
}

/// What the bench contract of the experiments asks for, read from the environment.
#[derive(Serialize)]
struct Bench {
    tabs: u32,
    /// Activate the next tab this often; 0 leaves the tabs alone.
    switch_ms: u32,
    /// How an inactive tab is hidden: "visibility" (as Arctri does) or "display".
    hide: String,
    /// Text to enter into the first terminal once it has drawn (`\\r` Enter, `\\b` Backspace), to check input
    /// without a keyboard.
    type_text: Option<String>,
    /// Shortcuts to press after that, to check them: letters of Cmd chords, upper case with Shift.
    keys: Option<String>,
}

pub fn env_number(name: &str, default: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tauri::command]
fn bench() -> Bench {
    Bench {
        tabs: env_number("ARCTRI_BENCH_TABS", 4).clamp(1, 32),
        switch_ms: env_number("ARCTRI_BENCH_SWITCH_MS", 0),
        hide: std::env::var("ARCTRI_BENCH_HIDE").unwrap_or_else(|_| "visibility".into()),
        type_text: std::env::var("ARCTRI_BENCH_TYPE").ok(),
        keys: std::env::var("ARCTRI_BENCH_KEYS").ok(),
    }
}

fn shell(cols: u16, rows: u16) -> SpawnOptions {
    let (program, args) = match std::env::var("ARCTRI_BENCH_CMD") {
        Ok(cmd) if !cmd.is_empty() => ("/bin/sh".to_string(), vec!["-c".to_string(), cmd]),
        _ => (
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()),
            vec!["-l".to_string()],
        ),
    };
    let mut env = vec![
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ];
    // an app started from Finder has no locale, and Thai text then breaks in the shell
    if std::env::var_os("LANG").is_none() {
        env.push(("LANG".into(), "en_US.UTF-8".into()));
    }
    SpawnOptions {
        program,
        args,
        cwd: std::env::var("HOME").ok(),
        env,
        cols,
        rows,
    }
}

/// Output goes to `on_data` as raw bytes; an empty message means the program has exited.
#[tauri::command]
fn pty_spawn(
    ptys: State<Ptys>,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let exit = on_data.clone();
    let pty = Pty::spawn(
        shell(cols.max(2), rows.max(1)),
        move |batch| {
            let _ = on_data.send(InvokeResponseBody::Raw(batch));
        },
        move |_code| {
            let _ = exit.send(InvokeResponseBody::Raw(Vec::new()));
        },
    )
    .map_err(|e| e.to_string())?;
    let id = ptys.next.fetch_add(1, Ordering::Relaxed);
    ptys.open.lock().unwrap().insert(id, pty);
    Ok(id)
}

fn with_pty(
    ptys: &State<Ptys>,
    id: u32,
    f: impl FnOnce(&mut Pty) -> Result<(), Error>,
) -> Result<(), String> {
    match ptys.open.lock().unwrap().get_mut(&id) {
        Some(pty) => f(pty).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

// The commands below are synchronous on purpose: they then run in the order the webview sent them.

#[tauri::command]
fn pty_write(ptys: State<Ptys>, id: u32, data: String) -> Result<(), String> {
    with_pty(&ptys, id, |p| p.write(data.as_bytes()))
}

#[tauri::command]
fn pty_resize(ptys: State<Ptys>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    with_pty(&ptys, id, |p| p.resize(cols, rows))
}

#[tauri::command]
fn pty_ack(ptys: State<Ptys>, id: u32, len: usize) -> Result<(), String> {
    with_pty(&ptys, id, |p| {
        p.ack(len);
        Ok(())
    })
}

#[tauri::command]
fn pty_kill(ptys: State<Ptys>, id: u32) {
    ptys.open.lock().unwrap().remove(&id);
}

/// Milliseconds since the kernel started this process, so loading the binary counts too.
#[cfg(target_os = "macos")]
fn since_process_start() -> u128 {
    use std::time::{SystemTime, UNIX_EPOCH};
    // SAFETY: proc_pidinfo writes at most `size` bytes into the zeroed struct of that size
    let started = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let got = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        );
        if got != size {
            return 0;
        }
        u128::from(info.pbi_start_tvsec) * 1000 + u128::from(info.pbi_start_tvusec) / 1000
    };
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|now| now.as_millis().saturating_sub(started))
        .unwrap_or(0)
}

#[cfg(not(target_os = "macos"))]
fn since_process_start() -> u128 {
    0
}

/// The first terminal has drawn its first output.
#[tauri::command]
fn ready(ptys: State<Ptys>) {
    if !ptys.ready.swap(true, Ordering::Relaxed) {
        println!("ARCTRI_READY {}", since_process_start());
    }
}

/// Lines the webview wants in the terminal that started the app (renderer, sizes, errors).
#[tauri::command]
fn report(line: String) {
    println!("ARCTRI_INFO {line}");
}

fn main() {
    tauri::Builder::default()
        .manage(Ptys::default())
        .invoke_handler(tauri::generate_handler![
            bench, pty_spawn, pty_write, pty_resize, pty_ack, pty_kill, ready, report
        ])
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_focus();
                snapshot::from_env(&window);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the app could not start");
}
