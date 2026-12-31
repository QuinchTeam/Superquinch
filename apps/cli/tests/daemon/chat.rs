//! Drive the desktop chat surface over real local IPC and three offline wire peers.
use super::{DataDir, Duration, Harness, RequestKey, Value, field, providers};
use serde_json::json;
use std::{
    fs::{self, DirBuilder, Permissions},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
    process::Child,
};
use superquinch_client::request;
use superquinch_core::{ProfileId, Text};
use superquinch_daemon::setup::project;
use superquinch_dashboard::{ChatAction, Conversation, Dashboard};
use superquinch_protocol::{Call, ChatState, ChatTarget, Reply, SessionRef, TaskRef};

#[path = "chat/team.rs"]
mod team;

fn owner(h: &Harness) -> Child {
    // Only the print-mode fixture accepts this literal marker. All probes and
    // the other peers reject it, and no real provider environment is inherited.
    h.start_foreground(
        h.command(&["daemon", "run"])
            .env_clear()
            .env("ANTHROPIC_API_KEY", "offline"),
    )
}

fn stop(h: &Harness, child: Child) {
    h.ok(&["daemon", "stop"]);
    assert!(child.wait_with_output().unwrap().status.success());
}

fn write(path: &Path, contents: &str, mode: u32) {
    fs::write(path, contents).unwrap();
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

fn updates() -> String {
    let frame = |session: &str, update: Value| {
        format!(
            "{}\n",
            json!({"jsonrpc":"2.0","method":"session/update",
            "params":{"sessionId":session,"update":update}})
        )
    };
    let child = |parent, id, state| {
        frame(
            parent,
            json!({"sessionUpdate":"subagent_update",
        "sessionId":id,"state":{"state":state},"title":"private agent title"}),
        )
    };
    [
        frame(
            "ag-1",
            json!({"sessionUpdate":"config_option_update","configOptions":[
                {"id":"model","type":"select","currentValue":"gemini-fixture"},
                {"id":"thought_level","type":"select","currentValue":"high"}
            ]}),
        ),
        child("ag-1", "native-child", "running"),
        frame(
            "native-child",
            json!({"sessionUpdate":"config_option_update","configOptions":[
                {"id":"model","type":"select","currentValue":"child-model"}
            ]}),
        ),
        child("native-child", "native-grandchild", "requires_action"),
        frame(
            "native-grandchild",
            json!({"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"private agent response"}}),
        ),
    ]
    .concat()
}

fn configure(h: &Harness) {
    let root = h._root.path();
    let workspace = root.join("work");
    DirBuilder::new().mode(0o700).create(&workspace).unwrap();
    // Use one common prompt in place of the editor-specific role briefs.
    // The ACP peer holds the first report until a live steer releases it.
    let acp = include_str!("../fixtures/agy.sh").replace(
        "  *hold*)",
        r#"  *'"text":"worker follow-up"'*)
    [ "$state" = resumed ] || exit 12
    state=followed ;;
  *'"text":"report"'*)
    cat "$HOME/updates""#,
    );
    let claude = include_str!("../fixtures/claude.sh")
        .replace("Read the guide.\n\nteamcheckpoint", "report");
    // A private barrier allows two read-only peers to prove overlap.
    let codex = include_str!("../fixtures/codex.sh").replace(
        "read_frame turn/start",
        r#"read_frame turn/start
if [ -p "$HOME/block" ]; then
    IFS= read -r signal < "$HOME/block"
    [ "$signal" = proceed ] || exit 17
fi"#,
    );
    let mut profiles = Vec::new();
    for (name, provider, dir, script) in [
        ("dev", "codex", "home", codex.as_str()),
        ("unit", "antigravity", "agy-home", acp.as_str()),
        ("writer", "claude", "claude-home", claude.as_str()),
    ] {
        let home = root.join(dir);
        DirBuilder::new().mode(0o700).create(&home).unwrap();
        let binary = root.join(format!("{provider}-peer"));
        write(&binary, script, 0o700);
        profiles.push(json!({"name":name,"provider":provider,"binary":binary,
            "workspace":workspace,"home":home,"trusted":true}));
    }
    providers::codex::replies(&root.join("home"), &workspace, "logic");
    write(&root.join("agy-home/updates"), &updates(), 0o600);
    write(
        &root.join("claude-home/init"),
        &json!({"type":"system","subtype":"init",
            "session_id":"aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb","cwd":workspace,
            "permissionMode":"manual","tools":[],"plugins":[],"mcp_servers":[],
            "apiKeySource":"ANTHROPIC_API_KEY","model":"claude-fixture","fast_mode_state":"cooldown"
        })
        .to_string(),
        0o600,
    );
    let policy = h.dir.join("providers.json");
    let save =
        |profiles: &[Value]| write(&policy, &json!({"profiles":profiles}).to_string(), 0o600);
    save(&profiles);
    for profile in &mut profiles {
        profile["sha256"] =
            h.ok(&["profile", "discover", &field(profile, "name")])["sha256"].clone();
    }
    save(&profiles);
    for profile in profiles {
        h.ok(&[
            "profile",
            "register",
            &field(&profile, "name"),
            "--provider",
            &field(&profile, "provider"),
        ]);
    }
}

async fn rpc(data: &DataDir, call: Call) -> Reply {
    request(data, call).await.map_err(|e| e.fault).unwrap()
}

async fn page(ui: &Dashboard, lead: SessionRef) -> Conversation {
    ui.conversations(Some(lead.to_string()), None)
        .await
        .unwrap()
        .selected
        .unwrap()
}

async fn settled(ui: &Dashboard, lead: SessionRef) -> Conversation {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let chat = page(ui, lead).await;
            if chat.members.iter().all(|m| !m.live)
                && chat
                    .posts
                    .iter()
                    .flat_map(|p| &p.deliveries)
                    .all(|d| !matches!(d.status, "queued" | "running" | "dispatched"))
            {
                return chat;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

async fn post(ui: &Dashboard, lead: SessionRef, sessions: &[SessionRef], text: &str) {
    let action = ChatAction::Post {
        step: None,
        title: None,
        lead: Some(lead),
        text: Some(Text::new(text).unwrap()),
        targets: sessions
            .iter()
            .map(|&session| ChatTarget::Member { session })
            .collect(),
    };
    let receipt = ui.chat_action(action).await.unwrap();
    assert_eq!(receipt.lead, lead);
    assert_eq!(receipt.sessions, sessions);
}

async fn active_task(ui: &Dashboard, lead: SessionRef, worker: SessionRef) -> TaskRef {
    let live = page(ui, lead).await;
    let active = live.members.iter().find(|m| m.session == worker).unwrap();
    assert!(active.live);
    assert_eq!(active.preview.as_deref(), Some("hold"));
    assert_eq!(active.settings.model.as_deref(), Some("gemini-fixture"));
    assert_eq!(active.settings.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(
        active
            .agents
            .iter()
            .map(|a| (a.index, a.parent, a.status.as_str()))
            .collect::<Vec<_>>(),
        [(1, Some(0), "running"), (2, Some(1), "requires_action")]
    );
    assert_eq!(
        active.agents[0].settings.model.as_deref(),
        Some("child-model")
    );
    let serialized = serde_json::to_string(&live).unwrap();
    for private in ["native-child", "native-grandchild", "private agent"] {
        assert!(!serialized.contains(private), "exposed {private}");
    }
    active.task.unwrap()
}

fn check_response(chat: &Conversation, post: usize, session: SessionRef, expected: &str) {
    let delivery = chat.posts[post]
        .deliveries
        .iter()
        .find(|d| d.session == session)
        .unwrap();
    assert_eq!(delivery.status, "completed", "{:?}", delivery.body);
    assert_eq!(delivery.body.as_deref(), Some(expected));
}

fn spawn(name: &str) -> ChatTarget {
    ChatTarget::Spawn {
        profile: ProfileId::new(name).unwrap(),
    }
}

fn message(lead: Option<SessionRef>, recipient: ChatTarget, text: &str) -> ChatAction {
    ChatAction::Post {
        step: None,
        title: None,
        lead,
        text: Some(Text::new(text).unwrap()),
        targets: vec![recipient],
    }
}

fn expected_cwd(home: &Path, cwd: &Path) {
    // The scripted peer checks both the actual process cwd and the ACP request.
    write(
        &home.join("expected-cwd"),
        &format!(
            "{}\n{}\n",
            cwd.display(),
            serde_json::to_string(cwd).unwrap()
        ),
        0o600,
    );
}

#[tokio::test]
async fn desktop_folder_follows_new_workers_and_resumed_sessions_across_restart() {
    let h = Harness::new();
    let daemon = owner(&h);
    configure(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let root = h._root.path();
    let project = root.join("selected project");
    fs::create_dir(&project).unwrap();
    let scope = project::grant(&h.dir, Some(&project)).unwrap();
    providers::codex::replies(&root.join("home"), &project, "selected");
    expected_cwd(&root.join("agy-home"), &project);
    let start = || message(None, spawn("dev"), "report");
    assert!(ui.desktop_action(start(), None).await.is_err());
    assert!(
        ui.desktop_action(message(None, spawn("writer"), "report"), Some(scope))
            .await
            .is_err()
    );
    let lead = ui.desktop_action(start(), Some(scope)).await.unwrap().lead;
    let first = settled(&ui, lead).await;
    check_response(&first, 0, lead, "selected-start");
    let list = ui.desktop_conversations(None, None).await.unwrap();
    assert_eq!(list.chats[0].scope, Some(scope));
    assert!(
        !serde_json::to_string(&list)
            .unwrap()
            .contains("selected project")
    );
    assert_eq!(
        ui.conversations(None, None).await.unwrap().chats[0].scope,
        None
    );
    assert!(ui.desktop_action(start(), Some(scope)).await.is_err());
    stop(&h, daemon);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let list = ui
        .desktop_conversations(Some(lead.to_string()), None)
        .await
        .unwrap();
    assert_eq!(list.chats[0].scope, Some(scope));
    let follow = || message(Some(lead), ChatTarget::Member { session: lead }, "report");
    assert!(ui.desktop_action(follow(), Some(scope)).await.is_err());
    ui.desktop_action(follow(), None).await.unwrap();
    check_response(&settled(&ui, lead).await, 1, lead, "selected-resume");
    let added = ui
        .desktop_action(message(Some(lead), spawn("unit"), "fixturecwd"), None)
        .await
        .unwrap();
    check_response(&settled(&ui, lead).await, 2, added.sessions[0], "created");

    // Even a non-desktop client cannot add an API-only member to this room.
    assert!(
        ui.chat_action(message(Some(lead), spawn("writer"), "report"))
            .await
            .is_err()
    );
    assert_eq!(page(&ui, lead).await.total, 3);
    fs::rename(&project, root.join("moved")).unwrap();
    fs::create_dir(&project).unwrap();
    assert!(ui.desktop_action(follow(), None).await.is_err());
    check_response(&page(&ui, lead).await, 1, lead, "selected-resume");
    stop(&h, daemon);
}

#[tokio::test]
async fn desktop_scratch_is_the_effective_cwd_and_replacement_revokes_steering() {
    let (h, _) = providers::ready();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let scope = project::grant(&h.dir, None).unwrap();
    let scratch = project::resolve(&h.dir, &scope).unwrap();
    expected_cwd(&h._root.path().join("home"), &scratch);
    let lead = ui
        .desktop_action(message(None, spawn("unit"), "fixturecwd"), Some(scope))
        .await
        .unwrap()
        .lead;
    check_response(&settled(&ui, lead).await, 0, lead, "created");
    ui.desktop_action(
        message(Some(lead), ChatTarget::Member { session: lead }, "hold"),
        None,
    )
    .await
    .unwrap();
    providers::wait(&h, &lead.to_string(), |status| status["preview"] == "hold");
    let task = page(&ui, lead).await.members[0].task.unwrap();
    ui.desktop_action(
        message(
            Some(lead),
            ChatTarget::Member { session: lead },
            "fixturecwd",
        ),
        None,
    )
    .await
    .unwrap();
    let launched = h._root.path().join("home/launched");
    fs::remove_file(&launched).unwrap();
    fs::rename(&scratch, h._root.path().join("old-scratch")).unwrap();
    DirBuilder::new().mode(0o700).create(&scratch).unwrap();
    h.rejected(
        &[
            "session",
            "steer",
            &lead.to_string(),
            &task.to_string(),
            "redirect",
        ],
        -32012,
    );
    h.ok(&["session", "interrupt", &lead.to_string(), &task.to_string()]);
    let done = settled(&ui, lead).await;
    assert_eq!(done.posts[2].deliveries[0].status, "failed");
    assert!(
        !launched.exists(),
        "queued turn ran after folder replacement"
    );
    h.ok(&["daemon", "stop"]);
}

#[tokio::test]
async fn desktop_permission_uses_the_chat_folder_and_expires_on_replacement() {
    let (h, _) = providers::ready();
    let data = DataDir::existing(&h.dir).unwrap();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let project = h._root.path().join("selected");
    fs::create_dir(&project).unwrap();
    let scope = project::grant(&h.dir, Some(&project)).unwrap();
    let session = ui
        .desktop_action(
            ChatAction::Post {
                step: None,
                lead: None,
                title: None,
                text: None,
                targets: vec![spawn("unit")],
            },
            Some(scope),
        )
        .await
        .unwrap()
        .lead;
    let listener = Some(RequestKey::generate());
    let watch = rpc(&data, Call::Watch { session, listener });
    let submit = async {
        loop {
            if matches!(rpc(&data, Call::Inspect { session }).await, Reply::Inspection { listener: id, .. } if id == listener)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        ui.desktop_action(
            message(Some(session), ChatTarget::Member { session }, "approval"),
            None,
        )
        .await
        .unwrap();
    };
    let (reply, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(watch, submit)
    })
    .await
    .unwrap();
    let Reply::Approval { challenge } = reply else {
        panic!()
    };
    assert_eq!(Path::new(&challenge.workspace), project);
    fs::rename(&project, h._root.path().join("replaced")).unwrap();
    fs::create_dir(&project).unwrap();
    let decision = |allow| Call::Decide {
        session,
        id: challenge.id,
        digest: challenge.digest.clone(),
        allow,
    };
    assert_eq!(
        request(&data, decision(true)).await.unwrap_err().fault.code,
        -32012
    );
    assert!(matches!(
        rpc(&data, decision(false)).await,
        Reply::Decided { allow: false, .. }
    ));
    check_response(&settled(&ui, session).await, 1, session, "denied");
    h.ok(&["daemon", "stop"]);
}

#[tokio::test]
async fn legacy_mixed_roster_accepts_default_slots_without_granting_unsupported_profiles() {
    use superquinch_protocol::{TeamConfig, TeamStep};

    let h = Harness::new();
    let daemon = owner(&h);
    configure(&h);
    h.ok(&["profile", "register", "offline"]);
    // An older unscoped chat can contain both API-only Claude and fake
    // members. Only the Codex lead has an active native conversation.
    let ui = Dashboard::new(Some(h.dir.clone()));
    let mut targets = vec![spawn("dev")];
    targets.extend(["unit", "writer", "offline"].map(|name| ChatTarget::Join {
        profile: ProfileId::new(name).unwrap(),
    }));
    let opened = ui
        .chat_action(ChatAction::Post {
            lead: None,
            title: None,
            targets,
            step: None,
            text: Some(Text::new("report").unwrap()),
        })
        .await
        .unwrap();
    let lead = opened.lead;
    let original = settled(&ui, lead).await;
    assert!(original.team.is_none());
    check_response(&original, 0, lead, "logic-start");
    stop(&h, daemon);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    let defaults = TeamConfig {
        coordinate: false,
        limit: 2,
        members: vec![Default::default(); opened.sessions.len()],
        recruits: vec![],
    };
    let send = |session, config| ChatAction::Post {
        lead: Some(lead),
        title: None,
        targets: vec![ChatTarget::Member { session }],
        text: Some(Text::new("report").unwrap()),
        step: Some(TeamStep::User {
            summary_only: false,
            config: Some(Box::new(config)),
        }),
    };
    for index in [2, 3] {
        assert!(
            ui.desktop_action(send(opened.sessions[index], defaults.clone()), None)
                .await
                .is_err()
        );
        let mut invalid = defaults.clone();
        invalid.members[index].model = Some("custom".into());
        assert!(ui.desktop_action(send(lead, invalid), None).await.is_err());
    }
    let receipt = ui
        .desktop_action(send(lead, defaults.clone()), None)
        .await
        .unwrap();
    assert_eq!(receipt.sessions, [lead]);
    let done = settled(&ui, lead).await;
    assert_eq!(done.total, 2);
    assert_eq!(done.posts[1].deliveries.len(), 1);
    check_response(&done, 1, lead, "logic-resume");
    assert_eq!(*done.team.unwrap().config, defaults);
    stop(&h, daemon);
    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    check_response(&page(&ui, lead).await, 1, lead, "logic-resume");
    stop(&h, daemon);
    assert!(!h._root.path().join("claude-home/invocations").exists());
}

#[tokio::test]
async fn shared_chat_queues_one_worker_update_and_reopens_each_native_session() {
    let h = Harness::new();
    let daemon = owner(&h);
    configure(&h);
    let data = DataDir::open(&h.dir).unwrap();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let open = Call::ChatPost {
        step: None,
        title: None,
        scope: None,
        key: RequestKey::generate(),
        lead: None,
        text: Some(Text::new("report").unwrap()),
        targets: ["dev", "unit", "writer"]
            .into_iter()
            .map(|name| ChatTarget::Spawn {
                profile: ProfileId::new(name).unwrap(),
            })
            .collect(),
    };
    let accepted = rpc(&data, open.clone()).await;
    let Reply::ChatAccepted {
        lead,
        ref sessions,
        offset: 0,
    } = accepted
    else {
        panic!("chat not created")
    };
    assert_eq!(lead, sessions[0]);
    let (worker, writer) = (sessions[1], sessions[2]);
    assert_eq!(rpc(&data, open.clone()).await, accepted);
    assert!(
        ui.desktop_action(
            message(Some(lead), ChatTarget::Member { session: writer }, "report"),
            None
        )
        .await
        .is_err()
    );
    // The workspace can serialize attempts. Wait only on the intended member.
    providers::wait(&h, &worker.to_string(), |p| {
        p["running"] == true && p["preview"] == "hold"
    });
    let task = active_task(&ui, lead, worker).await;
    let Reply::Status { pid, cursor, .. } = rpc(&data, Call::Status {}).await else {
        panic!()
    };
    assert_eq!(
        request(&data, Call::StopIdle { pid, cursor })
            .await
            .unwrap_err()
            .fault
            .code,
        -32009
    );
    assert_eq!(active_task(&ui, lead, worker).await, task);

    post(&ui, lead, &[worker], "worker follow-up").await;
    post(&ui, lead, &[worker], "withdraw this turn").await;
    ui.chat_action(ChatAction::Withdraw {
        lead,
        offset: 2,
        session: worker,
    })
    .await
    .unwrap();
    let list = ui.conversations(None, None).await.unwrap();
    assert!(list.selected.is_none());
    assert_eq!(list.chats.len(), 1);
    assert_eq!(&list.chats[0].members, sessions);
    assert_eq!(list.chats[0].queued.get(&worker), Some(&1));
    assert!(
        !serde_json::to_string(&list)
            .unwrap()
            .contains("worker follow-up")
    );
    let Reply::ChatPage { posts, .. } = rpc(&data, Call::ChatHistory { lead, before: None }).await
    else {
        panic!()
    };
    assert_eq!(posts[1].deliveries.len(), 1);
    assert_eq!(posts[1].deliveries[0].session, worker);
    assert_eq!(posts[1].deliveries[0].state, ChatState::Queued);
    assert_eq!(posts[2].deliveries[0].state, ChatState::Withdrawn);
    assert_eq!(
        rpc(
            &data,
            Call::Steer {
                session: worker,
                task,
                text: Text::new("redirect").unwrap()
            }
        )
        .await,
        Reply::Steered {
            session: worker,
            task
        }
    );
    let done = settled(&ui, lead).await;
    assert_eq!(done.total, 3);
    for (session, expected) in [
        (lead, "logic-start"),
        (worker, "holdsteered"),
        (writer, "guide-start"),
    ] {
        check_response(&done, 0, session, expected);
    }
    check_response(&done, 1, worker, "followed");
    assert_ne!(done.posts[1].deliveries[0].task, Some(task));
    assert_eq!(done.posts[2].deliveries[0].status, "withdrawn");
    assert!(
        done.members
            .iter()
            .find(|m| m.session == worker)
            .unwrap()
            .agents
            .is_empty()
    );
    let claude = done.members.iter().find(|m| m.session == writer).unwrap();
    assert_eq!(claude.settings.fast_mode.as_deref(), Some("cooldown"));
    assert_eq!(claude.output.as_deref(), Some("7"));
    stop(&h, daemon);

    let daemon = owner(&h);
    let ui = Dashboard::new(Some(h.dir.clone()));
    assert_eq!(rpc(&DataDir::open(&h.dir).unwrap(), open).await, accepted);
    assert_eq!(
        serde_json::to_value(page(&ui, lead).await).unwrap(),
        serde_json::to_value(done).unwrap()
    );
    post(&ui, lead, &[lead, writer], "report").await;
    let restored = settled(&ui, lead).await;
    assert_eq!(restored.total, 4);
    assert_eq!(restored.posts[3].deliveries.len(), 2);
    for (session, expected) in [(lead, "logic-resume"), (writer, "guide-resume")] {
        check_response(&restored, 3, session, expected);
    }
    let history = h.ok(&["session", "history"]).to_string();
    for secret in [
        "worker follow-up",
        "withdraw this turn",
        "guide-resume",
        "logic-start",
        "private agent",
    ] {
        assert!(!history.contains(secret));
    }
    stop(&h, daemon);
    assert_eq!(
        fs::read_to_string(h._root.path().join("claude-home/invocations")).unwrap(),
        "start\nresume\n"
    );
}

#[tokio::test]
async fn shutdown_preserves_queued_text_without_authorizing_another_native_turn() {
    let (h, _) = providers::ready();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let lead = ui
        .chat_action(ChatAction::Post {
            step: None,
            title: None,
            lead: None,
            targets: vec![ChatTarget::Spawn {
                profile: ProfileId::new("unit").unwrap(),
            }],
            text: Some(Text::new("hold").unwrap()),
        })
        .await
        .unwrap()
        .lead;
    providers::wait(&h, &lead.to_string(), |p| p["preview"] == "hold");
    let queued = Call::ChatPost {
        step: None,
        title: None,
        scope: None,
        key: RequestKey::generate(),
        lead: Some(lead),
        targets: vec![ChatTarget::Member { session: lead }],
        text: Some(Text::new("follow-up").unwrap()),
    };
    let accepted = rpc(&DataDir::open(&h.dir).unwrap(), queued.clone()).await;
    assert_eq!(
        page(&ui, lead).await.posts[1].deliveries[0].status,
        "queued"
    );
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let ui = Dashboard::new(Some(h.dir.clone()));
    assert_eq!(rpc(&DataDir::open(&h.dir).unwrap(), queued).await, accepted);
    let restored = page(&ui, lead).await;
    assert_eq!(restored.total, 2);
    assert_eq!(restored.posts[0].deliveries[0].status, "interrupted");
    assert_eq!(restored.posts[1].text.as_deref(), Some("follow-up"));
    assert_eq!(restored.posts[1].deliveries[0].status, "unsent");
    assert!(restored.posts[1].deliveries[0].task.is_none());
    assert!(!restored.members[0].live);

    post(&ui, lead, &[lead], "follow-up").await;
    let sent = settled(&ui, lead).await;
    assert_eq!(sent.posts[1].deliveries[0].status, "unsent");
    check_response(&sent, 2, lead, "resumed");
    h.ok(&["daemon", "stop"]);
}

#[tokio::test]
async fn text_only_worker_can_finish_while_read_only_lead_is_busy() {
    use rustix::fs::{Mode, mkfifoat};
    use std::io::Write;
    let h = Harness::new();
    let daemon = owner(&h);
    configure(&h);
    let dir = h._root.path().join("home");
    mkfifoat(
        fs::File::open(&dir).unwrap(),
        "block",
        Mode::RUSR | Mode::WUSR,
    )
    .unwrap();
    let mut release = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("block"))
        .unwrap();
    let data = DataDir::open(&h.dir).unwrap();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let Reply::ChatAccepted { lead, sessions, .. } = rpc(
        &data,
        Call::ChatPost {
            step: None,
            title: None,
            scope: None,
            key: RequestKey::generate(),
            lead: None,
            text: Some(Text::new("report").unwrap()),
            targets: ["dev", "writer"]
                .into_iter()
                .map(|p| ChatTarget::Spawn {
                    profile: ProfileId::new(p).unwrap(),
                })
                .collect(),
        },
    )
    .await
    else {
        panic!()
    };
    let worker = sessions[1];
    let outcome = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let live = page(&ui, lead).await;
            if live.members.iter().any(|m| m.session == lead && m.live)
                && live.posts[0]
                    .deliveries
                    .iter()
                    .any(|d| d.session == worker && d.status == "completed")
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    release.write_all(b"proceed\n").unwrap();
    let done = settled(&ui, lead).await;
    stop(&h, daemon);
    check_response(&done, 0, lead, "logic-start");
    check_response(&done, 0, worker, "guide-start");
    outcome.expect("read-only peer blocked a text-only worker");
}

#[tokio::test]
async fn reconnect_verifies_the_original_home_and_permission_policy_without_running_a_turn() {
    let (h, _) = providers::ready();
    let data = DataDir::open(&h.dir).unwrap();
    let profile = ProfileId::new("unit").unwrap();
    let call = Call::VerifyProfile {
        profile: profile.clone(),
    };
    let journal = h.ok(&["session", "history"]);
    let file = h.dir.join("providers.json");
    let policy: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        rpc(&data, call.clone()).await,
        Reply::Registered {
            profile,
            provider: "antigravity".into()
        }
    );
    let new_home = h._root.path().join("replacement");
    DirBuilder::new().mode(0o700).create(&new_home).unwrap();
    for (name, value) in [("approvals", json!(false)), ("home", json!(new_home))] {
        let mut altered = policy.clone();
        altered["profiles"][0][name] = value;
        write(&file, &altered.to_string(), 0o600);
        assert_eq!(
            request(&data, call.clone()).await.unwrap_err().fault.code,
            -32012
        );
    }
    assert_eq!(journal, h.ok(&["session", "history"]));
    h.ok(&["daemon", "stop"]);
}
