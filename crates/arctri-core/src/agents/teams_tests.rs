//! The cases of `teams.test.ts`.

use super::*;
use serde_json::json;

#[derive(Default)]
struct World {
    tabs: Vec<Tab>,
    teams: HashMap<String, Vec<TeamMember>>,
    subagents: Option<Vec<TeamMember>>,
    metas: Option<Vec<SubagentMeta>>,
    now: i64,
    seen: Vec<(String, Vec<TeamMember>)>,
    tasks: Vec<Vec<TeamTask>>,
}

struct Fake(Arc<Mutex<World>>);

impl TeamDeps for Fake {
    fn tabs(&self) -> Vec<Tab> {
        self.0.lock().unwrap().tabs.clone()
    }
    fn changed(&self, id: &str, members: &[TeamMember]) {
        self.0
            .lock()
            .unwrap()
            .seen
            .push((id.into(), members.to_vec()));
    }
    fn tasks(&self, _: &str, tasks: &[TeamTask]) {
        self.0.lock().unwrap().tasks.push(tasks.to_vec());
    }
    fn read(&self) -> HashMap<String, Vec<TeamMember>> {
        self.0.lock().unwrap().teams.clone()
    }
    fn now(&self) -> i64 {
        self.0.lock().unwrap().now
    }
    fn subagents(&self, t: &Path) -> Vec<TeamMember> {
        let fake = self.0.lock().unwrap().subagents.clone();
        fake.unwrap_or_else(|| read_subagents(t))
    }
    fn metas(&self, t: &Path) -> Vec<SubagentMeta> {
        let fake = self.0.lock().unwrap().metas.clone();
        fake.unwrap_or_else(|| read_subagent_metas(t))
    }
}

fn tab(id: &str, session: &str, transcript: bool) -> Tab {
    Tab {
        id: id.into(),
        agent_session_id: session.into(),
        transcript: transcript.then(|| "/nowhere/L1.jsonl".into()),
    }
}

fn watcher(world: World) -> (Arc<TeamWatcher>, Arc<Mutex<World>>) {
    let world = Arc::new(Mutex::new(world));
    (TeamWatcher::new(Box::new(Fake(world.clone()))), world)
}

fn member(id: Option<&str>, name: &str, kind: &str) -> TeamMember {
    TeamMember {
        id: id.map(String::from),
        name: name.into(),
        kind: kind.into(),
        ..Default::default()
    }
}

fn hook(phase: Phase, id: &str, kind: &str) -> SubagentEvent {
    SubagentEvent {
        phase,
        id: id.into(),
        kind: kind.into(),
        activity: None,
        tool: None,
    }
}

fn team_of(lead: &str, names: &[&str]) -> HashMap<String, Vec<TeamMember>> {
    let members = names.iter().map(|n| member(None, n, "")).collect();
    [(lead.to_string(), members)].into()
}

fn last(world: &Arc<Mutex<World>>) -> Vec<TeamMember> {
    world.lock().unwrap().seen.last().unwrap().1.clone()
}

fn count(world: &Arc<Mutex<World>>) -> usize {
    world.lock().unwrap().seen.len()
}

#[test]
fn lists_teammates_by_lead_and_survives_odd_folders() {
    let root = tempfile::tempdir().unwrap();
    let team = |name: &str, text: String| {
        std::fs::create_dir_all(root.path().join(name)).unwrap();
        std::fs::write(root.path().join(name).join("config.json"), text).unwrap();
    };
    let lead = json!({ "name": "team-lead", "agentType": "team-lead" });
    team("a", json!({ "leadSessionId": "L1", "members": [lead, { "name": "researcher", "agentType": "general-purpose" }, { "name": "tester" }] }).to_string());
    team(
        "b",
        json!({ "leadSessionId": "L2", "members": [lead] }).to_string(),
    );
    team("c", "{ not json".into());
    team("d", json!({ "members": [{ "name": "x" }] }).to_string());
    let want = vec![
        member(None, "researcher", "general-purpose"),
        member(None, "tester", ""),
    ];
    assert_eq!(read_teams(root.path()), [("L1".to_string(), want)].into());
    assert!(read_teams(&root.path().join("missing")).is_empty());
}

