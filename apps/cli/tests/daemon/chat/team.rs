//! A single pinned account can serve distinct workers. The peer checks native
//! thread reuse and the actual reports sent back to the lead over stdio.
use super::*;
use superquinch_protocol::{ChatScope, Harness as Provider, Recruit, TeamConfig, TeamStep};

const ROUTING: &str = r#"
read_frame initialized
IFS= read -r expected < "$HOME/expected-cwd"
[ "$PWD" = "$expected" ]
emit() { sed "s/same-thread/$thread/g" "$HOME/$1"; }
IFS= read -r frame
case "$frame" in
  *'"method":"thread/start"'*)
    op=start
    case "$frame" in
      *'"dynamicTools":'*'"name":"superquinch_assign"'*) thread=captain ;;
      *) thread=member-$$ ;;
    esac ;;
  *'"method":"thread/read"'*)
    op=resume
    case "$frame" in
      *'"threadId":"captain"'*) thread=captain ;;
      *) thread=$(cat "$HOME/apple-id")
         case "$frame" in *'"threadId":"'"$thread"'"'*) ;; *) exit 7 ;; esac ;;
    esac
    emit inspect
    read_frame thread/resume ;;
  *) exit 5 ;;
esac
emit "$op"
read_frame turn/start
printf '%s %s\n' "$op" "$thread" >> "$HOME/invocations"
# Start the turn before asking the host to stage work. Send its final message last.
sed -n '1p' "$HOME/answer-start"
case "$thread:$frame" in
  captain:*'Superquinch update.'*'"text":"Wait for my update."'*)
    : > "$HOME/busy"
    read_frame turn/interrupt
    echo '{"id":5,"result":{}}'
    echo '{"method":"turn/completed","params":{"threadId":"captain","turn":{"id":"t","status":"interrupted"}}}'
    exit 0 ;;
  captain:*'"text":"Can you create workers?"'*) reply='Which workers do you need?' ;;
  captain:*'"text":"Plan both."'*|captain:*'"text":"Revisit apple."'*|captain:*'"text":"Create one Codex worker and one Claude worker."'*)
    reply=discarded
    if [ "$op" = start ]; then batch=both; else batch=reuse; fi
    # With a code_mode_only model and no helper, exec fails inside Codex.
    # The turn can still finish with a reply and no request to the daemon.
    case " $* " in
      *' -c features.code_mode.direct_only_tool_namespaces=["functions"] '*) ;;
      *) sed "1d;s/same-thread/$thread/g;s/note-start/Host executable missing/g" "$HOME/answer-start"
         exit 0 ;;
    esac
    cat "$HOME/$batch-start"
    IFS= read -r ack
    case "$ack" in *'"id":0'*'"success":true'*) ;; *) exit 11 ;; esac
    echo staged > "$HOME/ack"
    cat "$HOME/$batch-end"
    if [ -f "$HOME/abort" ]; then exit 9; fi ;;
  captain:*'Superquinch update.'*'"text":"Review quoted notes."'*) reply='Reviewed once' ;;
  captain:*'Superquinch review.'*'worker_reports'*'subagents incomplete'*) reply='Delegation incomplete' ;;
  captain:*'apple receipt'*'pear receipt'*) reply='Combined answer' ;;
  captain:*'apple receipt'*'no verified result'*) reply='Incomplete answer' ;;
  captain:*'revised receipt'*) reply='Revised answer' ;;
  captain:*'Superquinch review.'*'worker_reports'*'created'*) reply='Antigravity answered' ;;
  captain:*'Superquinch review.'*'apple receipt'*) reply='Manual report still pending' ;;
  captain:*'Superquinch review.'*'"text":"Manual report. Pears cost four."'*) reply='Manual finding incorporated' ;;
  member-*:*'requires 4 new native subagent'*'"text":"Read the apple notes."'*)
    [ "$op" = start ]
    echo "$thread" > "$HOME/apple-id"
    emit children
    reply='apple receipt' ;;
  member-*:*'requires 4 new native subagent'*'"text":"Check pear costs."'*)
    reply='Four subagents completed the task.' ;;
  member-*:*'requires 4 new native subagent'*'"text":"Check the apple notes again."'*)
    [ "$op" = resume ]
    emit stale
    reply='revised receipt' ;;
  member-*:*'"text":"Read the apple notes."'*)
    [ "$op" = start ]
    echo "$thread" > "$HOME/apple-id"
    reply='apple receipt' ;;
  member-*:*'"text":"Check pear costs."'*)
    [ "$op" = start ]
    if [ -f "$HOME/fail-pear" ]; then exit 10; fi
    reply='pear receipt' ;;
  member-*:*'"text":"Check the apple notes again."'*) [ "$op" = resume ]; reply='revised receipt' ;;
  *) exit 8 ;;
esac
sed "1d;s/same-thread/$thread/g;s/note-start/$reply/g" "$HOME/answer-start"
"#;

