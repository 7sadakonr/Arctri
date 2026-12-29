//! `setTimeout`: one thread sleeps until the next deadline; what is due runs on a thread of its own, so a slow
//! job (git, a file walk) never delays the others. Scheduling a key that is already waiting replaces it.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    jobs: HashMap<String, (Instant, Job)>,
    stopped: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

pub struct Timers {
    shared: Arc<Shared>,
}

impl Default for Timers {
    fn default() -> Self {
        Self::new()
    }
}

impl Timers {
    pub fn new() -> Self {
        let shared = Arc::new(Shared::default());
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        std::thread::spawn(move || run(weak));
        Self { shared }
    }

    pub fn set(
        &self,
        key: impl Into<String>,
        delay: Duration,
        job: impl FnOnce() + Send + 'static,
    ) {
        let mut state = self.shared.state.lock().unwrap();
        state
            .jobs
            .insert(key.into(), (Instant::now() + delay, Box::new(job)));
        self.shared.wake.notify_all();
    }

    /// Like `set`, but a job already waiting under the key stays as it is (throttling).
    pub fn set_if_absent(
        &self,
        key: impl Into<String>,
        delay: Duration,
        job: impl FnOnce() + Send + 'static,
    ) {
        let mut state = self.shared.state.lock().unwrap();
        state
            .jobs
            .entry(key.into())
            .or_insert_with(|| (Instant::now() + delay, Box::new(job)));
        self.shared.wake.notify_all();
    }

    pub fn is_set(&self, key: &str) -> bool {
        self.shared.state.lock().unwrap().jobs.contains_key(key)
    }

    pub fn cancel(&self, key: &str) {
        // the job is dropped outside the lock: what it owns may schedule or cancel
        let job = self.shared.state.lock().unwrap().jobs.remove(key);
        drop(job);
    }
}

impl Drop for Timers {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().stopped = true;
        self.shared.wake.notify_all();
    }
}

fn run(shared: Weak<Shared>) {
    while let Some(shared) = shared.upgrade() {
        let mut state = shared.state.lock().unwrap();
        if state.stopped {
            return;
        }
        let now = Instant::now();
        let due: Vec<String> = state
            .jobs
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(k, _)| k.clone())
            .collect();
        if !due.is_empty() {
            let jobs: Vec<Job> = due
                .iter()
                .filter_map(|k| Some(state.jobs.remove(k)?.1))
                .collect();
            drop(state);
            for job in jobs {
                std::thread::spawn(job);
            }
            continue;
        }
        match state.jobs.values().map(|(at, _)| *at).min() {
            Some(at) => drop(shared.wake.wait_timeout(state, at - now)),
            None => drop(shared.wake.wait(state)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn runs_replaces_and_cancels() {
        let timers = Timers::new();
        let (tx, rx) = channel();
        for (key, delay, value) in [("a", 5_000, 1), ("a", 10, 2), ("b", 10, 3)] {
            let tx = tx.clone();
            timers.set(key, Duration::from_millis(delay), move || {
                let _ = tx.send(value);
            });
        }
        timers.cancel("b");
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(2));
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }
}
