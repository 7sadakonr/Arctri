//! Keeps the tabs of every workspace and brings them back: `stores/workspace-persist.ts` and `spaces/restore.ts`.
//! One snapshot per workspace, in the old app's form. Saved every second when something changed, and on quit, so
//! that killing the app loses at most that second. A saved workspace that cannot be read is left exactly as it is.
use crate::backend::Backend;
use crate::layout::blocks_store;
use crate::layout::snapshot::{self, restore_plan, Pane, Plan, Snapshot};
use crate::layout::{self, Layout, TabRef};
use crate::store::Store;
use crate::terminal::blocks::{Block, Status};
use crate::terminal::session::GridSize;
use crate::windows;
use arctri_core::types::{EnvPath, SessionInfo, SessionKind};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures::StreamExt;
use gpui::{AnyWindowHandle, App, AsyncApp, BorrowAppContext, Entity, Global, Task};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(1);
const SIZE: GridSize = GridSize { cols: 80, rows: 24 };

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Space {
    id: String,
    name: String,
    kind: String,
    path: EnvPath,
    #[serde(default)]
    session_ids: Vec<String>,
}

#[derive(Default)]
struct Persist {
    /// Nothing is saved until what was saved has been brought back: an empty window must not overwrite it.
    ready: bool,
    /// Workspaces whose saved tabs could not be read or opened: they are never written over.
    keep: HashSet<String>,
    /// What was sent last, per workspace, without the time of saving.
    sent: HashMap<String, String>,
    /// The old app's side panel state of each workspace.
    ui: HashMap<String, Value>,
    /// What each terminal's history looked like when it was last packed.
    blocks: HashMap<String, (u64, usize, usize, bool)>,
    spaces: Vec<Space>,
}

impl Global for Persist {}

fn now() -> i64 {
    crate::terminal::session::now_ms()
}

/// Everything a save needs, copied off the windows.
struct State {
    /// The grid of each workspace of the main window, the one on screen first.
    grids: Vec<(Option<String>, Layout)>,
    sessions: Vec<SessionInfo>,
}

fn state(cx: &App) -> State {
    let mut grids = Vec::new();
    let mut sessions = Vec::new();
    for (i, store) in windows::stores(cx).iter().enumerate() {
        let store = store.read(cx);
        if i == 0 {
            grids.push((store.here.clone(), store.layout.clone()));
            grids.extend(
                store
                    .shelf
                    .iter()
                    .map(|(space, grid)| (Some(space.clone()), grid.clone())),
            );
        }
        // the tabs of other windows come back as tabs of the main one
        sessions.extend(store.tabs.iter().map(|t| t.info.clone()));
    }
    State { grids, sessions }
}

/// The snapshot of each workspace, `saved_at` left at 0 so that two can be compared.
fn snapshots(
    state: &State,
    spaces: &[Space],
    ui: &HashMap<String, Value>,
) -> BTreeMap<String, Snapshot> {
    let space_of = |s: &SessionInfo| -> Option<String> {
        spaces
            .iter()
            .find(|sp| sp.session_ids.contains(&s.id))
            .map(|sp| sp.id.clone())
            .or_else(|| s.space_id.clone())
    };
    let in_front = state.grids.first().and_then(|(space, grid)| {
        space.clone().or_else(|| {
            let id = grid.active_session()?;
            space_of(state.sessions.iter().find(|s| s.id == id)?)
        })
    });
    spaces
        .iter()
        .map(|space| {
            let own: Vec<&SessionInfo> = state
                .sessions
                .iter()
                .filter(|s| space_of(s).as_ref() == Some(&space.id))
                .collect();
            // its own grid, else (no grid is named yet, or a tab is in another window) the one that has its tabs
            let named = state
                .grids
                .iter()
                .find(|(id, _)| id.as_ref() == Some(&space.id));
            let holding = || {
                state.grids.iter().find(|(_, grid)| {
                    own.iter()
                        .any(|s| grid.tabs.contains_key(&layout::session_key(&s.id)))
                })
            };
            let mut grid = named
                .or_else(holding)
                .map_or_else(Layout::default, |(_, grid)| grid.clone());
            for info in &own {
                grid.ensure_session(&info.id);
            }
            let mut snap = snapshot::build(&grid, &own, 0);
            snap.ui = ui.get(&space.id).cloned();
            // an empty workspace must not hold on to a grid
            let front = in_front.as_ref() == Some(&space.id) && !snap.panes.is_empty();
            snap.window = front.then(|| snap.layout.clone());
            (space.id.clone(), snap)
        })
        .collect()
}