fn batch(home: &Path, name: &str, jobs: Value) {
    let args = json!({"jobs":jobs});
    let mut item = json!({"id":"call_2","type":"dynamicToolCall","status":"inProgress",
        "namespace":null,"tool":"superquinch_assign","arguments":args});
    let frame = |method: &str, item: &Value| json!({"method":method,"params":{"threadId":"captain","turnId":"t","item":item}});
    let request = json!({"id":0,"method":"item/tool/call","params":{"threadId":"captain","turnId":"t",
        "callId":item["id"],"namespace":null,"tool":item["tool"],"arguments":args}});
    write(
        &home.join(format!("{name}-start")),
        &format!("{}\n{request}\n", frame("item/started", &item)),
        0o600,
    );
    item["status"] = json!("completed");
    item["success"] = json!(true);
    write(
        &home.join(format!("{name}-end")),
        &format!("{}\n", frame("item/completed", &item)),
        0o600,
    );
}

fn configure_team(h: &Harness) -> ChatScope {
    let selected = h._root.path().join("selected project");
    DirBuilder::new().mode(0o700).create(&selected).unwrap();
    configure_team_in(h, Some(&selected))
}

fn configure_team_in(h: &Harness, folder: Option<&Path>) -> ChatScope {
    let root = h._root.path();
    let home = root.join("home");
    let work = root.join("work");
    for dir in [&home, &work] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    let binary = root.join("team-peer");
    let (init, _) = include_str!("../../fixtures/codex.sh")
        .split_once("read_frame initialized")
        .unwrap();
    write(&binary, &format!("{init}{ROUTING}"), 0o700);
    let scope = project::grant(&h.dir, folder).unwrap();
    let cwd = project::resolve(&h.dir, &scope).unwrap();
    expected_cwd(&home, &cwd);
    providers::codex::replies(&home, &cwd, "note");
    batch(
        &home,
        "both",
        json!([
            {"target":"new-1","task":"Read the apple notes."},
            {"target":"new-1","task":"Check pear costs."}
        ]),
    );
    batch(
        &home,
        "reuse",
        json!([{"target":"worker-1","task":"Check the apple notes again."}]),
    );
    let mut policy = json!({"profiles":[{"name":"dev","provider":"codex","binary":binary,
        "workspace":work,"home":home,"trusted":true}]});
    let path = h.dir.join("providers.json");
    write(&path, &policy.to_string(), 0o600);
    policy["profiles"][0]["sha256"] = h.ok(&["profile", "discover", "dev"])["sha256"].clone();
    write(&path, &policy.to_string(), 0o600);
    h.ok(&["profile", "register", "dev", "--provider", "codex"]);
    scope
}

fn recruit(name: &str, handoff: bool) -> Recruit {
    Recruit {
        profile: ProfileId::new(name).unwrap(),
        handoff,
        settings: Default::default(),
    }
}

fn plan(lead: Option<SessionRef>) -> ChatAction {
    team_plan(lead, vec![recruit("dev", false)])
}

fn team_plan(lead: Option<SessionRef>, recruits: Vec<Recruit>) -> ChatAction {
    let (text, count) = match lead {
        Some(_) => ("Revisit apple.", 3),
        None => ("Plan both.", 1),
    };
    team_message(lead, recruits, count, text)
}

fn team_message(
    lead: Option<SessionRef>,
    recruits: Vec<Recruit>,
    count: usize,
    text: &str,
) -> ChatAction {
    let target = lead.map_or_else(|| spawn("dev"), |session| ChatTarget::Member { session });
    let config = TeamConfig {
        coordinate: true,
        limit: 2,
        members: vec![Default::default(); count],
        recruits,
    };
    ChatAction::Post {
        lead,
        title: None,
        targets: vec![target],
        text: Some(Text::new(text).unwrap()),
        step: Some(TeamStep::User {
            summary_only: false,
            config: Some(Box::new(config)),
        }),
    }
}

async fn launch(h: &Harness, scope: ChatScope) -> (Dashboard, SessionRef) {
    let ui = Dashboard::new(Some(h.dir.clone()));
    let receipt = ui.desktop_action(plan(None), Some(scope)).await.unwrap();
    assert_eq!(receipt.sessions, [receipt.lead]);
    (ui, receipt.lead)
}

fn reports(chat: &Conversation, source: u16, manual: u16) -> Value {
    let review = chat.posts.last().unwrap();
    assert_eq!(review.step, Some(TeamStep::Review { source }));
    assert_eq!(review.deliveries.len(), 1);
    let value: Value = serde_json::from_str(review.text.as_deref().unwrap()).unwrap();
    assert_eq!(value["source"], source);
    assert_eq!(value["manual_handoffs"], manual);
    value["worker_reports"].clone()
}

