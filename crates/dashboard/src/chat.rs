//! Chat is a separate, explicit read surface. Transcript text and previews
//! never enter the monitor, the event list or a passive terminal snapshot.
use super::*;
use serde::{Deserialize, Serialize};
use superquinch_core::Text;
use superquinch_protocol::{
    CHAT_MEMBERS, CHAT_PAGE, ChatPost, ChatScope, ChatState, ChatSummary, ChatTarget, ChatTitle,
    Observation, RequestKey, RuntimeSettings, SubagentReport, TaskRef, TeamStep, TeamView,
};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChatAction {
    Post {
        step: Option<TeamStep>,
        lead: Option<SessionRef>,
        targets: Vec<ChatTarget>,
        title: Option<ChatTitle>,
        text: Option<Text>,
    },
    Withdraw {
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
    },
}

/// The caller must use this receipt to address newly created sessions.
/// A refreshed list may already contain unrelated concurrent additions.
#[derive(Serialize)]
pub struct ChatReceipt {
    pub lead: SessionRef,
    pub sessions: Vec<SessionRef>,
}

#[derive(Serialize)]
pub struct Conversations {
    pub chats: Vec<ChatSummary>,
    pub selected: Option<Conversation>,
}

#[derive(Serialize)]
pub struct Conversation {
    pub team: Option<TeamView>,
    pub lead: SessionRef,
    pub total: u16,
    pub members: Vec<Member>,
    pub posts: Vec<Post>,
}

#[derive(Serialize)]
pub struct Member {
    pub session: SessionRef,
    pub task: Option<TaskRef>,
    pub live: bool,
    pub approval: bool,
    pub preview: Option<String>,
    pub settings: RuntimeSettings,
    pub agents: Vec<Agent>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub omitted: u32,
    pub activity: Option<String>,
}

/// Indices belong to one member's observation. Zero denotes the root.
/// A missing parent is genuinely unknown, never an inferred ancestry.
#[derive(Serialize)]
pub struct Agent {
    pub index: usize,
    pub parent: Option<usize>,
    pub status: String,
    pub settings: RuntimeSettings,
}

#[derive(Serialize)]
pub struct Post {
    pub step: Option<TeamStep>,
    pub offset: u16,
    pub created_ms: u64,
    pub text: Option<String>,
    pub deliveries: Vec<Delivery>,
}

#[derive(Clone, Serialize)]
pub struct Delivery {
    pub session: SessionRef,
    pub spawned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagents: Option<SubagentReport>,
    pub status: &'static str,
    pub body: Option<String>,
    pub task: Option<TaskRef>,
}

fn settings(raw: RuntimeSettings) -> RuntimeSettings {
    let label = |s: String| project::safe(&s);
    RuntimeSettings {
        model: raw.model.map(label),
        reasoning_effort: raw.reasoning_effort.map(label),
        service_tier: raw.service_tier.map(label),
        fast_mode: raw.fast_mode.map(label),
    }
}

fn agents(observation: &Observation) -> Vec<Agent> {
    observation
        .native_agents
        .iter()
        .enumerate()
        .map(|(i, agent)| {
            let parent = agent.parent_id.as_ref().and_then(|id| {
                if Some(id) == observation.native_id.as_ref() {
                    Some(0)
                } else {
                    observation
                        .native_agents
                        .iter()
                        .position(|a| a.id == *id)
                        .map(|p| p + 1)
                }
            });
            Agent {
                index: i + 1,
                parent,
                status: project::safe(&agent.status),
                settings: settings(agent.settings.clone()),
            }
        })
        .collect()
}

async fn inspect(data: &DataDir, session: SessionRef) -> Result<Member, String> {
    let Reply::Inspection {
        observed,
        preview,
        running,
        task,
        pending_approval,
        ..
    } = call(data, Call::Inspect { session }).await?
    else {
        return Err(INVALID.into());
    };
    let activity = observed.activity.last().map(|event| match event {
        superquinch_protocol::Activity::Child { status, .. } => {
            format!("Subagent · {}", project::safe(status))
        }
        other => project::activity(other),
    });
    Ok(Member {
        session,
        task,
        live: running,
        approval: pending_approval,
        preview: preview
            .filter(|s| running && !s.is_empty())
            .map(|s| project::patch(&s)),
        agents: agents(&observed),
        settings: settings(observed.settings),
        input: observed.usage.and_then(|u| u.input).map(|n| n.to_string()),
        output: observed.usage.and_then(|u| u.output).map(|n| n.to_string()),
        omitted: observed.omitted,
        activity,
    })
}