/// The ones that differ from what was sent, ready to send.
fn changed(
    snaps: BTreeMap<String, Snapshot>,
    keep: &HashSet<String>,
    sent: &HashMap<String, String>,
) -> Vec<(String, String, String)> {
    snaps
        .into_iter()
        .filter(|(id, _)| !keep.contains(id))
        .filter_map(|(id, mut snap)| {
            let same = serde_json::to_string(&snap).ok()?;
            if sent.get(&id) == Some(&same) {
                return None;
            }
            snap.saved_at = now();
            Some((id, same, serde_json::to_string(&snap).ok()?))
        })
        .collect()
}

fn send(changed: Vec<(String, String, String)>, backend: &Backend, cx: &mut App) {
    if changed.is_empty() {
        return;
    }
    let mut payload = serde_json::Map::new();
    cx.update_global::<Persist, _>(|p, _| {
        for (id, same, json) in changed {
            p.sent.insert(id.clone(), same);
            payload.insert(id, Value::String(json));
        }
    });
    backend.send("workspace:save", json!({ "snapshots": payload }));
}

/// The histories that changed since they were last packed.
fn changed_blocks(cx: &mut App) -> Vec<(SessionInfo, Vec<Block>)> {
    let mut out = Vec::new();
    for store in windows::stores(cx) {
        let mut found = Vec::new();
        for tab in &store.read(cx).tabs {
            let view = tab.view.read(cx);
            let blocks = view.blocks();
            if blocks.is_empty() {
                continue;
            }
            let made = view.session.tracker.as_ref().map_or(0, |t| t.made);
            let open = blocks.iter().filter(|b| !b.collapsed).count();
            let running = blocks.last().is_some_and(|b| b.status == Status::Running);
            let mark = (made, blocks.len(), open, running);
            if cx.global::<Persist>().blocks.get(&tab.info.id) != Some(&mark) {
                found.push((tab.info.clone(), blocks.to_vec(), mark));
            }
        }
        for (info, blocks, mark) in found {
            cx.update_global::<Persist, _>(|p, _| p.blocks.insert(info.id.clone(), mark));
            out.push((info, blocks));
        }
    }
    out
}

fn pack_blocks(list: Vec<(SessionInfo, Vec<Block>)>) -> Value {
    let map: serde_json::Map<String, Value> = list
        .into_iter()
        .map(|(info, blocks)| {
            let text = blocks_store::pack(&blocks, &info);
            (info.id, Value::String(text))
        })
        .collect();
    Value::Object(map)
}

fn closed_projects(before: &[Space], after: &[Space], backend: &Backend) {
    for gone in before {
        if gone.kind == "project" && !after.iter().any(|s| s.id == gone.id) {
            backend.send(
                "workspace:close",
                json!({ "spaceId": gone.id, "name": gone.name, "path": gone.path }),
            );
        }
    }
}

async fn list_spaces(backend: &Backend) -> Option<Vec<Space>> {
    let answer = backend.call("spaces:list", Value::Null).await.ok()?.ok()?;
    serde_json::from_value(answer).ok()
}

async fn save_loop(backend: Backend, cx: &mut AsyncApp) {
    loop {
        cx.background_executor().timer(EVERY).await;
        let Some(spaces) = list_spaces(&backend).await else {
            continue;
        };
        let (state, keep, sent, ui, blocks) = cx.update(|cx| {
            let blocks = changed_blocks(cx);
            let p = cx.global::<Persist>();
            closed_projects(&p.spaces, &spaces, &backend);
            (
                state(cx),
                p.keep.clone(),
                p.sent.clone(),
                p.ui.clone(),
                blocks,
            )
        });
        let listed = spaces.clone();
        let (snaps, blocks) = cx
            .background_executor()
            .spawn(async move {
                let snaps = changed(snapshots(&state, &listed, &ui), &keep, &sent);
                (snaps, pack_blocks(blocks))
            })
            .await;
        cx.update(|cx| {
            cx.update_global::<Persist, _>(|p, _| p.spaces = spaces);
            send(snaps, &backend, cx);
            if blocks.as_object().is_some_and(|b| !b.is_empty()) {
                backend.send("workspace:saveBlocks", json!({ "blocks": blocks }));
            }
        });
    }
}