// Read the atomic history until every post exists. The dashboard's separate
// summary and history reads can legitimately disagree while the room grows.
async fn settled_at(h: &Harness, ui: &Dashboard, lead: SessionRef, expected: u16) -> Conversation {
    let data = DataDir::existing(&h.dir).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let Reply::ChatPage { total, .. } =
                rpc(&data, Call::ChatHistory { lead, before: None }).await
            else {
                panic!()
            };
            if total >= expected {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    let chat = settled(ui, lead).await;
    assert!(result.is_ok(), "{}", serde_json::to_string(&chat).unwrap());
    assert_eq!(chat.total, expected);
    chat
}

#[tokio::test]
async fn desktop_map_sees_all_seven_workers_across_a_page_boundary() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let home = h._root.path().join("home");
    let mut jobs = vec![json!({"target":"new-1","task":"Check pear costs."}); 7];
    jobs[0]["task"] = json!("Read the apple notes.");
    batch(&home, "both", Value::Array(jobs));
    let mut action = plan(None);
    let ChatAction::Post {
        step: Some(TeamStep::User {
            config: Some(config),
            ..
        }),
        ..
    } = &mut action
    else {
        panic!()
    };
    config.limit = 7;
    let ui = Dashboard::new(Some(h.dir.clone()));
    let lead = ui.desktop_action(action, Some(scope)).await.unwrap().lead;
    let ordinary = settled_at(&h, &ui, lead, 9).await;
    assert_eq!(ordinary.posts.len(), 6);
    let desktop = ui
        .desktop_conversations(Some(lead.to_string()), None)
        .await
        .unwrap()
        .selected
        .unwrap();
    assert_eq!(desktop.members.len(), 8);
    assert_eq!(desktop.posts.len(), 8);
    for (index, member) in desktop.members[1..].iter().enumerate() {
        let job = &desktop.posts[index];
        assert_eq!(job.step, Some(TeamStep::Assignment { source: 0 }));
        assert_eq!(job.deliveries[0].session, member.session);
        assert_eq!(job.deliveries[0].status, "completed");
    }
    check_response(&desktop, 7, lead, "Combined answer");
    let earlier = ui
        .desktop_conversations(Some(lead.to_string()), Some(desktop.posts[0].offset))
        .await
        .unwrap()
        .selected
        .unwrap();
    assert_eq!(earlier.posts.len(), 1);
    assert_eq!(earlier.posts[0].offset, 0);
    stop(&h, daemon);
}

#[tokio::test]
async fn assigned_workers_report_separately_and_resume_after_restart() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let (ui, lead) = launch(&h, scope).await;
    let first = settled_at(&h, &ui, lead, 4).await;
    assert_eq!(first.members.len(), 3);
    assert_eq!(
        first.posts[0].step,
        Some(TeamStep::User {
            config: None,
            summary_only: false
        })
    );
    assert_eq!(first.team.as_ref().unwrap().config.limit, 2);
    let apple = first.members[1].session;
    let pear = first.members[2].session;
    assert_ne!(apple, pear);
    for (index, worker, task, report) in [
        (1, apple, "Read the apple notes.", "apple receipt"),
        (2, pear, "Check pear costs.", "pear receipt"),
    ] {
        let post = &first.posts[index];
        assert_eq!(post.step, Some(TeamStep::Assignment { source: 0 }));
        assert_eq!(post.text.as_deref(), Some(task));
        assert_eq!(post.deliveries.len(), 1);
        assert!(post.deliveries[0].spawned);
        check_response(&first, index, worker, report);
    }
    assert_ne!(
        first.posts[1].deliveries[0].task,
        first.posts[2].deliveries[0].task
    );
    assert_eq!(
        reports(&first, 0, 0),
        json!([
            {"worker":1,"status":"completed","body":"apple receipt","truncated":false,"subagents":{"started":0,"completed":0}},
            {"worker":2,"status":"completed","body":"pear receipt","truncated":false,"subagents":{"started":0,"completed":0}}
        ])
    );
    check_response(&first, 3, lead, "Combined answer");
    assert!(!serde_json::to_string(&first).unwrap().contains("discarded"));
    let calls = h._root.path().join("home/invocations");
    let before = fs::read_to_string(&calls).unwrap();
    let turns = before.lines().collect::<Vec<_>>();
    assert_eq!(turns.len(), 4);
    assert_eq!(turns[0], "start captain");
    assert_ne!(turns[1], turns[2]);
    assert_eq!(turns[3], "resume captain");
    let history = h.ok(&["session", "history"]).to_string();
    for private in [
        "Read the apple notes.",
        "pear receipt",
        "worker_reports",
        "Combined answer",
    ] {
        assert!(!history.contains(private));
    }
    stop(&h, daemon);
    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let recovered = page(&ui, lead).await;
    assert_eq!(
        serde_json::to_value(&recovered).unwrap(),
        serde_json::to_value(&first).unwrap()
    );
    assert_eq!(fs::read_to_string(&calls).unwrap(), before);
    ui.desktop_action(plan(Some(lead)), None).await.unwrap();
    let second = settled_at(&h, &ui, lead, 7).await;
    assert_eq!(second.members.len(), 3);
    let review = second.posts.len() - 1;
    let assignment = &second.posts[review - 1];
    assert_eq!(assignment.step, Some(TeamStep::Assignment { source: 4 }));
    assert!(!assignment.deliveries[0].spawned);
    check_response(&second, review - 1, apple, "revised receipt");
    assert_eq!(
        reports(&second, 4, 0),
        json!([
            {"worker":1,"status":"completed","body":"revised receipt","truncated":false,"subagents":{"started":0,"completed":0}}
        ])
    );
    check_response(&second, review, lead, "Revised answer");
    assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 7);

    let mut summary = plan(Some(lead));
    let ChatAction::Post {
        step: Some(TeamStep::User { summary_only, .. }),
        text,
        ..
    } = &mut summary
    else {
        panic!()
    };
    *summary_only = true;
    *text = Some(Text::new("Review quoted notes.").unwrap());
    ui.desktop_action(summary, None).await.unwrap();
    let quoted = settled_at(&h, &ui, lead, 8).await;
    check_response(&quoted, quoted.posts.len() - 1, lead, "Reviewed once");
    assert!(quoted.team.as_ref().unwrap().config.coordinate);
    assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 8);
    stop(&h, daemon);
}

