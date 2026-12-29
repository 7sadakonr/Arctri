//! The Tauri shell of Arctri: the window around the React page of `src/renderer`, what only a window can do, and the
//! forwarding of every other channel to `arctri-core`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "bench")]
mod bench;
#[cfg(all(feature = "e2e", debug_assertions))]
mod bridge;
mod carry;
mod clipboard;
mod headless;
mod ipc;
mod menu;
mod notify;
mod paths;
mod platform;
mod quit;
mod sink;
mod state;
mod update;
mod window;

use tauri::{Manager, RunEvent};

fn main() {
    // the copy of this program that holds the terminals while the app is closed: no window, nothing of the app
    #[cfg(unix)]
    if std::env::args().any(|a| a == arctri_core::daemon::DAEMON_FLAG) {
        std::process::exit(arctri_core::daemon::run());
    }
    let builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init());
    // Tests and development runs have a profile of their own and may run beside the installed app.
    let installing = std::env::args().any(|a| a == headless::INSTALL_SKILLS_FLAG);
    // the installer's run neither takes the single-instance lock nor opens anything
    let builder = if installing || paths::custom_profile() {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::show(app)
        }))
    };
    let app = builder
        .invoke_handler(ipc::handle)
        .on_menu_event(|app, event| menu::clicked(app, event.id().as_ref()))
        .setup(move |app| {
            let handle = app.handle();
            if installing {
                #[cfg(target_os = "macos")]
                handle.set_activation_policy(tauri::ActivationPolicy::Prohibited)?;
                headless::install_skills(handle);
                return Ok(());
            }
            state::manage(handle)?;
            menu::install(handle)?;
            platform::init(handle);
            #[cfg(all(feature = "e2e", debug_assertions))]
            if bridge::start(handle)? {
                return Ok(());
            }
            window::create(handle)?;
            update::start(handle);
            headless::smoke(handle);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Arctri could not start");

    app.run(|app, event| match event {
        // The last window closed: quitting ends running work, so it is asked about first. Our own exit has a code.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => {
            api.prevent_exit();
            quit::request(app);
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::show(app),
        RunEvent::Exit => {
            // an exit that did not come through `quit` (the system shut the app down) still saves the sessions
            if let Some(state) = app.try_state::<state::App>() {
                state.shutdown_core();
            }
        }
        _ => {}
    });
}