/// The last save, before the core is shut down: waits until it is written.
pub fn save_now(cx: &mut App) {
    let ready = cx.try_global::<Persist>().is_some_and(|p| p.ready);
    let Some(main) = windows::stores(cx).first().cloned() else {
        return;
    };
    if !ready {
        return;
    }
    let backend = main.read(cx).backend.clone();
    let spaces = futures::executor::block_on(list_spaces(&backend))
        .unwrap_or_else(|| cx.global::<Persist>().spaces.clone());
    let blocks = pack_blocks(changed_blocks(cx));
    let state = state(cx);
    let p = cx.global::<Persist>();
    let snaps = changed(snapshots(&state, &spaces, &p.ui), &p.keep, &p.sent);
    send(snaps, &backend, cx);
    // the ordered queue runs this after the saves above
    let done = backend.call("workspace:saveBlocks", json!({ "blocks": blocks }));
    let _ = futures::executor::block_on(done);
}

/// The grid of each workspace to put the reopened tabs back in, the one that was in front first.
fn arrangement(found: &[(Space, Snapshot)]) -> Vec<(String, Layout)> {
    // An earlier build of this app put its whole grid, shared by all workspaces, into every snapshot: the workspace
    // in front is then the one of the tab that was in front there.
    let front = found
        .iter()
        .filter_map(|(space, s)| Some((space, s.saved_at, s.window.as_ref()?)))
        .max_by_key(|(_, at, _)| *at)
        .map(|(space, _, window)| {
            window
                .active_session()
                .and_then(|id| {
                    found
                        .iter()
                        .find(|(_, s)| s.panes.iter().any(|p| p.id == id))
                })
                .map_or_else(|| space.id.clone(), |(owner, _)| owner.id.clone())
        });
    let mut grids: Vec<(String, Layout)> = found
        .iter()
        .filter(|(_, s)| !s.layout.tabs.is_empty())
        .map(|(space, s)| (space.id.clone(), s.layout.clone()))
        .collect();
    grids.sort_by_key(|(id, _)| Some(id) != front.as_ref());
    grids
}

async fn create(backend: &Backend, spec: Value) -> Option<SessionInfo> {
    match backend.call("session:create", spec).await {
        Ok(Ok(info)) => serde_json::from_value(info).ok(),
        Ok(Err(e)) => {
            eprintln!("could not reopen a tab: {e:?}");
            None
        }
        Err(_) => None,
    }
}

/// Opens one saved tab again: the agent resuming, else a shell where it was.
async fn reopen(
    backend: &Backend,
    pane: &Pane,
    space: &Space,
    profile: &str,
) -> Option<SessionInfo> {
    let cwd = pane.cwd.as_ref().unwrap_or(&space.path);
    let shell = |cwd: &EnvPath| {
        let mut spec = json!({ "profileId": profile, "kind": "shell", "presentation": "blocks", "cwd": cwd,
                               "spaceId": space.id, "cols": SIZE.cols, "rows": SIZE.rows });
        if pane.title_source == arctri_core::types::TitleSource::User {
            spec["title"] = json!(pane.title);
        }
        spec
    };
    let plan = restore_plan(pane);
    let mut info = None;
    if let (Plan::Agent, Some(agent)) = (&plan, &pane.agent) {
        let mut options = json!({ "resume": "last" });
        if let Some(model) = &agent.model {
            options["model"] = json!(model);
        }
        let spec = json!({ "profileId": profile, "kind": "agent", "cwd": cwd, "spaceId": space.id,
                           "agent": { "adapterId": agent.adapter_id, "options": options },
                           "cols": SIZE.cols, "rows": SIZE.rows });
        info = create(backend, spec).await;
    }
    if info.is_none() {
        info = create(backend, shell(cwd)).await;
        // only in the folder it ran in: elsewhere "continue" would pick up another conversation
        if let (Some(info), Plan::Shell { submit: Some(line) }) = (&info, plan) {
            backend.send_when_ready(info.id.clone(), line);
        }
    }
    match info {
        Some(info) => Some(info),
        None => create(backend, shell(&space.path)).await,
    }
}