#[tokio::test]
async fn required_subagents_use_each_workers_current_turn_and_survive_restart() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team_in(&h, None);
    let home = h._root.path().join("home");
    let frames = |id: usize, kind: &str, n: usize| {
        let item = json!({"id":format!("event-{n}"),"type":"subAgentActivity","kind":kind,
            "agentThreadId":format!("private-child-{id}"),"model":"native-model"});
        ["item/started", "item/completed"].map(|method| {
            format!("{}\n",json!({"method":method,"params":{"threadId":"same-thread","turnId":"t","item":item}}))
        }).concat()
    };
    let mut children = String::new();
    for id in 0..4 {
        children.push_str(&frames(id, "started", 2 * id));
        children.push_str(&frames(id, "completed", 2 * id + 1));
    }
    // Duplicate notifications cannot raise the count. A later wait on a
    // previous agent is visible activity, but is not a new delegation.
    children.push_str(&frames(0, "completed", 9));
    write(&home.join("children"), &children, 0o600);
    write(&home.join("stale"), &frames(0, "completed", 1), 0o600);
    let strict = |lead| {
        let mut action = plan(lead);
        let ChatAction::Post {
            step: Some(TeamStep::User {
                config: Some(cfg), ..
            }),
            ..
        } = &mut action
        else {
            unreachable!()
        };
        let settings = serde_json::from_value(json!({"subagents":{"require":4}})).unwrap();
        if lead.is_none() {
            cfg.recruits[0].settings = settings;
        } else {
            cfg.members[1] = settings;
        }
        action
    };
    let ui = Dashboard::new(Some(h.dir.clone()));
    let lead = ui
        .desktop_action(strict(None), Some(scope))
        .await
        .unwrap()
        .lead;
    let first = settled_at(&h, &ui, lead, 4).await;
    let summaries = reports(&first, 0, 0);
    assert_eq!(first.members[1].agents.len(), 4);
    assert!(first.members[2].agents.is_empty());
    assert_eq!(
        summaries[0]["subagents"],
        json!({"required":4,"started":4,"completed":4})
    );
    assert_eq!(
        summaries[1]["subagents"],
        json!({"required":4,"started":0,"completed":0})
    );
    assert_eq!(summaries[0]["status"], "completed");
    assert_eq!(summaries[1]["status"], "subagents incomplete");
    assert_eq!(first.posts[1].deliveries[0].status, "completed");
    let direct = &first.posts[2].deliveries[0];
    assert_eq!(direct.status, "subagents_incomplete");
    assert_eq!(
        direct.body.as_deref(),
        Some("Four subagents completed the task.")
    );
    assert!(direct.subagents.unwrap().incomplete());
    assert!(!summaries.to_string().contains("private-child"));
    check_response(&first, 3, lead, "Delegation incomplete");
    stop(&h, daemon);
    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let recovered = page(&ui, lead).await;
    assert_eq!(
        serde_json::to_value(&recovered).unwrap(),
        serde_json::to_value(&first).unwrap()
    );
    ui.desktop_action(strict(Some(lead)), None).await.unwrap();
    let second = settled_at(&h, &ui, lead, 7).await;
    let last = reports(&second, 4, 0);
    assert_eq!(last[0]["subagents"], summaries[1]["subagents"]);
    assert_eq!(last[0]["status"], "subagents incomplete");
    assert_eq!(
        second.posts[0].deliveries[0].subagents.unwrap().completed,
        4
    );
    assert_eq!(
        fs::read_to_string(home.join("invocations"))
            .unwrap()
            .lines()
            .count(),
        7
    );
    // Returning to Worker decides cannot rewrite a prior turn's threshold.
    ui.desktop_action(plan(Some(lead)), None).await.unwrap();
    let latest = settled_at(&h, &ui, lead, 10).await;
    assert_eq!(
        reports(&latest, 7, 0)[0]["subagents"],
        json!({"started":0,"completed":0})
    );
    let prior = latest.posts.iter().find(|p| p.offset == 5).unwrap();
    assert_eq!(prior.deliveries[0].status, "subagents_incomplete");
    stop(&h, daemon);
    let daemon = owner(&h);
    let restored = page(&Dashboard::new(Some(h.dir.clone())), lead).await;
    assert_eq!(
        serde_json::to_value(restored).unwrap(),
        serde_json::to_value(latest).unwrap()
    );
    assert_eq!(
        fs::read_to_string(home.join("invocations"))
            .unwrap()
            .lines()
            .count(),
        10
    );
    stop(&h, daemon);
}

#[tokio::test]
async fn missing_worker_receipt_is_reported_without_inventing_output() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    write(&h._root.path().join("home/fail-pear"), "", 0o600);
    let (ui, lead) = launch(&h, scope).await;
    let first = settled_at(&h, &ui, lead, 4).await;
    check_response(&first, 1, first.members[1].session, "apple receipt");
    assert_ne!(first.posts[2].deliveries[0].status, "completed");
    assert_eq!(
        reports(&first, 0, 0),
        json!([
            {"worker":1,"status":"completed","body":"apple receipt","truncated":false,"subagents":{"started":0,"completed":0}},
            {"worker":2,"status":"no verified result","body":"","truncated":false}
        ])
    );
    check_response(&first, 3, lead, "Incomplete answer");
    stop(&h, daemon);
}