#[test]
fn reports_a_team_once_and_again_when_it_changes_or_ends() {
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", false)],
        ..Default::default()
    });
    w.poll();
    assert_eq!(count(&world), 0);
    world.lock().unwrap().teams = team_of("L1", &["a"]);
    w.poll();
    w.poll();
    assert_eq!(count(&world), 1);
    assert_eq!(last(&world), vec![member(None, "a", "")]);
    world.lock().unwrap().teams.clear();
    w.poll(); // one poll of grace
    assert_eq!(count(&world), 1);
    w.poll();
    assert!(last(&world).is_empty());
}

#[test]
fn lists_the_subagents_still_running() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("abc").join("subagents");
    std::fs::create_dir_all(&dir).unwrap();
    let write = |f: &str, v: String| std::fs::write(dir.join(f), v).unwrap();
    write(
        "agent-1.meta.json",
        json!({ "agentType": "Explore", "description": "UX review", "finished": false })
            .to_string(),
    );
    write(
        "agent-2.meta.json",
        json!({ "agentType": "Explore", "description": "Flow review", "finished": true })
            .to_string(),
    );
    write(
        "agent-3.meta.json",
        json!({ "agentType": "Plan" }).to_string(),
    );
    write("agent-4.meta.json", "{ half".into());
    write("agent-1.jsonl", "not a meta file".into());
    write(
        "agent-arich-ui-46af.meta.json",
        json!({ "agentType": "rich-ui", "name": "rich-ui", "taskKind": "in_process_teammate" })
            .to_string(),
    );
    let transcript = root.path().join("abc.jsonl");
    assert_eq!(
        read_subagents(&transcript),
        vec![
            member(Some("1"), "UX review", "Explore"),
            member(Some("3"), "Plan", "Plan")
        ]
    );
    let teammate = read_subagent_metas(&transcript)
        .into_iter()
        .find(|m| m.teammate)
        .unwrap();
    assert_eq!(
        (
            teammate.id.as_str(),
            teammate.name.as_deref(),
            teammate.finished
        ),
        ("arich-ui-46af", Some("rich-ui"), false)
    );
    assert!(read_subagents(&root.path().join("none.jsonl")).is_empty());
}

#[test]
fn shows_a_subagent_at_once_and_drops_it_on_stop_even_if_the_folder_is_late() {
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", true)],
        subagents: Some(vec![]),
        ..Default::default()
    });
    w.note_subagent("t1", &hook(Phase::Start, "a1", "Explore"));
    let mut want = member(Some("a1"), "Explore", "Explore");
    want.state = Some(MemberState::Working);
    assert_eq!(last(&world), vec![want.clone()]);
    world.lock().unwrap().subagents = Some(vec![member(Some("a1"), "UX review", "Explore")]);
    w.poll();
    want.name = "UX review".into();
    assert_eq!(last(&world), vec![want]);
    w.note_subagent("t1", &hook(Phase::Stop, "a1", "Explore"));
    assert!(last(&world).is_empty());
}

#[test]
fn forgets_a_tab_that_is_gone() {
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", false)],
        ..Default::default()
    });
    w.note_subagent("t1", &hook(Phase::Start, "a1", "Plan"));
    world.lock().unwrap().tabs.clear();
    w.poll();
    assert!(last(&world).is_empty());
    world.lock().unwrap().tabs = vec![tab("t1", "L1", false)];
    w.note_subagent("t1", &hook(Phase::Start, "a2", "Explore"));
    let ids: Vec<_> = last(&world).into_iter().filter_map(|m| m.id).collect();
    assert_eq!(ids, ["a2"]);
}

