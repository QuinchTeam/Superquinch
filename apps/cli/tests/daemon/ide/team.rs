//! Exercise the actual ACP bridge and owner with the offline fake and pinned,
//! isolated protocol peers.
use super::*;

#[path = "team/harnesses.rs"]
mod harnesses;

const GOAL: &str = "Review café\nand θ";
const REPORT: &str =
    "\n### logic\n\nwords=6 lines=4 bytes=36\n\n### tests\n\nwords=7 lines=4 bytes=40\n";

fn template(second: &str, unmetered: bool) -> Value {
    json!({"teams":[{
        "name":"review","repository":"demo",
        "roles":[
            {"label":"logic","profile":"dev","brief":"Check behavior."},
            {"label":"tests","profile":second,"brief":"Find missing tests."}
        ],
        "parallel":2,"elapsed_ms":60000,"allow_unmetered":unmetered
    }]})
}

fn fake() -> Fixture {
    let f = Fixture::new();
    save(&f.h.dir.join("teams.json"), &template("other", false));
    f
}

fn team(h: &Harness) -> Editor {
    Editor::open(h, "dev", Some("review"))
}

fn scope(h: &Harness) -> Value {
    json!({"cwd":h._root.path().join("work"),"mcpServers":[]})
}

fn reopen(h: &Harness, session: &str) -> Value {
    let mut params = scope(h);
    params["sessionId"] = json!(session);
    params
}

fn denied(editor: &mut Editor, method: &str, params: Value) {
    editor.request(method, params);
    let (reply, updates) = editor.reply();
    assert!(
        reply["error"].is_object() && updates.is_empty(),
        "{reply} {updates:?}"
    );
}