#[tokio::test]
async fn invalid_second_brief_prevents_the_entire_batch_from_dispatching() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let home = h._root.path().join("home");
    batch(
        &home,
        "both",
        json!([
            {"target":"new-1","task":"Read the apple notes."},
            {"target":"new-1","task":"Check \u{202e}pear costs."}
        ]),
    );
    let (ui, lead) = launch(&h, scope).await;
    let first = settled(&ui, lead).await;
    assert!(home.join("ack").exists());
    assert_eq!(first.total, 1);
    assert_eq!(first.members.len(), 1);
    let response = &first.posts[0].deliveries[0];
    assert_eq!(response.status, "failed");
    assert!(
        response.body.as_deref().unwrap().contains("(-32012)"),
        "{:?}",
        response.body
    );
    assert_eq!(
        fs::read_to_string(home.join("invocations")).unwrap(),
        "start captain\n"
    );
    stop(&h, daemon);
}

#[tokio::test]
async fn interrupted_lead_cannot_dispatch_staged_or_forged_jobs() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let home = h._root.path().join("home");
    write(&home.join("abort"), "", 0o600);
    let (ui, lead) = launch(&h, scope).await;
    let first = settled(&ui, lead).await;
    assert!(home.join("ack").exists());
    assert_eq!(first.total, 1);
    assert_eq!(first.members.len(), 1);
    assert_ne!(first.posts[0].deliveries[0].status, "completed");
    let data = DataDir::existing(&h.dir).unwrap();
    let forged = Call::ChatPost {
        key: RequestKey::generate(),
        lead: Some(lead),
        targets: vec![spawn("dev")],
        title: None,
        scope: None,
        text: Some(Text::new("Forged assignment").unwrap()),
        step: Some(TeamStep::Assignment { source: 0 }),
    };
    assert_eq!(request(&data, forged).await.unwrap_err().fault.code, -32012);
    assert_eq!(page(&ui, lead).await.total, 1);
    assert_eq!(
        fs::read_to_string(home.join("invocations")).unwrap(),
        "start captain\n"
    );
    stop(&h, daemon);
}

async fn connect_peer(
    h: &Harness,
    name: &str,
    provider: Provider,
    script: &str,
) -> std::path::PathBuf {
    let binary = h._root.path().join(format!("{}-peer", provider.name()));
    write(&binary, script, 0o700);
    let review = superquinch_daemon::setup::review_account(
        &h.dir,
        ProfileId::new(name).unwrap(),
        provider,
        binary,
    )
    .unwrap();
    review.connect().await.unwrap();
    review.home.clone()
}

#[tokio::test]
async fn scoped_codex_lead_delegates_to_the_second_approved_account_over_acp() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let root = h._root.path();
    let home = connect_peer(
        &h,
        "unit",
        Provider::Antigravity,
        include_str!("../../fixtures/agy.sh"),
    )
    .await;
    h.ok(&["profile", "register", "unit", "--provider", "antigravity"]);
    expected_cwd(&home, &root.join("selected project"));
    batch(
        &root.join("home"),
        "both",
        json!([{"target":"new-2","task":"fixturecwd"}]),
    );
    let ui = Dashboard::new(Some(h.dir.clone()));
    fs::write(home.join("choose-options"), "").unwrap();
    let plan = || {
        let mut google = recruit("unit", false);
        google.settings.model = Some("selected".into());
        google.settings.effort = Some("high".into());
        team_plan(None, vec![recruit("dev", false), google])
    };
    // A private unscoped conversation cannot grant another account access.
    assert!(ui.chat_action(plan()).await.is_err());
    assert!(!home.join("launched").exists());
    assert!(!root.join("home/invocations").exists());

    let lead = ui.desktop_action(plan(), Some(scope)).await.unwrap().lead;
    let first = settled_at(&h, &ui, lead, 3).await;
    assert_eq!(first.members.len(), 2);
    let worker = first.members[1].session;
    let assignment = &first.posts[1];
    assert_eq!(assignment.step, Some(TeamStep::Assignment { source: 0 }));
    assert_eq!(assignment.text.as_deref(), Some("fixturecwd"));
    assert!(assignment.deliveries[0].spawned);
    assert!(home.join("launched").exists());
    let observed = h.ok(&["session", "inspect", &worker.to_string()]);
    assert_eq!(observed["observed"]["native_id"], "ag-1");
    assert_eq!(observed["observed"]["settings"]["model"], "selected");
    assert_eq!(observed["observed"]["settings"]["reasoning_effort"], "High");
    check_response(&first, 1, worker, "created");
    assert_eq!(
        reports(&first, 0, 0),
        json!([
            {"worker":1,"status":"completed","body":"created","truncated":false}
        ])
    );
    check_response(&first, 2, lead, "Antigravity answered");
    assert_eq!(
        fs::read_to_string(root.join("home/invocations")).unwrap(),
        "start captain\nresume captain\n"
    );
    stop(&h, daemon);
}

const MANUAL_REPORT: &str = "Manual report. Pears cost four.";