#[test]
fn teammates_show_while_the_team_folder_lists_them() {
    let meta = SubagentMeta {
        id: "arich-ui-46af".into(),
        teammate: true,
        name: Some("rich-ui".into()),
        ..Default::default()
    };
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", true)],
        teams: team_of("L1", &["rich-ui"]),
        subagents: Some(vec![]),
        metas: Some(vec![meta]),
        ..Default::default()
    });
    let want = vec![member(Some("arich-ui-46af"), "rich-ui", "")];
    w.poll();
    assert_eq!(last(&world), want);
    world.lock().unwrap().teams.clear();
    w.poll();
    assert_eq!(last(&world), want);
    w.poll();
    assert!(last(&world).is_empty());
}

#[test]
fn drops_a_subagent_whose_meta_says_finished() {
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", true)],
        subagents: Some(vec![]),
        metas: Some(vec![]),
        ..Default::default()
    });
    w.note_subagent("t1", &hook(Phase::Start, "a1", "Explore"));
    assert_eq!(last(&world).len(), 1);
    world.lock().unwrap().metas = Some(vec![SubagentMeta {
        id: "a1".into(),
        finished: true,
        ..Default::default()
    }]);
    w.poll();
    assert!(last(&world).is_empty());
}

#[test]
fn tells_every_tab_again_after_a_reload() {
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", false)],
        teams: team_of("L1", &["a"]),
        ..Default::default()
    });
    w.poll();
    w.poll();
    assert_eq!(count(&world), 1);
    w.resend();
    assert_eq!(count(&world), 2);
}

#[test]
fn a_new_claude_session_in_a_tab_starts_over() {
    let (w, world) = watcher(World::default());
    w.note_subagent("t1", &hook(Phase::Start, "a1", "Explore")); // before the tab's first status
    world.lock().unwrap().tabs = vec![tab("t1", "L1", false)];
    w.poll();
    assert_eq!(last(&world).len(), 1);
    world.lock().unwrap().tabs = vec![tab("t1", "L2", false)];
    w.poll();
    assert!(last(&world).is_empty());
}

#[test]
fn takes_the_newest_teammate_of_a_name() {
    let meta = |id: &str| SubagentMeta {
        id: id.into(),
        teammate: true,
        name: Some("qa".into()),
        ..Default::default()
    };
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", true)],
        teams: team_of("L1", &["qa"]),
        subagents: Some(vec![]),
        metas: Some(vec![meta("aqa-1"), meta("aqa-2")]),
        ..Default::default()
    });
    w.poll();
    assert_eq!(last(&world)[0].id.as_deref(), Some("aqa-2"));
}

#[test]
fn a_teammate_is_one_row_and_a_plain_subagent_of_the_same_type_its_own() {
    let id = "aalpha-4474a75fc83f7776";
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", true)],
        teams: team_of("L1", &["alpha"]),
        subagents: Some(vec![]),
        metas: Some(vec![]),
        ..Default::default()
    });
    w.note_subagent("t1", &hook(Phase::Start, id, "alpha"));
    let rows = last(&world);
    assert_eq!((rows.len(), rows[0].id.as_deref()), (1, Some(id)));
    w.note_subagent("t1", &hook(Phase::Start, "a41a28fccf9af53f7", "alpha"));
    assert_eq!(last(&world).len(), 2);
}

const ALPHA: &str = "aalpha-4474a75fc83f7776";
const BETA: &str = "abeta-5dd4b7b92eec94cd";

fn two() -> (Arc<TeamWatcher>, Arc<Mutex<World>>) {
    let (w, world) = watcher(World {
        tabs: vec![tab("t1", "L1", false)],
        teams: team_of("L1", &["alpha", "beta"]),
        now: 100,
        ..Default::default()
    });
    w.poll();
    (w, world)
}

fn alpha(world: &Arc<Mutex<World>>) -> (Option<MemberState>, Option<String>) {
    let m = &last(world)[0];
    (m.state, m.activity.clone().or_else(|| m.tool.clone()))
}

