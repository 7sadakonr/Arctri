//! `snapshot.test.ts`
use super::*;
use crate::layout::{transcript_key, Edge, FileMode, OpenFile};
use serde_json::json;

fn info(id: &str, extra: Value) -> SessionInfo {
    let mut base = json!({
        "id": id, "title": format!("t-{id}"), "titleSource": "auto", "profileId": "zsh", "env": { "kind": "local" },
        "shell": "zsh", "kind": "shell", "presentation": "blocks", "integration": "active", "phase": "editing",
        "pid": 1, "state": "running", "nonce": "n", "createdAt": 0, "cwd": { "env": "local", "path": format!("/p/{id}") }
    });
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn with(ids: &[&str]) -> Layout {
    let mut l = Layout::default();
    for id in ids {
        l.insert_tab(TabRef::session(id), None, None, true);
    }
    l
}

fn grid() -> Layout {
    let mut l = with(&["a", "b", "c"]);
    let g = l.focused.clone().unwrap();
    l.drop_on_edge("s:c", &g, Edge::Right, 0.5);
    l.open_file(OpenFile {
        session_id: "a".into(),
        rel: "src/x.ts".into(),
        mode: FileMode::File,
        path: None,
        rev: None,
        preview: false,
    });
    l
}

fn three() -> Vec<SessionInfo> {
    ["a", "b", "c"].map(|id| info(id, json!({}))).to_vec()
}

fn snap(l: &Layout, s: &[SessionInfo]) -> Snapshot {
    build(l, &s.iter().collect::<Vec<_>>(), 7)
}

fn ids(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn round_trips_a_grid_onto_new_session_ids() {
    let layout = grid();
    let back = parse(&serde_json::to_string(&snap(&layout, &three())).unwrap()).unwrap();
    assert_eq!(back.saved_at, 7);
    let paths: Vec<_> = back
        .panes
        .iter()
        .map(|p| p.cwd.as_ref().unwrap().path())
        .collect();
    assert_eq!(paths, ["/p/a", "/p/b", "/p/c"]);
    let next = back
        .layout
        .remap(&ids(&[("a", "A"), ("b", "B"), ("c", "C")]));
    let keys: Vec<_> = next.tabs.keys().map(String::as_str).collect();
    assert_eq!(keys, ["f:A:src/x.ts", "s:A", "s:B", "s:C"]);
    assert_eq!(next.group_ids(), layout.group_ids());
    assert_eq!(
        next.active_session(),
        Some(layout.active_session().unwrap().to_uppercase().as_str())
    );
}

#[test]
fn a_session_that_could_not_be_opened_takes_its_tabs() {
    let next = snap(&grid(), &three())
        .layout
        .remap(&ids(&[("a", "A"), ("b", "B")]));
    assert!(!next.tabs.contains_key("s:c"));
    assert!(next.groups.values().all(|g| !g.tabs.is_empty()));
    assert!(next
        .group_ids()
        .iter()
        .all(|id| next.groups.contains_key(id)));
}

#[test]
fn leaves_out_gone_and_failed_sessions() {
    let s = [
        info("a", json!({})),
        info("b", json!({ "state": "failed" })),
    ];
    let out = snap(&grid(), &s);
    assert_eq!(out.panes.len(), 1);
    let keys: Vec<_> = out.layout.tabs.keys().map(String::as_str).collect();
    assert_eq!(keys, ["f:a:src/x.ts", "s:a"]);
}

#[test]
fn remembers_agents_and_nothing_else_that_runs() {
    let s = [
        info("a", json!({ "kind": "agent", "agentId": "claude-code" })),
        info(
            "b",
            json!({ "runningAgent": { "agentId": "codex", "startedAt": 1, "command": "codex fix it" } }),
        ),
    ];
    let out = snap(&with(&["a", "b"]), &s);
    assert_eq!(out.panes[0].kind, SessionKind::Agent);
    assert_eq!(
        out.panes[0].agent.as_ref().unwrap().adapter_id,
        AgentId::ClaudeCode
    );
    assert_eq!(out.panes[1].command.as_deref(), Some("codex fix it"));
    assert!(!serde_json::to_string(&out)
        .unwrap()
        .contains("permissionMode"));
}

#[test]
fn refuses_text_that_is_not_a_snapshot() {
    for bad in [
        "nope",
        r#"{"v":2}"#,
        r#"{"v":1,"layout":{},"panes":[]}"#,
        "null",
    ] {
        assert!(parse(bad).is_none(), "{bad}");
    }
}

fn pane_after(extra: Value) -> Pane {
    let out = snap(&with(&["a"]), &[info("a", extra)]);
    parse(&serde_json::to_string(&out).unwrap()).unwrap().panes[0].clone()
}

fn running(agent: &str, command: &str, alias: Value) -> Value {
    let mut run = json!({ "agentId": agent, "startedAt": 1, "command": command });
    if !alias.is_null() {
        run["viaAlias"] = alias;
    }
    json!({ "runningAgent": run })
}

fn submits(text: &str) -> Plan {
    Plan::Shell {
        submit: Some(text.into()),
    }
}

#[test]
fn an_alias_comes_back_through_the_alias() {
    let pane = pane_after(running(
        "claude-code",
        "claude-work --resume",
        json!({ "name": "claude-work" }),
    ));
    assert_eq!(restore_plan(&pane), submits("claude-work --continue"));
    let pane = pane_after(running("codex", "cx", json!({ "name": "cx" })));
    assert_eq!(restore_plan(&pane), submits("cx resume --last"));
    let pane = pane_after(running("antigravity", "ag", json!({ "name": "ag" })));
    assert_eq!(pane.agent.as_ref().unwrap().display_name, "Antigravity");
    assert_eq!(restore_plan(&pane), submits("ag --continue"));
}

#[test]
fn an_alias_that_cannot_be_typed_leaves_a_plain_shell() {
    for alias in [json!({}), json!({ "name": "x; rm -rf ~" })] {
        let pane = pane_after(running("claude-code", "x", alias));
        assert_eq!(restore_plan(&pane), Plan::Shell { submit: None });
    }
}

#[test]
fn agents_typed_by_name_or_opened_by_button_resume() {
    let typed = pane_after(running("claude-code", "claude", Value::Null));
    assert_eq!(restore_plan(&typed), Plan::Agent);
    let button = pane_after(json!({ "kind": "agent", "agentId": "claude-code" }));
    assert_eq!(restore_plan(&button), Plan::Agent);
    assert_eq!(
        restore_plan(&pane_after(json!({}))),
        Plan::Shell { submit: None }
    );
}

#[test]
fn transcripts_are_not_saved() {
    let mut l = with(&["a"]);
    l.open_transcript("a", "x1", "Explore");
    assert!(l.tabs.contains_key(&transcript_key("a", "x1")));
    let out = snap(&l, &[info("a", json!({}))]);
    let keys: Vec<_> = out.layout.tabs.keys().map(String::as_str).collect();
    assert_eq!(keys, ["s:a"]);
}

#[test]
fn reads_what_the_old_app_saved() {
    let old = r#"{"v":1,"savedAt":5,"layout":{"root":{"type":"split","id":"split-1","dir":"row","sizes":[0.5,0.5],
      "children":[{"type":"group","id":"g1"},{"type":"group","id":"g2"}]},
      "groups":{"g1":{"id":"g1","tabs":["s:a"],"active":"s:a"},"g2":{"id":"g2","tabs":["s:b","x:1"],"active":"x:1"}},
      "tabs":{"s:a":{"kind":"session","key":"s:a","sessionId":"a"},"s:b":{"kind":"session","key":"s:b","sessionId":"b"},
              "x:1":{"kind":"sidebar","key":"x:1"}},"focused":"g2"},
      "panes":[{"id":"a","profileId":"zsh","kind":"shell","title":"zsh","titleSource":"auto"},{"id":7}],
      "ui":{"sidebarView":"changes"}}"#;
    let s = parse(old).unwrap();
    assert_eq!(s.panes.len(), 1);
    assert_eq!(s.layout.groups["g2"].active, "s:b");
    assert_eq!(s.ui.unwrap()["sidebarView"], "changes");
}