#[derive(Default)]
pub(super) struct Window {
    selected: Option<SessionRef>,
    settled: BTreeMap<TaskRef, Delivery>,
}

fn assignment_source(post: &ChatPost) -> Option<u16> {
    match &post.step {
        Some(TeamStep::Assignment { source } | TeamStep::Handoff { source, .. }) => Some(*source),
        _ => None,
    }
}

fn split_batch(posts: &[ChatPost]) -> Option<(u16, u16)> {
    let first = posts.first()?;
    let source = assignment_source(first)?;
    (first.offset > source.saturating_add(1)).then_some((first.offset, source))
}

// The desktop map and transcript share one window of receipts. A delegation
// can occupy seven consecutive posts, so the six-post RPC page may cut the
// group. One adjacent page suffices when the first visible post is a job.
fn prepend_batch(posts: &mut Vec<ChatPost>, mut earlier: Vec<ChatPost>, source: u16) {
    while let Some(previous) = earlier.pop() {
        if assignment_source(&previous) != Some(source)
            || previous.offset <= source
            || previous.offset.checked_add(1) != posts.first().map(|p| p.offset)
        {
            break;
        }
        posts.insert(0, previous);
    }
}

impl Window {
    async fn page(
        &mut self,
        data: &DataDir,
        summary: &ChatSummary,
        before: Option<u16>,
        desktop: bool,
    ) -> Result<Conversation, String> {
        let lead = summary.lead;
        let Reply::ChatPage {
            total,
            posts: mut items,
            team,
            ..
        } = call(data, Call::ChatHistory { lead, before }).await?
        else {
            return Err(INVALID.into());
        };
        if total != summary.total || summary.members.len() > CHAT_MEMBERS || items.len() > CHAT_PAGE
        {
            return Err(STALE.into());
        }
        if desktop
            && before.is_none()
            && let Some((end, source)) = split_batch(&items)
        {
            let Reply::ChatPage {
                total: prior_total,
                posts: earlier,
                ..
            } = call(
                data,
                Call::ChatHistory {
                    lead,
                    before: Some(end),
                },
            )
            .await?
            else {
                return Err(INVALID.into());
            };
            if prior_total != total || earlier.len() > CHAT_PAGE {
                return Err(STALE.into());
            }
            prepend_batch(&mut items, earlier, source);
        }
        let mut members = Vec::new();
        for &session in &summary.members {
            members.push(inspect(data, session).await?);
        }
        let mut posts = Vec::new();
        let mut settled = BTreeMap::new();
        for item in items {
            let mut deliveries = Vec::new();
            for target in item.deliveries {
                let member = members
                    .iter()
                    .find(|m| m.session == target.session)
                    .ok_or(INVALID)?;
                let mut delivery = Delivery {
                    session: target.session,
                    spawned: target.spawned,
                    subagents: None,
                    status: "",
                    body: None,
                    task: None,
                };
                delivery.status = match target.state {
                    ChatState::Added => "added",
                    ChatState::Queued => "queued",
                    ChatState::Unsent => "unsent",
                    ChatState::Withdrawn => "withdrawn",
                    ChatState::Dispatched { task } => {
                        delivery.task = Some(task);
                        if let Some(saved) = self
                            .settled
                            .get(&task)
                            .filter(|d| d.session == member.session)
                        {
                            delivery = saved.clone();
                            delivery.status
                        } else if member.live && member.task == Some(task) {
                            delivery.body.clone_from(&member.preview);
                            "running"
                        } else {
                            receipt(data, task, &mut delivery).await?
                        }
                    }
                };
                if let Some(task) = delivery.task
                    && matches!(
                        delivery.status,
                        "completed"
                            | "subagents_incomplete"
                            | "failed"
                            | "interrupted"
                            | "disconnected"
                    )
                {
                    settled.insert(task, delivery.clone());
                }
                deliveries.push(delivery);
            }
            posts.push(Post {
                step: item.step,
                offset: item.offset,
                created_ms: item.created_ms,
                text: item.text.map(|t| project::patch(t.as_str())),
                deliveries,
            });
        }
        self.settled = settled;
        Ok(Conversation {
            team,
            lead,
            total,
            members,
            posts,
        })
    }
}

