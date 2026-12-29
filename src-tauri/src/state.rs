use crate::sink::Sink;
use crate::{paths, update};
use arctri_core::{Core, CoreError, Paths};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use tauri::{AppHandle, Manager};

type Job = Box<dyn FnOnce() + Send>;

pub struct App {
    pub core: Arc<Core>,
    pub sink: Arc<Sink>,
    /// The one thread that serves the channels whose order matters (keys, acks, sizes, saves).
    pub ordered: mpsc::Sender<Job>,
    pub update: update::Updates,
    /// The user has said yes to ending running work: quitting must not ask again.
    pub quit_approved: AtomicBool,
    /// The page has mounted the listener that shows the quit prompt in the app's own style.
    pub prompt_ready: AtomicBool,
    core_down: AtomicBool,
}

impl App {
    /// A channel the shell itself needs an answer from; a failure is logged and reads as `null`.
    pub fn ask(&self, channel: &str, payload: Value) -> Value {
        match self.core.invoke(channel, payload) {
            Ok(v) => v,
            Err(e) => {
                if !matches!(e, CoreError::Unknown | CoreError::NotPorted) {
                    eprintln!("{channel}: {e:?}");
                }
                Value::Null
            }
        }
    }

    pub fn prefs(&self) -> Value {
        self.ask("prefs:get", json!(null))
    }

    /// Saves and ends the sessions, once.
    pub fn shutdown_core(&self) {
        if !self.core_down.swap(true, Ordering::SeqCst) {
            self.ask("shell:shutdown", json!(null));
        }
    }
}

pub fn manage(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let sink = Arc::new(Sink::default());
    let user_data = paths::user_data();
    std::fs::create_dir_all(&user_data)?;
    let core = Core::new(
        Paths {
            user_data,
            resources: paths::resources(app),
        },
        sink.clone(),
    );
    let (ordered, jobs) = mpsc::channel::<Job>();
    std::thread::spawn(move || jobs.into_iter().for_each(|job| job()));
    app.manage(App {
        core,
        sink,
        ordered,
        update: update::Updates::new(app.package_info().version.to_string()),
        quit_approved: AtomicBool::new(false),
        prompt_ready: AtomicBool::new(false),
        core_down: AtomicBool::new(false),
    });
    Ok(())
}