#[test]
fn a_damaged_grid_is_repaired() {
    let damaged = r#"{"v":1,"panes":[],"layout":{"root":{"type":"split","id":"s","dir":"row","sizes":[],
      "children":[{"type":"group","id":"g1"},{"type":"group","id":"gone"},{"type":"group","id":"g1"}]},
      "groups":{"g1":{"id":"g1","tabs":["s:a","s:missing"],"active":"s:missing"}},
      "tabs":{"s:a":{"kind":"session","key":"s:a","sessionId":"a"}},"focused":"nope","zoomed":"gone"}}"#;
    let l = parse(damaged).unwrap().layout;
    assert_eq!(l.group_ids(), ["g1"]);
    assert_eq!(l.groups["g1"].tabs, ["s:a"]);
    assert_eq!(l.focused.as_deref(), Some("g1"));
    assert_eq!(l.zoomed, None);
}

#[test]
fn a_pane_that_cannot_be_read_is_noticed() {
    let good = r#"{"id":"a","profileId":"p","kind":"shell","titleSource":"auto"}"#;
    let odd = r#"{"id":"b","profileId":"p","kind":"agent","titleSource":"auto","agent":{"adapterId":"from-the-future"}}"#;
    let json = |panes: String| {
        format!(r#"{{"v":1,"layout":{{"root":null,"groups":{{}},"tabs":{{}}}},"panes":[{panes}]}}"#)
    };
    let whole = json(good.to_string());
    assert!(!lost_panes(&whole, &parse(&whole).expect("readable")));
    let partly = json(format!("{good},{odd}"));
    let parsed = parse(&partly).expect("readable");
    assert_eq!(parsed.panes.len(), 1);
    assert!(lost_panes(&partly, &parsed));
}