/// Brings back the workspace that was closed last, with its tabs.
pub fn reopen_closed(store: &Entity<Store>, window: &mut gpui::Window, cx: &mut App) {
    let backend = store.read(cx).backend.clone();
    let scrollback = store.read(cx).prefs.scrollback as usize;
    let default = store.read(cx).default_profile().map(|p| p.id.clone());
    let known: HashSet<String> = store
        .read(cx)
        .profiles
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let store = store.clone();
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        #[derive(Deserialize)]
        struct Closed {
            path: EnvPath,
            json: Option<String>,
        }
        let closed = backend.call("workspace:reopen", Value::Null).await;
        let Some(closed) = closed
            .ok()
            .and_then(Result::ok)
            .and_then(|v| serde_json::from_value::<Closed>(v).ok())
        else {
            return;
        };
        let made = backend
            .call("spaces:addWorkspace", json!({ "cwd": closed.path }))
            .await;
        let Some(space) = made
            .ok()
            .and_then(Result::ok)
            .and_then(|v| serde_json::from_value::<Space>(v["value"].clone()).ok())
        else {
            return;
        };
        let panes = closed
            .json
            .as_deref()
            .and_then(snapshot::parse)
            .map_or_else(Vec::new, |s| s.panes);
        let mut first = None;
        for pane in &panes {
            let profile = match &default {
                Some(id) if !known.contains(&pane.profile_id) => id,
                _ => &pane.profile_id,
            };
            let Some(info) = reopen(&backend, pane, &space, profile).await else {
                continue;
            };
            first.get_or_insert_with(|| info.id.clone());
            let added = window.update(cx, |_, window, cx| {
                store.update(cx, |s, cx| {
                    let id = info.id.clone();
                    s.push_tab(info, SIZE, scrollback, Vec::new(), window, cx);
                    s.grid_of(&space.id).ensure_session(&id);
                })
            });
            if added.is_err() {
                return;
            }
        }
        if let Some(id) = first {
            let _ = window.update(cx, |_, window, cx| {
                store.update(cx, |s, cx| s.activate(&id, window, cx))
            });
        }
    })
    .detach();
}

/// What was read from disk, once its terminals are running.
struct Loaded {
    keep: HashSet<String>,
    found: Vec<(Space, Snapshot)>,
    spaces: Vec<Space>,
    /// The id a tab had, and the one it has now.
    ids: HashMap<String, String>,
}

/// Reads what was saved and starts its terminals, handing each one over as soon as it runs. Nothing here needs the
/// window, so it goes on off the main thread while the first frame is still being drawn.
async fn bring_back(
    backend: Backend,
    tabs: UnboundedSender<(SessionInfo, Vec<Block>)>,
) -> Option<Loaded> {
    let profiles = backend
        .call("profiles:list", json!({ "waitWsl": true }))
        .await
        .ok()?
        .ok()?;
    let fallback = profiles["defaultProfileId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let known: HashSet<String> = profiles["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["id"].as_str().map(str::to_string))
        .collect();
    let spaces = list_spaces(&backend).await?;
    // when this fails nothing is ever saved: what is on disk may be all there is
    let saved: HashMap<String, String> = serde_json::from_value(
        backend
            .call("workspace:load", Value::Null)
            .await
            .ok()?
            .ok()?,
    )
    .ok()?;
    let history: HashMap<String, String> = backend
        .call("workspace:loadBlocks", Value::Null)
        .await
        .ok()?
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let live: Vec<SessionInfo> = backend
        .call("session:list", Value::Null)
        .await
        .ok()?
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    let mut keep = HashSet::new();
    let mut found: Vec<(Space, Snapshot)> = Vec::new();
    for space in &spaces {
        let Some(json) = saved.get(&space.id) else {
            continue;
        };
        match snapshot::parse(json) {
            Some(snap) => {
                // what can be read comes back, and the file stays as it is
                if snapshot::lost_panes(json, &snap) {
                    eprintln!(
                        "some saved tabs of {} cannot be read; the file is kept",
                        space.name
                    );
                    keep.insert(space.id.clone());
                }
                found.push((space.clone(), snap));
            }
            None => {
                eprintln!(
                    "the saved tabs of {} cannot be read; kept as they are",
                    space.name
                );
                keep.insert(space.id.clone());
            }
        }
    }

    let mut ids: HashMap<String, String> = HashMap::new();
    // terminals the background process kept are still running: nothing starts again
    for info in &live {
        ids.insert(info.id.clone(), info.id.clone());
        let blocks = history
            .get(&info.id)
            .map_or_else(Vec::new, |j| blocks_store::unpack(j, true));
        tabs.unbounded_send((info.clone(), blocks)).ok()?;
    }
    for (space, snap) in &found {
        for pane in &snap.panes {
            if ids.contains_key(&pane.id) {
                continue;
            }
            let profile = if known.contains(&pane.profile_id) {
                &pane.profile_id
            } else {
                &fallback
            };
            let Some(info) = reopen(&backend, pane, space, profile).await else {
                keep.insert(space.id.clone());
                continue;
            };
            ids.insert(pane.id.clone(), info.id.clone());
            // an agent's screen is its own; the command blocks of a shell are what is worth bringing back
            let blocks = history
                .get(&pane.id)
                .filter(|_| info.kind == SessionKind::Shell)
                .map_or_else(Vec::new, |j| blocks_store::unpack(j, false));
            tabs.unbounded_send((info, blocks)).ok()?;
        }
    }
    Some(Loaded {
        keep,
        found,
        spaces,
        ids,
    })
}