/// Setup deliberately probes the disposable CLI once. Any later invocation,
/// even a version or account-status check, must be visible to the test.
async fn direct_profile(h: &Harness) -> std::path::PathBuf {
    connect_peer(
        h,
        "manual",
        Provider::Claude,
        r#"#!/bin/sh
set -eu
echo invoked >> "$0-calls"
[ "$*" = --version ]
echo '2.1.353 (Claude Code)'
"#,
    )
    .await;
    let log = h._root.path().join("claude-peer-calls");
    assert_eq!(fs::read_to_string(&log).unwrap(), "invoked\n");
    log
}

#[tokio::test]
async fn a_resumed_lead_assigns_a_worker_and_handoff_without_a_code_mode_host() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team_in(&h, None);
    let claude = direct_profile(&h).await;
    let home = h._root.path().join("home");
    batch(
        &home,
        "reuse",
        json!([
            {"target":"new-1","task":"Read the apple notes."},
            {"target":"handoff-2","task":"Check pear costs manually."}
        ]),
    );
    let ui = Dashboard::new(Some(h.dir.clone()));
    let message = |lead, body: &str| {
        team_message(
            lead,
            vec![recruit("dev", false), recruit("manual", true)],
            1,
            body,
        )
    };
    let lead = ui
        .desktop_action(message(None, "Can you create workers?"), Some(scope))
        .await
        .unwrap()
        .lead;
    let question = settled(&ui, lead).await;
    assert_eq!(question.members.len(), 1);
    assert_eq!(question.total, 1);
    check_response(
        &question,
        0,
        lead,
        "No Superquinch workers assigned this turn.\n\nWhich workers do you need?",
    );
    ui.desktop_action(
        message(Some(lead), "Create one Codex worker and one Claude worker."),
        None,
    )
    .await
    .unwrap();
    let chat = settled_at(&h, &ui, lead, 5).await;
    assert_eq!(chat.members.len(), 2);
    assert_eq!(chat.posts[2].step, Some(TeamStep::Assignment { source: 1 }));
    assert!(chat.posts[2].deliveries[0].spawned);
    check_response(&chat, 2, chat.members[1].session, "apple receipt");
    assert_eq!(chat.team.as_ref().unwrap().pending, [3]);
    assert_eq!(
        chat.posts[3].step,
        Some(TeamStep::Handoff {
            source: 1,
            profile: ProfileId::new("manual").unwrap(),
        })
    );
    assert!(chat.posts[3].deliveries.is_empty());
    check_response(&chat, 4, lead, "Manual report still pending");
    assert_eq!(fs::read_to_string(claude).unwrap(), "invoked\n");
    stop(&h, daemon);
}

fn report(lead: SessionRef, recipient: SessionRef, assignment: u16) -> ChatAction {
    ChatAction::Post {
        lead: Some(lead),
        targets: vec![ChatTarget::Member { session: recipient }],
        text: Some(Text::new(MANUAL_REPORT).unwrap()),
        step: Some(TeamStep::Report { assignment }),
        title: None,
    }
}

async fn manual_handoff(h: &Harness) -> (ChatScope, std::path::PathBuf) {
    let scope = configure_team(h);
    let claude = direct_profile(h).await;
    batch(
        &h._root.path().join("home"),
        "both",
        json!([{"target":"handoff-1","task":"Check pear costs manually."}]),
    );
    (scope, claude)
}

#[tokio::test]
async fn withdrawn_and_unsent_reports_leave_the_handoff_open_for_explicit_resubmission() {
    let h = Harness::new();
    let daemon = owner(&h);
    let (scope, claude) = manual_handoff(&h).await;
    let ui = Dashboard::new(Some(h.dir.clone()));
    let lead = ui
        .desktop_action(team_plan(None, vec![recruit("manual", true)]), Some(scope))
        .await
        .unwrap()
        .lead;
    let config = settled_at(&h, &ui, lead, 2).await.team.unwrap().config;
    let update = |step| ChatAction::Post {
        lead: Some(lead),
        title: None,
        targets: vec![ChatTarget::Member { session: lead }],
        text: Some(Text::new("Wait for my update.").unwrap()),
        step,
    };
    // Older clients must not turn a coordinator back into an unrestricted worker.
    assert!(ui.desktop_action(update(None), None).await.is_err());
    let guide = TeamStep::User {
        config: Some(config),
        summary_only: true,
    };
    ui.desktop_action(update(Some(guide)), None).await.unwrap();
    let busy = h._root.path().join("home/busy");
    providers::wait(&h, &lead.to_string(), |p| {
        p["running"] == true && busy.exists()
    });

    let submit = || report(lead, lead, 1);
    ui.desktop_action(submit(), None).await.unwrap();
    let queued = page(&ui, lead).await;
    assert_eq!(queued.posts[3].deliveries[0].status, "queued");
    assert_eq!(queued.team.unwrap().reported, [1]);
    assert!(ui.desktop_action(submit(), None).await.is_err());
    ui.desktop_action(
        ChatAction::Withdraw {
            lead,
            session: lead,
            offset: 3,
        },
        None,
    )
    .await
    .unwrap();
    let withdrawn = page(&ui, lead).await;
    assert_eq!(withdrawn.posts[3].deliveries[0].status, "withdrawn");
    assert!(withdrawn.team.unwrap().reported.is_empty());
    ui.desktop_action(submit(), None).await.unwrap();
    assert_eq!(
        page(&ui, lead).await.posts[4].deliveries[0].status,
        "queued"
    );
    stop(&h, daemon);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let recovered = page(&ui, lead).await;
    assert_eq!(recovered.posts[3].deliveries[0].status, "withdrawn");
    assert_eq!(recovered.posts[4].deliveries[0].status, "unsent");
    assert!(recovered.team.unwrap().reported.is_empty());
    ui.desktop_action(submit(), None).await.unwrap();
    let done = settled(&ui, lead).await;
    assert_eq!(done.total, 6);
    assert_eq!(done.team.as_ref().unwrap().reported, [1]);
    check_response(&done, 5, lead, "Manual finding incorporated");
    stop(&h, daemon);
    // Only planning, the interrupted turn and the fresh report reached Codex.
    assert_eq!(
        fs::read_to_string(h._root.path().join("home/invocations")).unwrap(),
        "start captain\nresume captain\nresume captain\n"
    );
    assert_eq!(fs::read_to_string(claude).unwrap(), "invoked\n");
}

