//! Ending process trees without hitting a reused PID (`src/main/pty/process-cleanup.ts`).

use crate::proc;
use std::collections::HashMap;
use std::time::Duration;

/// A process as it was when its tree was recorded. Start time guards against a reused PID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcRef {
    pub pid: u32,
    pub started_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsRow {
    pub pid: u32,
    pub ppid: u32,
    pub started: String,
}

/// `ps -A -o pid=,ppid=,lstart=` lines.
pub fn parse_ps(text: &str) -> Vec<PsRow> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            let ppid = words.next()?.parse().ok()?;
            let started = words.collect::<Vec<_>>().join(" ");
            (!started.is_empty()).then_some(PsRow { pid, ppid, started })
        })
        .collect()
}

/// The root and everything below it.
pub fn descendants(root: u32, rows: &[PsRow]) -> Vec<PsRow> {
    let mut by_parent: HashMap<u32, Vec<&PsRow>> = HashMap::new();
    for r in rows {
        by_parent.entry(r.ppid).or_default().push(r);
    }
    let mut out: Vec<PsRow> = rows.iter().filter(|r| r.pid == root).cloned().collect();
    let mut i = 0;
    while i < out.len() {
        for c in by_parent.get(&out[i].pid).into_iter().flatten() {
            if !out.iter().any(|o| o.pid == c.pid) {
                out.push((*c).clone());
            }
        }
        i += 1;
    }
    out
}

#[cfg(unix)]
fn ps_table(timeout: Duration) -> Vec<PsRow> {
    let mut c = proc::command("ps");
    c.args(["-A", "-o", "pid=,ppid=,lstart="])
        .env("LC_ALL", "C");
    parse_ps(&proc::run(c, None, timeout).text())
}

#[cfg(unix)]
fn signal(pid: u32) {
    // 0 and 1 would mean "my group" and init: never signalled
    if let Ok(pid @ 2..) = i32::try_from(pid) {
        // SAFETY: kill(2) with a positive pid has no memory effects.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
    }
}

#[cfg(windows)]
fn powershell(script: &str) -> String {
    let mut c = proc::command("powershell.exe");
    c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    proc::run(c, None, Duration::from_secs(8)).text()
}

/// The processes below each root. Once a root has exited its children can no longer be found.
pub fn snapshot_trees(roots: &[u32]) -> HashMap<u32, Vec<ProcRef>> {
    let mut out: HashMap<u32, Vec<ProcRef>> = HashMap::new();
    if roots.is_empty() {
        return out;
    }
    #[cfg(unix)]
    {
        let rows = ps_table(Duration::from_secs(8));
        for &root in roots {
            let tree = descendants(root, &rows)
                .into_iter()
                .map(|r| ProcRef {
                    pid: r.pid,
                    started_at: r.started,
                })
                .collect();
            out.insert(root, tree);
        }
    }
    #[cfg(windows)]
    {
        let list: Vec<String> = roots.iter().map(u32::to_string).collect();
        let script = format!(
            "$all = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue; \
             foreach ($root in @({})) {{ \
             $ids = @($root); $i = 0; while ($i -lt $ids.Count) {{ $p = $ids[$i]; foreach ($c in $all) {{ if ($c.ParentProcessId -eq $p -and $c.ProcessId -ne $p) {{ $ids += $c.ProcessId }} }}; $i++ }}; \
             foreach ($c in $all) {{ if ($ids -contains $c.ProcessId) {{ \"$root $($c.ProcessId) $($c.CreationDate.ToFileTimeUtc())\" }} }} }}",
            list.join(",")
        );
        for line in powershell(&script).lines() {
            let mut w = line.split_whitespace();
            let (Some(root), Some(pid), Some(at), None) = (w.next(), w.next(), w.next(), w.next())
            else {
                continue;
            };
            if let (Ok(root), Ok(pid)) = (root.parse(), pid.parse()) {
                out.entry(root).or_default().push(ProcRef {
                    pid,
                    started_at: at.to_string(),
                });
            }
        }
    }
    out
}

/// Ends the recorded processes that are still the same processes.
pub fn kill_recorded(procs: &[ProcRef]) {
    if procs.is_empty() {
        return;
    }
    #[cfg(unix)]
    {
        let now: HashMap<u32, String> = ps_table(Duration::from_secs(8))
            .into_iter()
            .map(|r| (r.pid, r.started))
            .collect();
        // children first, so a shell cannot start new ones while it is still alive
        for p in procs.iter().rev() {
            if now.get(&p.pid) == Some(&p.started_at) {
                signal(p.pid);
            }
        }
    }
    #[cfg(windows)]
    {
        let items: Vec<String> = procs
            .iter()
            .filter(|p| p.started_at.bytes().all(|b| b.is_ascii_digit()))
            .map(|p| format!("@({},{})", p.pid, p.started_at))
            .collect();
        powershell(&format!(
            "foreach ($x in @({})) {{ $p = Get-Process -Id $x[0] -ErrorAction SilentlyContinue; \
             if ($p -and $p.StartTime.ToFileTimeUtc() -eq $x[1]) {{ Stop-Process -Id $x[0] -Force -ErrorAction SilentlyContinue }} }}",
            items.join(",")
        ));
    }
}

/// Kills a process and everything it spawned. Safe to call on a dead pid.
pub fn kill_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    for r in descendants(pid, &ps_table(Duration::from_secs(3)))
        .iter()
        .rev()
    {
        signal(r.pid);
    }
    #[cfg(windows)]
    {
        let mut c = proc::command("taskkill");
        c.args(["/PID", &pid.to_string(), "/T", "/F"]);
        proc::run(c, None, Duration::from_secs(3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_a_tree_from_the_process_table() {
        let rows = parse_ps(
            "  412     1 Mon Jan  1 12:00:00 2024\n 413 412 Mon Jan  1 12:00:01 2024\n 414 413 x\n 9 1 y\njunk",
        );
        assert_eq!(rows[0].started, "Mon Jan 1 12:00:00 2024");
        let pids: Vec<u32> = descendants(412, &rows).iter().map(|r| r.pid).collect();
        assert_eq!(pids, [412, 413, 414]);
        assert!(descendants(5, &rows).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn ends_a_tree_it_started() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 30 & wait"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let tree = snapshot_trees(&[child.id()]).remove(&child.id()).unwrap();
        assert!(tree.len() >= 2, "{tree:?}");
        kill_recorded(&tree);
        assert!(!child.wait().unwrap().success());
    }
}