async fn receipt(
    data: &DataDir,
    task: TaskRef,
    delivery: &mut Delivery,
) -> Result<&'static str, String> {
    let (status, body) = match superquinch_client::request(data, Call::Result { task }).await {
        Ok(Reply::Completed { output, .. }) => ("completed", project::patch(output.as_str())),
        Ok(Reply::ProviderCompleted {
            output, subagents, ..
        }) => {
            delivery.subagents = subagents;
            let status = if subagents.is_some_and(SubagentReport::incomplete) {
                "subagents_incomplete"
            } else {
                "completed"
            };
            (status, project::patch(&output))
        }
        Err(e) if e.fault.code == -32009 => return Ok("dispatched"),
        Err(e) if matches!(e.fault.code, -32092..=-32090 | -32603) => {
            return Err("Could not verify the task result. Reconnecting…".into());
        }
        Err(e) => {
            let label = match e.fault.code {
                -32014 => "interrupted",
                -32011 => "disconnected",
                _ => "failed",
            };
            (
                label,
                format!("{} ({})", project::safe(&e.fault.message), e.fault.code),
            )
        }
        _ => return Err(INVALID.into()),
    };
    delivery.body = Some(body);
    Ok(status)
}

impl Dashboard {
    /// List metadata and read only the selected page and current members.
    pub async fn conversations(
        &self,
        lead: Option<String>,
        before: Option<u16>,
    ) -> Result<Conversations, String> {
        self.read_chats(lead, before, Call::Chats {}).await
    }

    /// Require support for folder-scoped team routing before offering desktop controls.
    pub async fn desktop_conversations(
        &self,
        lead: Option<String>,
        before: Option<u16>,
    ) -> Result<Conversations, String> {
        self.read_chats(lead, before, Call::DesktopTeams {}).await
    }

    async fn read_chats(
        &self,
        lead: Option<String>,
        before: Option<u16>,
        list: Call,
    ) -> Result<Conversations, String> {
        let mut cache = self
            .chat
            .try_lock()
            .map_err(|_| "Chat refresh in progress")?;
        let lead = lead.as_deref().map(control::session).transpose()?;
        if lead != cache.selected {
            cache.settled.clear();
            cache.selected = lead;
        }
        timeout(READ_LIMIT, async {
            let data = self.connect()?;
            let desktop = matches!(list, Call::DesktopTeams {});
            let Reply::Chats { chats } = call(&data, list).await? else {
                return Err(INVALID.into());
            };
            let selected = if let Some(lead) = lead {
                let summary = chats.iter().find(|c| c.lead == lead).ok_or(STALE)?;
                Some(cache.page(&data, summary, before, desktop).await?)
            } else {
                None
            };
            Ok(Conversations { chats, selected })
        })
        .await
        .map_err(|_| "Chat refresh timed out")?
    }

    /// One gesture produces one durable request. Do not repeat on transport loss.
    pub async fn chat_action(&self, action: ChatAction) -> Result<ChatReceipt, String> {
        self.submit_chat(action, None, false).await
    }

    /// The native host supplies a fresh grant for new chats only. Never accept
    /// a scope from the webview or use a legacy API-key profile as a recipient.
    pub async fn desktop_action(
        &self,
        action: ChatAction,
        scope: Option<ChatScope>,
    ) -> Result<ChatReceipt, String> {
        if matches!(action, ChatAction::Post { lead: None, .. }) != scope.is_some() {
            return Err("Choose a folder or private scratch space when starting a chat".into());
        }
        self.submit_chat(action, scope, true).await
    }