#[test]
fn follows_what_a_member_does() {
    let (w, world) = two();
    w.note_subagent("t1", &hook(Phase::Start, ALPHA, "alpha"));
    let mut tool = hook(Phase::Tool, ALPHA, "alpha");
    tool.activity = Some("Read a.txt".into());
    w.note_subagent("t1", &tool);
    let read = Some("Read a.txt".to_string());
    assert_eq!(alpha(&world), (Some(MemberState::Working), read.clone()));
    let mut ask = hook(Phase::NeedsApproval, ALPHA, "alpha");
    ask.tool = Some("Bash".into());
    w.note_subagent("t1", &ask);
    assert_eq!(
        alpha(&world),
        (Some(MemberState::NeedsApproval), read.clone())
    );
    w.note_subagent("t1", &hook(Phase::Tool, ALPHA, "alpha"));
    assert_eq!(alpha(&world), (Some(MemberState::Working), read));
    w.note_subagent("t1", &hook(Phase::Stop, ALPHA, "alpha"));
    w.note_subagent("t1", &hook(Phase::Idle, ALPHA, "alpha"));
    assert_eq!(alpha(&world), (Some(MemberState::Idle), None));
    assert_eq!(last(&world)[1].state, None);
    w.note_subagent("t1", &hook(Phase::Start, ALPHA, "alpha"));
    assert_eq!(alpha(&world).0, Some(MemberState::Working));
}

#[test]
fn keeps_when_it_began_to_ask_and_drops_it_on_interrupt() {
    let (w, world) = two();
    let mut ask = hook(Phase::NeedsApproval, BETA, "beta");
    ask.tool = Some("Bash".into());
    w.note_subagent("t1", &ask);
    world.lock().unwrap().now = 200;
    w.note_subagent("t1", &ask);
    assert_eq!(last(&world)[1].asked_at, Some(100));
    w.interrupt("t1");
    let beta = last(&world)[1].clone();
    assert_eq!((beta.state, beta.asked_at), (Some(MemberState::Idle), None));
}

#[test]
fn a_stop_that_no_longer_lists_a_subagent_ends_it() {
    let (w, world) = two();
    w.note_subagent("t1", &hook(Phase::Start, ALPHA, "alpha"));
    w.note_subagent("t1", &hook(Phase::Start, "a41a28fccf9af53f7", "Explore"));
    w.note_running("t1", &[]);
    let rows: Vec<_> = last(&world)
        .into_iter()
        .map(|m| (m.name, m.state))
        .collect();
    assert_eq!(
        rows,
        [
            ("alpha".to_string(), Some(MemberState::Working)),
            ("beta".to_string(), None)
        ]
    );
}

#[test]
fn keeps_the_task_list_and_shows_the_task_a_member_works_on() {
    let (w, world) = two();
    let task = |created, id: &str, subject: Option<&str>, status: Option<&str>| TaskEvent {
        created,
        id: id.into(),
        subject: subject.map(String::from),
        owner: None,
        status: status.map(String::from),
    };
    w.note_task("t1", &task(true, "1", Some("read a"), None));
    w.note_task("t1", &task(true, "2", Some("count a"), None));
    let mut take = task(false, "1", None, Some("in_progress"));
    take.owner = Some("alpha".into());
    w.note_task("t1", &take);
    assert_eq!(last(&world)[0].task.as_deref(), Some("read a"));
    w.note_task("t1", &task(false, "1", None, Some("completed")));
    w.note_task("t1", &task(false, "2", None, Some("deleted")));
    let tasks = world.lock().unwrap().tasks.last().unwrap().clone();
    assert_eq!(
        serde_json::to_value(tasks).unwrap(),
        json!([{ "id": "1", "subject": "read a", "status": "completed", "owner": "alpha" }])
    );
    assert_eq!(last(&world)[0].task, None);
}
