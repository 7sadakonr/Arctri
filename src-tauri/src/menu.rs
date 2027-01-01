//! The macOS menu bar. Elsewhere the page draws its own menus.

use crate::state::App;
use serde_json::{json, Value};
use tauri::menu::{
    AboutMetadata, CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu,
};
use tauri::{AppHandle, Manager, Wry};

/// Quit is our own item: the predefined one ends the process without asking about running work.
const QUIT: &str = "shell:quit";
/// Ids the page gave its entries, kept apart from ours.
const PAGE: &str = "page:";

fn app_menu(app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
    Submenu::with_items(
        app,
        "Arctri",
        true,
        &[
            &PredefinedMenuItem::about(app, None, Some(AboutMetadata::default()))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, "Quit Arctri", true, Some("Cmd+Q"))?,
        ],
    )
}

fn window_menu(app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
    Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
        ],
    )
}

/// The menus before the page has sent its own: without an Edit menu Cmd+C and Cmd+V do nothing on a Mac.
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let menu = Menu::with_items(app, &[&app_menu(app)?, &edit, &window_menu(app)?])?;
    app.set_menu(menu)?;
    Ok(())
}

fn item(app: &AppHandle, entry: &Value) -> tauri::Result<Box<dyn IsMenuItem<Wry>>> {
    if entry.get("sep").is_some() {
        return Ok(Box::new(PredefinedMenuItem::separator(app)?));
    }
    let label = entry["label"].as_str().unwrap_or_default();
    let enabled = entry["enabled"].as_bool() != Some(false);
    if let Some(items) = entry["submenu"].as_array() {
        return Ok(Box::new(submenu(app, label, enabled, items)?));
    }
    let id = format!("{PAGE}{}", entry["id"].as_str().unwrap_or_default());
    // the page handles the key itself, and WebKit only gives the menu what the page left alone
    let accelerator = entry["accelerator"].as_str();
    if entry["checked"].as_bool() == Some(true) {
        let made = CheckMenuItem::with_id(app, &id, label, enabled, true, accelerator)
            .or_else(|_| CheckMenuItem::with_id(app, &id, label, enabled, true, None::<&str>))?;
        return Ok(Box::new(made));
    }
    let made = MenuItem::with_id(app, &id, label, enabled, accelerator)
        .or_else(|_| MenuItem::with_id(app, &id, label, enabled, None::<&str>))?;
    Ok(Box::new(made))
}

fn submenu(
    app: &AppHandle,
    label: &str,
    enabled: bool,
    entries: &[Value],
) -> tauri::Result<Submenu<Wry>> {
    let menu = Submenu::new(app, label, enabled)?;
    for entry in entries {
        menu.append(item(app, entry)?.as_ref())?;
    }
    Ok(menu)
}

/// `app:setMenu`: the page's menus go between the app menu and Window.
pub fn set(app: &AppHandle, payload: &Value) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let handle = app.clone();
    let menus = payload["menus"].clone();
    // menus belong to the main thread
    let _ = app.run_on_main_thread(move || {
        let build = || -> tauri::Result<()> {
            let menu = Menu::with_items(&handle, &[&app_menu(&handle)?])?;
            for m in menus.as_array().into_iter().flatten() {
                let items = m["items"].as_array().map(Vec::as_slice).unwrap_or_default();
                let label = m["label"].as_str().unwrap_or_default();
                menu.append(&submenu(&handle, label, true, items)?)?;
            }
            menu.append(&window_menu(&handle)?)?;
            handle.set_menu(menu)?;
            Ok(())
        };
        if let Err(e) = build() {
            eprintln!("the menu could not be built: {e}");
        }
    });
}

pub fn clicked(app: &AppHandle, id: &str) {
    if id == QUIT {
        crate::quit::request(app);
    } else if let Some(id) = id.strip_prefix(PAGE) {
        let core = &app.state::<App>().core;
        core.events.emit("app:menu", json!({ "id": id }));
    }
}