    async fn submit_chat(
        &self,
        action: ChatAction,
        scope: Option<ChatScope>,
        desktop: bool,
    ) -> Result<ChatReceipt, String> {
        let _guard = self
            .controls
            .try_acquire()
            .map_err(|_| "Wait for the current action")?;
        let data = self.connect()?;
        if desktop && let ChatAction::Post { targets, .. } = &action {
            let snapshot = frame(&data).await?;
            for target in targets {
                let profile = match target {
                    ChatTarget::Spawn { profile } | ChatTarget::Join { profile } => profile,
                    ChatTarget::Member { session } => {
                        &snapshot
                            .sessions
                            .iter()
                            .find(|row| row.session.id == *session)
                            .ok_or(STALE)?
                            .session
                            .profile
                    }
                };
                if !matches!(
                    snapshot.profiles.get(profile).map(String::as_str),
                    Some("codex" | "antigravity")
                ) {
                    return Err("Choose a supported desktop account for each recipient".into());
                }
            }
        }
        let key = RequestKey::generate();
        let command = match action {
            ChatAction::Post {
                lead,
                targets,
                text,
                title,
                step,
            } => Call::ChatPost {
                step,
                key,
                lead,
                targets,
                text,
                title,
                scope,
            },
            ChatAction::Withdraw {
                lead,
                offset,
                session,
            } => Call::ChatWithdraw {
                key,
                lead,
                offset,
                session,
            },
        };
        match call(&data, command).await? {
            Reply::ChatAccepted { lead, sessions, .. } => Ok(ChatReceipt { lead, sessions }),
            Reply::ChatWithdrawn { lead, session, .. } => Ok(ChatReceipt {
                lead,
                sessions: vec![session],
            }),
            _ => Err(INVALID.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_keeps_seven_assignments_together_when_the_review_arrives() {
        let job = |offset| ChatPost {
            offset,
            step: Some(TeamStep::Assignment { source: 0 }),
            title: None,
            created_ms: 0,
            text: None,
            deliveries: vec![],
        };
        let mut earlier = (0..3).map(job).collect::<Vec<_>>();
        earlier[0].step = None;
        let mut recent = (3..9).map(job).collect::<Vec<_>>();
        recent[5].step = Some(TeamStep::Review { source: 0 });
        assert_eq!(split_batch(&recent), Some((3, 0)));
        prepend_batch(&mut recent, earlier, 0);
        assert_eq!(
            recent.iter().map(|p| p.offset).collect::<Vec<_>>(),
            (1..9).collect::<Vec<_>>()
        );
        assert_eq!(split_batch(&recent), None);
        let mut gap = job(2);
        gap.step = Some(TeamStep::Assignment { source: 1 });
        let mut next = vec![job(3)];
        prepend_batch(&mut next, vec![job(1), gap], 0);
        assert_eq!(next, vec![job(3)]);
        assert_eq!(split_batch(&recent[7..]), None);
    }

    #[test]
    fn renderer_cannot_supply_launch_authority() {
        use serde_json::json;
        let post = json!({
            "kind":"post", "lead":null, "title":null, "text":"read",
            "targets":[{"kind":"spawn","profile":"dev"}]
        });
        assert!(serde_json::from_value::<ChatAction>(post.clone()).is_ok());
        for key in ["workspace", "project", "scope", "path", "home", "binary"] {
            let mut proposed = post.clone();
            proposed[key] = json!("a".repeat(64));
            assert!(serde_json::from_value::<ChatAction>(proposed).is_err());
        }
    }

    #[test]
    fn native_ids_never_become_controls_or_cross_member_links() {
        let obs: Observation = serde_json::from_value(serde_json::json!({
            "native_id":"top-secret-parent","activity":[],"omitted":0,
            "native_agents":[
              {"id":"child-a","status":"running","parent_id":"top-secret-parent"},
              {"id":"child-b","status":"idle","parent_id":"child-a"},
              {"id":"child-c","status":"idle","parent_id":"another-member"}
            ]
        }))
        .unwrap();
        let tree = agents(&obs);
        assert_eq!(
            tree.iter().map(|a| a.parent).collect::<Vec<_>>(),
            [Some(0), Some(1), None]
        );
        let data = serde_json::to_string(&tree).unwrap();
        assert!(!data.contains("child-") && !data.contains("top-secret"));
    }
}