fn listing(editor: &mut Editor) -> Vec<String> {
    let (page, updates) = editor.call("session/list", json!({}));
    assert!(updates.is_empty() && page.get("nextCursor").is_none());
    page["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| field(s, "sessionId"))
        .collect()
}

// The CLI owner can see both roots. Only the lead can address the ACP thread.
fn peer(h: &Harness, lead: &str, second: &str) -> String {
    let list = h.ok(&["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|s| s["parent"].is_null()));
    assert!(
        rows.iter()
            .any(|s| s["id"] == lead && s["profile"] == "dev")
    );
    let other = rows.iter().find(|s| s["profile"] == second).unwrap();
    let id = field(other, "id");
    assert_ne!(id, lead);
    id
}

fn only_plan(h: &Harness) -> String {
    let plans = h.ok(&["plan", "list"]);
    let rows = plans["plans"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    field(&rows[0], "plan")
}

fn report(updates: &[Value], lead: &str, plan: &str, expected: &str) {
    let answer = text(updates, lead, "agent_message_chunk");
    assert!(answer.starts_with(&format!("[Plan {plan}]\n")), "{answer}");
    assert!(answer.ends_with(expected), "{answer}");
    assert_eq!(answer.matches("### ").count(), 2);
}

#[test]
fn single_objective_runs_both_scoped_roles_and_replays_without_redispatch() {
    let f = fake();
    let h = &f.h;
    let mut editor = team(h);
    let lead = editor.create(&scope(h));
    let other = peer(h, &lead, "other");
    editor.prompt(&lead, GOAL);
    let live = editor.terminal("end_turn");
    let plan = only_plan(h);
    report(&live, &lead, &plan, REPORT);
    let done = h.ok(&["plan", "show", &plan]);
    assert_eq!(done["view"]["done"], true);
    let attempts = done["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    for (role, expected) in [("logic", &lead), ("tests", &other)] {
        let attempt = attempts.iter().find(|row| row["label"] == role).unwrap();
        assert_eq!(attempt["session"].as_str(), Some(expected.as_str()));
        assert_eq!(attempt["attempt"], 1);
        assert_eq!(h.ok(&["session", "inspect", expected])["running"], false);
        h.rejected(&["task", "assign", expected, "count"], -32005);
    }
    let mut solo = Editor::connect(h, "dev");
    let ordinary = solo.create(&scope(h));
    assert_eq!(listing(&mut solo), [ordinary.as_str()]);
    assert_eq!(listing(&mut editor), [lead.as_str()]);
    denied(&mut solo, "session/load", reopen(h, &lead));
    denied(&mut editor, "session/load", reopen(h, &ordinary));
    denied(&mut editor, "session/load", reopen(h, &other));
    let mut member = Editor::connect(h, "other");
    assert!(listing(&mut member).is_empty());
    denied(&mut member, "session/load", reopen(h, &other));
    member.eof();
    solo.eof();
    editor.eof();

    let history = h.ok(&["session", "history"]);
    assert!(!history.to_string().contains("café"));
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let mut editor = team(h);
    assert_eq!(listing(&mut editor), [lead.as_str()]);
    let (_, loaded) = editor.call("session/load", reopen(h, &lead));
    assert_eq!(text(&loaded, &lead, "user_message_chunk"), GOAL);
    report(&loaded, &lead, &plan, REPORT);
    editor.eof();
    let mut editor = team(h);
    let (_, resumed) = editor.call("session/resume", reopen(h, &lead));
    assert!(resumed.is_empty());
    editor.eof();
    assert_eq!(h.ok(&["plan", "show", &plan]), done);
    assert_eq!(h.ok(&["session", "history"]), history);
    assert!(!f.journal.exists());
}

#[test]
fn team_selection_denies_tools_and_fails_closed_on_policy_change() {
    let f = fake();
    let h = &f.h;
    let mut wrong = Editor::open(h, "other", Some("review"));
    denied(&mut wrong, "session/new", scope(h));
    wrong.eof();
    let mut editor = team(h);
    denied(&mut editor, "session/new", f.params.clone());
    let lead = editor.create(&scope(h));
    let before = h.ok(&["session", "history"]);
    editor.prompt(&lead, PROMPT);
    let (reply, updates) = editor.reply();
    assert!(reply["error"].is_object() || reply["result"]["stopReason"] == "refusal");
    assert!(updates.is_empty());
    assert_eq!(h.ok(&["session", "history"]), before);
    editor.prompt(&lead, GOAL);
    editor.terminal("end_turn");
    let finished = h.ok(&["session", "history"]);
    let mut changed = template("other", false);
    changed["teams"][0]["roles"][1]["brief"] = json!("Altered brief.");
    save(&h.dir.join("teams.json"), &changed);
    editor.prompt(&lead, "do not run");
    let (reply, updates) = editor.reply();
    assert!(reply["error"].is_object() || reply["result"]["stopReason"] == "refusal");
    assert!(updates.is_empty());
    editor.eof();
    let mut editor = team(h);
    assert!(listing(&mut editor).is_empty());
    for method in ["session/load", "session/resume"] {
        denied(&mut editor, method, reopen(h, &lead));
    }
    editor.eof();
    assert!(!f.journal.exists());
    assert_eq!(h.ok(&["session", "history"]), finished);
}

fn mixed(approvals: bool) -> Harness {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    h.ok(&["profile", "register", "dev"]);
    let workspace = repository(&h, &["dev", "unit"]);
    let binary = h._root.path().join("team-peer");
    let home = h._root.path().join("home");
    DirBuilder::new().mode(0o700).create(&home).unwrap();
    fs::write(&binary, include_bytes!("../../fixtures/agy.sh")).unwrap();
    fs::set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
    let mut policy = json!({"profiles":[{
        "name":"unit","provider":"antigravity","workspace":workspace,
        "binary":binary,"home":home,"trusted":true,"approvals":approvals
    }]});
    let path = h.dir.join("providers.json");
    save(&path, &policy);
    policy["profiles"][0]["sha256"] = h.ok(&["profile", "discover", "unit"])["sha256"].clone();
    save(&path, &policy);
    h.ok(&["profile", "register", "unit", "--provider", "antigravity"]);
    save(&h.dir.join("teams.json"), &template("unit", true));
    h
}

#[test]
fn team_cannot_enroll_a_native_profile_with_interactive_approvals() {
    let h = mixed(true);
    let mut editor = team(&h);
    denied(&mut editor, "session/new", scope(&h));
    editor.eof();
    assert_eq!(h.ok(&["session", "list"])["sessions"], json!([]));
}

#[test]
fn native_member_requires_explicit_unmetered_budget_and_current_workspace_membership() {
    let h = mixed(false);
    let mut editor = team(&h);
    save(&h.dir.join("teams.json"), &template("unit", false));
    denied(&mut editor, "session/new", scope(&h));
    save(&h.dir.join("teams.json"), &template("unit", true));
    let policy = h.dir.join("workspaces.json");
    let mut restricted: Value = serde_json::from_slice(&fs::read(&policy).unwrap()).unwrap();
    restricted["repositories"][0]["profiles"] = json!(["dev"]);
    save(&policy, &restricted);
    denied(&mut editor, "session/new", scope(&h));
    editor.eof();
    assert_eq!(h.ok(&["session", "list"])["sessions"], json!([]));
    assert_eq!(h.ok(&["plan", "list"])["plans"], json!([]));
}

#[test]
fn cancelling_a_team_turn_waits_for_the_scripted_role_to_stop() {
    let h = mixed(false);
    let mut editor = team(&h);
    let lead = editor.create(&scope(&h));
    let other = peer(&h, &lead, "unit");
    editor.prompt(&lead, "hold");
    providers::wait(&h, &other, |row| {
        row["running"] == true && row["preview"] == "hold"
    });
    let progress = editor.read();
    assert_eq!(progress["method"], "session/update");
    let plan = only_plan(&h);
    let prefix = text(&[progress["params"].clone()], &lead, "agent_message_chunk");
    assert!(prefix.starts_with(&format!("[Plan {plan}]")), "{prefix}");
    editor.cancel(&lead);
    editor.terminal("cancelled");
    editor.eof();
    let stopped = h.ok(&["plan", "show", &plan]);
    assert_eq!(stopped["view"]["done"], true);
    let roles = stopped["view"]["tasks"].as_array().unwrap();
    assert!(
        roles
            .iter()
            .any(|t| t["label"] == "tests" && t["state"] == "cancelled")
    );
    assert_eq!(h.ok(&["session", "inspect", &other])["running"], false);
}

// The shell peer waits on a private FIFO. A nonblocking writer bounds the
// test even if the peer unexpectedly exits before opening the read end.
fn release(fifo: &Path) {
    use rustix::fs::{Mode, OFlags, open};
    let deadline = Instant::now() + WAIT;
    loop {
        match open(fifo, OFlags::WRONLY | OFlags::NONBLOCK, Mode::empty()) {
            Ok(writer) => {
                fs::File::from(writer).write_all(b"proceed\n").unwrap();
                return;
            }
            Err(rustix::io::Errno::NXIO) if Instant::now() < deadline => thread::yield_now(),
            Err(e) => panic!("scripted role did not reach the barrier: {e}"),
        }
    }
}

#[test]
fn closing_the_editor_detaches_from_a_running_team_and_replays_once() {
    use rustix::fs::{Mode, mkfifoat};
    let h = mixed(false);
    let home = h._root.path().join("home");
    let dir = fs::File::open(&home).unwrap();
    mkfifoat(&dir, "release", Mode::RUSR | Mode::WUSR).unwrap();
    let mut editor = team(&h);
    let lead = editor.create(&scope(&h));
    let other = peer(&h, &lead, "unit");
    editor.prompt(&lead, "teamcheckpoint");
    providers::wait(&h, &other, |row| {
        row["running"] == true && row["preview"] == "ready"
    });
    let plan = only_plan(&h);
    editor.disconnect(Some(&lead));
    assert_eq!(h.ok(&["session", "inspect", &other])["running"], true);
    release(&home.join("release"));
    let completed = h.ok(&["plan", "wait", &plan, "--timeout", "15"]);
    assert_eq!(completed["attempts"].as_array().unwrap().len(), 2);
    let mut editor = team(&h);
    let (_, loaded) = editor.call("session/load", reopen(&h, &lead));
    assert_eq!(text(&loaded, &lead, "user_message_chunk"), "teamcheckpoint");
    report(
        &loaded,
        &lead,
        &plan,
        "\n### logic\n\nwords=3 lines=3 bytes=31\n\n### tests\n\nreadyreleased\n",
    );
    editor.eof();
    assert_eq!(
        fs::read_to_string(home.join("invocations")).unwrap(),
        "invoked\n"
    );
    assert_eq!(only_plan(&h), plan);
}

#[test]
fn closed_role_allows_history_but_requires_a_new_thread_for_work() {
    let f = fake();
    let h = &f.h;
    let mut editor = team(h);
    let lead = editor.create(&scope(h));
    let other = peer(h, &lead, "other");
    editor.prompt(&lead, GOAL);
    editor.terminal("end_turn");
    editor.eof();
    h.ok(&["session", "cancel", &other]);
    let prior = h.ok(&["session", "history"]);
    let mut editor = team(h);
    let (_, loaded) = editor.call("session/load", reopen(h, &lead));
    report(&loaded, &lead, &only_plan(h), REPORT);
    editor.prompt(&lead, "Try again");
    let refusal = editor.terminal("refusal");
    assert!(text(&refusal, &lead, "agent_message_chunk").contains("new team thread"));
    assert_eq!(h.ok(&["session", "history"]), prior);
    editor.eof();
}

#[test]
fn noninteractive_role_denies_an_in_turn_request_and_records_the_decision() {
    let h = mixed(false);
    let mut editor = team(&h);
    let lead = editor.create(&scope(&h));
    let other = peer(&h, &lead, "unit");
    editor.prompt(&lead, "approval");
    // terminal rejects any intervening session/request_permission.
    let updates = editor.terminal("end_turn");
    assert!(text(&updates, &lead, "agent_message_chunk").ends_with("### tests\n\ndenied\n"));
    let history = h.ok(&["session", "history"]);
    let mut decisions = history["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["type"] == "permission_resolved");
    let denial = decisions.next().unwrap();
    assert_eq!(denial["session"], other);
    assert_eq!(denial["allowed"], false);
    assert!(decisions.next().is_none());
    editor.eof();
}

#[tokio::test]
async fn dashboard_holds_the_third_role_while_the_second_settles_and_the_editor_reconnects() {
    use rustix::fs::{Mode, mkfifoat};
    use superquinch_dashboard::{Action, Dashboard};

    let h = mixed(false);
    let home = h._root.path().join("home");
    let dir = fs::File::open(&home).unwrap();
    mkfifoat(&dir, "release", Mode::RUSR | Mode::WUSR).unwrap();
    let mut inventory = template("unit", true);
    let team_config = &mut inventory["teams"][0];
    team_config["parallel"] = json!(1);
    team_config["roles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"label":"docs","profile":"dev","brief":"Read the guide."}));
    save(&h.dir.join("teams.json"), &inventory);
    let mut editor = team(&h);
    let lead = editor.create(&scope(&h));
    let list = h.ok(&["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    let native = field(rows.iter().find(|s| s["profile"] == "unit").unwrap(), "id");
    editor.prompt(&lead, "teamcheckpoint");
    providers::wait(&h, &native, |row| {
        row["running"] == true && row["preview"] == "ready"
    });
    let id = only_plan(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let view = ui.read(Some(lead.clone())).await.unwrap();
    let plan = view.selected.unwrap().plan.unwrap();
    assert_eq!(plan.id, id);
    assert_eq!(plan.affected.len(), 3);
    assert!(plan.can_change && !plan.paused);
    let control = |cursor, revision, paused| Action::ControlPlan {
        plan: id.clone(),
        session: lead.clone(),
        cursor,
        revision,
        paused,
    };
    assert!(
        ui.act(control(view.cursor - 1, plan.revision, true))
            .await
            .is_err()
    );
    assert!(
        ui.act(control(view.cursor, plan.revision + 1, true))
            .await
            .is_err()
    );
    ui.act(control(view.cursor, plan.revision, true))
        .await
        .unwrap();
    let held = ui.read(Some(lead.clone())).await.unwrap();
    assert!(held.events.iter().any(|e| e.title == "Scheduling paused"));
    let paused = held.selected.unwrap().plan.unwrap();
    assert!(paused.paused);
    assert_eq!(h.ok(&["session", "inspect", &native])["running"], true);
    release(&home.join("release"));
    providers::wait(&h, &native, |row| row["running"] == false);
    assert!(
        ui.act(control(held.cursor, paused.revision, false))
            .await
            .is_err()
    );
    let settled = h.ok(&["plan", "show", &id]);
    assert_eq!(settled["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(settled["view"]["tasks"][2]["state"], "ready");
    editor.disconnect(Some(&lead));
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let mut editor = team(&h);
    let (_, loaded) = editor.call("session/load", reopen(&h, &lead));
    let partial = text(&loaded, &lead, "agent_message_chunk");
    assert!(
        partial.contains("Scheduling paused") && partial.contains("docs ready"),
        "{partial}"
    );
    assert_eq!(h.ok(&["plan", "show", &id]), settled);
    let view = ui.read(Some(lead.clone())).await.unwrap();
    let plan = view.selected.unwrap().plan.unwrap();
    assert!(plan.paused && plan.can_change);
    ui.act(control(view.cursor, plan.revision, false))
        .await
        .unwrap();
    let done = h.ok(&["plan", "wait", &id, "--timeout", "15"]);
    assert_eq!(done["attempts"].as_array().unwrap().len(), 3);
    for row in rows {
        let session = field(row, "id");
        let page = h.ok(&["session", "history", &session]);
        let decisions: Vec<_> = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["type"] == "plan_controlled")
            .map(|event| event["paused"].as_bool().unwrap())
            .collect();
        assert_eq!(decisions, [true, false]);
    }
    assert!(
        ui.read(Some(lead.clone()))
            .await
            .unwrap()
            .selected
            .unwrap()
            .plan
            .is_none()
    );
    editor.eof();
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&["plan", "show", &id]), done);
    assert_eq!(
        fs::read_to_string(home.join("invocations")).unwrap(),
        "invoked\n"
    );
}