#[tokio::test]
async fn replay_preserves_a_prior_handoff_grant_when_the_account_disappears() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let path = h.dir.join("providers.json");
    let codex_only = fs::read_to_string(&path).unwrap();
    let claude = direct_profile(&h).await;
    // Creating an empty team grants a manual account without starting a turn.
    let open = |scope| {
        let ChatAction::Post { step, targets, .. } = team_plan(None, vec![recruit("manual", true)])
        else {
            unreachable!()
        };
        Call::ChatPost {
            key: RequestKey::generate(),
            lead: None,
            scope: Some(scope),
            targets,
            title: None,
            text: None,
            step,
        }
    };
    let original = open(scope);
    let receipt = rpc(&DataDir::existing(&h.dir).unwrap(), original.clone()).await;
    stop(&h, daemon);
    write(&path, &codex_only, 0o600);

    let daemon = owner(&h);
    let data = DataDir::existing(&h.dir).unwrap();
    assert_eq!(rpc(&data, original.clone()).await, receipt);
    let mut altered = original;
    let Call::ChatPost { text, .. } = &mut altered else {
        unreachable!()
    };
    *text = Some(Text::new("Changed request").unwrap());
    assert_eq!(
        request(&data, altered).await.unwrap_err().fault.code,
        -32010
    );
    let fresh = project::grant(&h.dir, Some(&h._root.path().join("selected project"))).unwrap();
    assert_eq!(
        request(&data, open(fresh)).await.unwrap_err().fault.code,
        -32005
    );
    let Reply::Chats { chats } = rpc(&data, Call::Chats {}).await else {
        panic!()
    };
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].total, 1);
    stop(&h, daemon);
    assert!(!h._root.path().join("home/invocations").exists());
    assert_eq!(fs::read_to_string(claude).unwrap(), "invoked\n");
}

#[tokio::test]
async fn disabled_coordination_allows_direct_messages_after_a_manual_account_disappears() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let path = h.dir.join("providers.json");
    let codex_only = fs::read_to_string(&path).unwrap();
    let claude = direct_profile(&h).await;
    let ui = Dashboard::new(Some(h.dir.clone()));
    let action = team_plan(None, vec![recruit("dev", false), recruit("manual", true)]);
    let lead = ui.desktop_action(action, Some(scope)).await.unwrap().lead;
    let first = settled_at(&h, &ui, lead, 4).await;
    check_response(&first, 3, lead, "Combined answer");
    stop(&h, daemon);
    write(&path, &codex_only, 0o600);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let restored = page(&ui, lead).await;
    let worker = restored.members[1].session;
    let mut config = restored.team.unwrap().config;
    assert!(config.recruits.contains(&recruit("manual", true)));
    // Turning off delegation hides Worker access. The restored choices
    // still include the removed account, but cannot authorize a new job.
    config
        .members
        .resize(restored.members.len(), Default::default());
    let send = |session, text: &str, coordinate| {
        let mut choices = config.clone();
        choices.coordinate = coordinate;
        ChatAction::Post {
            lead: Some(lead),
            title: None,
            targets: vec![ChatTarget::Member { session }],
            text: Some(Text::new(text).unwrap()),
            step: Some(TeamStep::User {
                summary_only: false,
                config: Some(choices),
            }),
        }
    };
    assert!(
        ui.desktop_action(send(lead, "Revisit apple.", true), None)
            .await
            .is_err()
    );
    ui.desktop_action(send(worker, "Check the apple notes again.", false), None)
        .await
        .unwrap();
    let direct = settled(&ui, lead).await;
    check_response(&direct, 4, worker, "revised receipt");
    ui.desktop_action(send(lead, "Review quoted notes.", false), None)
        .await
        .unwrap();
    let done = settled(&ui, lead).await;
    assert_eq!(done.total, 6);
    assert!(!done.team.as_ref().unwrap().config.coordinate);
    check_response(&done, 5, lead, "Reviewed once");
    stop(&h, daemon);
    assert_eq!(fs::read_to_string(claude).unwrap(), "invoked\n");
}