async fn restore(
    store: &Entity<Store>,
    window: AnyWindowHandle,
    mut tabs: UnboundedReceiver<(SessionInfo, Vec<Block>)>,
    loading: Task<Option<Loaded>>,
    cx: &mut AsyncApp,
) -> Option<()> {
    let scrollback = cx.update(|cx| store.read(cx).prefs.scrollback as usize);
    while let Some((info, blocks)) = tabs.next().await {
        window
            .update(cx, |_, window, cx| {
                store.update(cx, |s, cx| {
                    s.push_tab(info, SIZE, scrollback, blocks, window, cx)
                })
            })
            .ok()?;
    }
    let Loaded {
        keep,
        found,
        spaces,
        ids,
    } = loading.await?;

    let mut grids = arrangement(&found);
    for (_, grid) in &mut grids {
        *grid = grid.remap(&ids);
    }
    window
        .update(cx, |_, window, cx| {
            store.update(cx, |s, cx| {
                // tabs opened while this ran stay
                let mut grids = grids.into_iter();
                let opened = match grids.next() {
                    Some((space, grid)) => {
                        s.here = Some(space);
                        std::mem::replace(&mut s.layout, grid)
                    }
                    None => std::mem::take(&mut s.layout),
                };
                s.shelf.extend(grids);
                for tab in opened.tabs.values() {
                    s.layout.insert_tab(tab.clone(), None, None, false);
                }
                // one that no saved grid holds goes to its workspace's
                let lost: Vec<(String, Option<String>)> = s
                    .tabs
                    .iter()
                    .filter(|t| s.keys_of(&t.info.id).is_empty())
                    .map(|t| (t.info.id.clone(), t.info.space_id.clone()))
                    .collect();
                for (id, space) in lost {
                    match space {
                        Some(space) => s.grid_of(&space).ensure_session(&id),
                        None => s.layout.ensure_session(&id),
                    }
                }
                let files: Vec<_> = s
                    .grids()
                    .flat_map(|grid| grid.tabs.values())
                    .filter_map(|t| match t {
                        TabRef::File(f) if !s.files.contains_key(&f.key) => Some(f.clone()),
                        _ => None,
                    })
                    .collect();
                for file in files {
                    s.add_file_view(file, window, cx);
                }
                s.sync(window, cx);
            })
        })
        .ok()?;
    cx.update(|cx| {
        cx.update_global::<Persist, _>(|p, _| {
            p.keep = keep;
            p.ui = found
                .iter()
                .filter_map(|(space, s)| Some((space.id.clone(), s.ui.clone()?)))
                .collect();
            p.spaces = spaces;
            p.ready = true;
        })
    });
    Some(())
}

/// Brings the saved tabs back into the main window, then keeps them saved.
pub fn start(store: Entity<Store>, window: AnyWindowHandle, cx: &mut App) {
    cx.set_global(Persist::default());
    store.update(cx, |s, _| s.restoring = true);
    let backend = store.read(cx).backend.clone();
    let (send, tabs) = unbounded();
    // started here and not when the task below first runs: that waits for the window's first frame
    let loading = cx
        .background_executor()
        .spawn(bring_back(backend.clone(), send));
    cx.spawn(async move |cx| {
        let restored = restore(&store, window, tabs, loading, cx).await;
        cx.update(|cx| store.update(cx, |s, _| s.restoring = false));
        if restored.is_none() {
            eprintln!("the saved tabs could not be loaded; nothing will be saved over them");
            return;
        }
        save_loop(backend, cx).await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(id: &str, sessions: &[&str]) -> Space {
        Space {
            id: id.into(),
            name: id.into(),
            kind: "project".into(),
            path: serde_json::from_value(json!({ "env": "local", "path": "/p" })).unwrap(),
            session_ids: sessions.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn info(id: &str) -> SessionInfo {
        serde_json::from_value(json!({
            "id": id, "title": "zsh", "titleSource": "auto", "profileId": "zsh", "env": { "kind": "local" },
            "shell": "zsh", "kind": "shell", "presentation": "blocks", "integration": "active", "phase": "editing",
            "pid": 1, "state": "running", "nonce": "n", "createdAt": 0
        }))
        .unwrap()
    }

    fn two_spaces() -> (State, Vec<Space>) {
        let mut layout = Layout::default();
        for id in ["a", "b"] {
            layout.insert_tab(TabRef::session(id), None, None, true);
        }
        let g = layout.focused.clone().unwrap();
        layout.drop_on_edge("s:b", &g, crate::layout::Edge::Right, 0.5);
        let state = State {
            grids: vec![(None, layout)],
            sessions: vec![info("a"), info("b")],
        };
        (state, vec![space("one", &["a"]), space("two", &["b"])])
    }

    #[test]
    fn each_workspace_holds_its_tabs_and_the_one_in_front_comes_back_first() {
        let (mut state, spaces) = two_spaces();
        state.grids[0].0 = Some("two".into());
        let snaps = snapshots(&state, &spaces, &HashMap::new());
        assert_eq!(snaps["one"].panes.len(), 1);
        assert_eq!(snaps["one"].layout.group_ids().len(), 1);
        assert!(snaps["one"].window.is_none() && snaps["two"].window.is_some());
        let found: Vec<(Space, Snapshot)> = spaces
            .iter()
            .map(|s| {
                let text = serde_json::to_string(&snaps[&s.id]).unwrap();
                (s.clone(), snapshot::parse(&text).unwrap())
            })
            .collect();
        let grids = arrangement(&found);
        let order: Vec<&str> = grids.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(order, ["two", "one"]);
        assert!(grids.iter().all(|(_, g)| g.tabs.len() == 1));
    }

    #[test]
    fn a_grid_shared_by_all_workspaces_says_which_one_was_in_front() {
        let (state, spaces) = two_spaces();
        let snaps = snapshots(&state, &spaces, &HashMap::new());
        let second = snaps["two"].panes[0].id.clone();
        let mut whole = snaps["one"].layout.clone();
        whole.ensure_session(&second);
        whole.reveal(&layout::session_key(&second));
        // in either order: every snapshot of that build carries the same grid
        for order in [[0, 1], [1, 0]] {
            let found: Vec<(Space, Snapshot)> = order
                .map(|i| {
                    let mut snap = snaps[&spaces[i].id].clone();
                    snap.window = Some(whole.clone());
                    (spaces[i].clone(), snap)
                })
                .into();
            let grids = arrangement(&found);
            assert_eq!(grids[0].0, "two");
            assert!(grids.iter().all(|(_, g)| g.tabs.len() == 1));
        }
    }

    #[test]
    fn unchanged_and_unreadable_workspaces_are_not_written() {
        let (state, spaces) = two_spaces();
        let ui = HashMap::new();
        let first = changed(
            snapshots(&state, &spaces, &ui),
            &HashSet::new(),
            &HashMap::new(),
        );
        assert_eq!(first.len(), 2);
        let sent: HashMap<_, _> = first.into_iter().map(|(id, same, _)| (id, same)).collect();
        assert!(changed(snapshots(&state, &spaces, &ui), &HashSet::new(), &sent).is_empty());
        let keep = HashSet::from(["one".to_string()]);
        let again = changed(snapshots(&state, &spaces, &ui), &keep, &HashMap::new());
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].0, "two");
    }
}