#[tokio::test]
async fn manual_handoff_waits_for_one_explicit_report_and_survives_replay() {
    let h = Harness::new();
    let daemon = owner(&h);
    let (scope, claude) = manual_handoff(&h).await;
    let home = h._root.path().join("home");
    let ui = Dashboard::new(Some(h.dir.clone()));
    for invalid in [
        recruit("missing", true),
        recruit("dev", true),
        recruit("manual", false),
    ] {
        assert!(
            ui.desktop_action(team_plan(None, vec![invalid]), Some(scope))
                .await
                .is_err()
        );
    }
    assert!(
        ui.desktop_conversations(None, None)
            .await
            .unwrap()
            .chats
            .is_empty()
    );
    let action = team_plan(None, vec![recruit("manual", true)]);
    let lead = ui.desktop_action(action, Some(scope)).await.unwrap().lead;
    let pending = settled_at(&h, &ui, lead, 2).await;
    assert_eq!(pending.members.len(), 1);
    assert!(pending.team.as_ref().unwrap().reported.is_empty());
    assert_eq!(pending.team.as_ref().unwrap().pending, [1]);
    let brief = &pending.posts[1];
    assert_eq!(
        brief.step,
        Some(TeamStep::Handoff {
            source: 0,
            profile: ProfileId::new("manual").unwrap()
        })
    );
    assert_eq!(brief.text.as_deref(), Some("Check pear costs manually."));
    assert!(brief.deliveries.is_empty());
    assert_eq!(
        fs::read_to_string(home.join("invocations")).unwrap(),
        "start captain\n"
    );
    stop(&h, daemon);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    assert_eq!(
        serde_json::to_value(page(&ui, lead).await).unwrap(),
        serde_json::to_value(pending).unwrap()
    );
    assert!(
        ui.desktop_action(report(lead, lead, 0), None)
            .await
            .is_err()
    );
    let submit = Call::ChatPost {
        key: RequestKey::generate(),
        lead: Some(lead),
        targets: vec![ChatTarget::Member { session: lead }],
        title: None,
        scope: None,
        text: Some(Text::new(MANUAL_REPORT).unwrap()),
        step: Some(TeamStep::Report { assignment: 1 }),
    };
    let receipt = rpc(&DataDir::existing(&h.dir).unwrap(), submit.clone()).await;
    let done = settled(&ui, lead).await;
    assert_eq!(done.total, 3);
    assert_eq!(done.team.as_ref().unwrap().reported, [1]);
    assert_eq!(done.posts[2].step, Some(TeamStep::Report { assignment: 1 }));
    check_response(&done, 2, lead, "Manual finding incorporated");
    stop(&h, daemon);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    assert_eq!(
        rpc(&DataDir::existing(&h.dir).unwrap(), submit).await,
        receipt
    );
    assert!(
        ui.desktop_action(report(lead, lead, 1), None)
            .await
            .is_err()
    );
    assert_eq!(
        serde_json::to_value(page(&ui, lead).await).unwrap(),
        serde_json::to_value(done).unwrap()
    );
    stop(&h, daemon);
    assert_eq!(
        fs::read_to_string(home.join("invocations")).unwrap(),
        "start captain\nresume captain\n"
    );
    assert_eq!(fs::read_to_string(claude).unwrap(), "invoked\n");
}

#[tokio::test]
async fn automated_reviews_list_pending_handoffs_without_claiming_a_manual_result() {
    let h = Harness::new();
    let daemon = owner(&h);
    let scope = configure_team(&h);
    let claude = direct_profile(&h).await;
    batch(
        &h._root.path().join("home"),
        "both",
        json!([
            {"target":"new-1","task":"Read the apple notes."},
            {"target":"handoff-2","task":"Check pear costs manually."}
        ]),
    );
    let ui = Dashboard::new(Some(h.dir.clone()));
    let action = team_plan(None, vec![recruit("dev", false), recruit("manual", true)]);
    let lead = ui.desktop_action(action, Some(scope)).await.unwrap().lead;
    let first = settled_at(&h, &ui, lead, 4).await;
    assert_eq!(first.members.len(), 2);
    assert!(first.posts[2].deliveries.is_empty());
    assert!(first.team.as_ref().unwrap().reported.is_empty());
    assert_eq!(
        reports(&first, 0, 1),
        json!([
            {"worker":1,"status":"completed","body":"apple receipt","truncated":false,"subagents":{"started":0,"completed":0}}
        ])
    );
    check_response(&first, 3, lead, "Manual report still pending");
    let worker = first.members[1].session;
    for invalid in [
        report(lead, lead, 1),
        report(lead, worker, 2),
        report(lead, lead, 3),
    ] {
        assert!(ui.desktop_action(invalid, None).await.is_err());
    }
    let receipt = ui
        .desktop_action(report(lead, lead, 2), None)
        .await
        .unwrap();
    assert_eq!(receipt.sessions, [lead]);
    let done = settled(&ui, lead).await;
    assert_eq!(done.total, 5);
    assert_eq!(done.team.as_ref().unwrap().reported, [2]);
    check_response(&done, 4, lead, "Manual finding incorporated");
    assert!(
        !h.ok(&["session", "history"])
            .to_string()
            .contains(MANUAL_REPORT)
    );
    stop(&h, daemon);
    assert_eq!(fs::read_to_string(claude).unwrap(), "invoked\n");
}
