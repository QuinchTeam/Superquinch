//! Each post reaches explicit recipients. A coordinated turn carries its own
//! finite account grant. The lead never gets access to another transcript.
mod team;
use super::*;
use std::collections::VecDeque;
use superquinch_core::{SessionState, Text};
use superquinch_protocol::chat_text_allowed as valid;
use superquinch_protocol::{
    ChatDelivery, ChatPost, ChatScope, ChatState, ChatSummary, ChatTarget, Harness,
};
use superquinch_protocol::{TeamConfig, TeamStep, TeamView};

use superquinch_protocol::{
    CHAT_MEMBERS as MEMBERS, CHAT_PAGE as PAGE, CHAT_POSTS as POSTS, CHAT_QUEUE as QUEUE,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) lead: SessionRef,
    pub(crate) offset: u16,
    pub(crate) session: SessionRef,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    rooms: BTreeMap<SessionRef, Vec<ChatPost>>,
    // Only the creating post grants a folder. Pre-folder rooms retain their
    // original profile bindings, including on continued native conversations.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scopes: BTreeMap<SessionRef, ChatScope>,
    // Pending user text survives, launch authority does not. Restart or an
    // archive restore must never initiate a paid turn from an old queue.
    #[serde(skip)]
    queue: VecDeque<Pending>,
    // Admission hint for this queue. Launch always revalidates the binding.
    #[serde(skip)]
    shareable: BTreeSet<ProfileId>,
    /// The right to collect worker reports expires on owner loss.
    #[serde(skip)]
    rounds: BTreeSet<(SessionRef, u16)>,
}

fn denied() -> Fault {
    Fault::new(
        -32005,
        "Choose an open member of this chat or a registered profile",
    )
}

fn full() -> Fault {
    Fault::new(
        -32006,
        "Chat limit reached. Use up to 8 members, 8 pending turns per member and 128 posts",
    )
}

fn members(posts: &[ChatPost]) -> impl Iterator<Item = SessionRef> + '_ {
    posts
        .iter()
        .flat_map(|p| &p.deliveries)
        .filter(|d| d.spawned)
        .map(|d| d.session)
}

impl Catalog {
    pub(super) fn has_pending(&self) -> bool {
        !self.queue.is_empty() || !self.rounds.is_empty()
    }

    pub(super) fn contains(&self, session: SessionRef) -> bool {
        self.rooms
            .values()
            .any(|room| members(room).any(|s| s == session))
    }

    fn post(&self, id: Pending) -> &ChatPost {
        &self.rooms[&id.lead][usize::from(id.offset)]
    }

    fn settle(&mut self, id: Pending, state: ChatState) -> Result<(), Fault> {
        let pos = self
            .queue
            .iter()
            .position(|&p| p == id)
            .ok_or_else(|| Fault::new(-32009, "Turn already started or no longer queued"))?;
        self.queue.remove(pos);
        let post = &mut self.rooms.get_mut(&id.lead).ok_or_else(missing)?[usize::from(id.offset)];
        post.deliveries
            .iter_mut()
            .find(|d| d.session == id.session)
            .ok_or_else(missing)?
            .state = state;
        Ok(())
    }

    pub(super) fn validate(&self, state: &Projection) -> Result<()> {
        let mut all = BTreeSet::new();
        let mut tasks = BTreeSet::new();
        let tree = state.model.sessions();
        ensure!(
            self.scopes.keys().all(|lead| self.rooms.contains_key(lead))
                && self.scopes.values().collect::<BTreeSet<_>>().len() == self.scopes.len(),
            "invalid chat folder mapping"
        );
        for (&lead, room) in &self.rooms {
            ensure!(
                members(room).next() == Some(lead) && room.len() <= POSTS,
                "invalid chat lead or length"
            );
            let mut joined = BTreeSet::new();
            for (i, post) in room.iter().enumerate() {
                ensure!(
                    usize::from(post.offset) == i
                        && (i == 0 || post.title.is_none())
                        && post.deliveries.is_empty()
                            == matches!(post.step, Some(TeamStep::Handoff { .. }))
                        && post.text.as_ref().is_none_or(valid),
                    "invalid chat post"
                );
                state.validate_step(lead, &room[..=i])?;
                if post.text.is_some()
                    && post.deliveries.iter().any(|d| d.state == ChatState::Added)
                {
                    ensure!(
                        i == 0
                            && post.deliveries[0].session == lead
                            && post.deliveries[0].state != ChatState::Added
                            && post.deliveries[1..]
                                .iter()
                                .all(|d| d.spawned && d.state == ChatState::Added),
                        "invalid chat planning recipients"
                    );
                }
                let mut targets = BTreeSet::new();
                for d in &post.deliveries {
                    let id = state.session(d.session)?;
                    if d.spawned && self.scopes.contains_key(&lead) {
                        ensure!(
                            state.desktop_profile(&state.profile(id)?),
                            "invalid scoped profile"
                        );
                    }
                    ensure!(
                        targets.insert(d.session)
                            && if d.spawned {
                                all.insert(id)
                                    && joined.insert(id)
                                    && joined.len() <= MEMBERS
                                    && !state.is_editor(d.session)
                                    && state.workspaces.key(d.session).is_none()
                                    && tree
                                        .iter()
                                        .any(|s| s.id == id && s.parent.is_none() && s.queued == 0)
                            } else {
                                joined.contains(&id)
                            },
                        "invalid chat membership"
                    );
                    match (post.text.is_some(), d.state) {
                        (false, ChatState::Added) if d.spawned => (),
                        (true, ChatState::Added) if d.spawned && i == 0 && d.session != lead => (),
                        (true, ChatState::Unsent | ChatState::Withdrawn) => (),
                        (true, ChatState::Dispatched { task }) => {
                            ensure!(
                                tasks.insert(task) && state.execution(task)?.1 == d.session,
                                "invalid chat task"
                            );
                        }
                        _ => anyhow::bail!("invalid chat delivery"),
                    }
                }
            }
        }
        ensure!(
            state
                .tasks
                .values()
                .all(|t| all.contains(&t.owner) == tasks.contains(&t.public))
                && !tree
                    .iter()
                    .any(|s| s.parent.is_some_and(|p| all.contains(&p)))
                && !state
                    .model
                    .grants()
                    .iter()
                    .any(|g| all.contains(&g.from) || all.contains(&g.to)),
            "invalid chat ownership"
        );
        Ok(())
    }
}

impl Projection {
    fn desktop_profile(&self, profile: &ProfileId) -> bool {
        self.bindings
            .get(profile)
            .is_some_and(|b| matches!(b.provider, Harness::Codex | Harness::Antigravity))
    }

    pub(crate) fn chat_scope(&self, session: SessionRef) -> Option<ChatScope> {
        self.chats.scopes.iter().find_map(|(lead, &scope)| {
            members(&self.chats.rooms[lead])
                .any(|id| id == session)
                .then_some(scope)
        })
    }

    /// Only fresh admissions need a live grant. Startup, stored receipts and
    /// history remain usable if a folder has since gone away.
    pub(crate) async fn check_chat_scope(
        &self,
        data: &std::path::Path,
        lead: SessionRef,
        sessions: &[SessionRef],
    ) -> Result<(), Fault> {
        let Some(&scope) = self.chats.scopes.get(&lead) else {
            return Ok(());
        };
        let mut selected = BTreeMap::new();
        for &session in sessions {
            let name = self.profile(self.session(session)?)?;
            selected.insert(name.clone(), self.binding(&name).ok_or_else(denied)?);
        }
        let data = data.to_owned();
        tokio::task::spawn_blocking(move || {
            let path = crate::setup::project::resolve(&data, &scope)?;
            for (name, binding) in selected {
                let profile = policy::Profile::load(&data, &name)?;
                if profile.binding()? != binding {
                    return Err(policy::denied());
                }
                profile.in_chat(&data, path.clone())?;
            }
            Ok(())
        })
        .await
        .map_err(|_| Fault::internal())?
    }

    pub(crate) fn chats(&self, desktop: bool) -> Reply {
        let mut chats = Vec::new();
        for (&lead, posts) in &self.chats.rooms {
            let mut queued = BTreeMap::new();
            for item in self.chats.queue.iter().filter(|q| q.lead == lead) {
                *queued.entry(item.session).or_insert(0) += 1;
            }
            chats.push(ChatSummary {
                lead,
                scope: self.chats.scopes.get(&lead).copied().filter(|_| desktop),
                title: posts.first().and_then(|p| p.title.clone()),
                members: members(posts).collect(),
                queued,
                total: posts.len() as u16,
                updated_ms: posts.last().map_or(0, |p| p.created_ms),
            });
        }
        chats.sort_by_key(|chat| std::cmp::Reverse((chat.updated_ms, chat.lead)));
        Reply::Chats { chats }
    }

    pub(crate) fn chat_history(
        &self,
        lead: SessionRef,
        before: Option<u16>,
    ) -> Result<Reply, Fault> {
        let room = self.chats.rooms.get(&lead).ok_or_else(missing)?;
        let total = room.len() as u16;
        let end = usize::from(before.unwrap_or(total));
        if end == 0 {
            return Err(Fault::invalid_params());
        }
        let mut posts = room
            .get(end.saturating_sub(PAGE)..end)
            .ok_or_else(Fault::invalid_params)?
            .to_vec();
        for post in &mut posts {
            if let Some(TeamStep::User { config, .. }) = &mut post.step {
                *config = None;
            }
            for delivery in &mut post.deliveries {
                if self.chats.queue.contains(&Pending {
                    lead,
                    offset: post.offset,
                    session: delivery.session,
                }) {
                    delivery.state = ChatState::Queued;
                }
            }
        }
        Ok(Reply::ChatPage {
            lead,
            total,
            posts,
            team: team::view(&self.chats, lead, room),
        })
    }

    pub(super) fn chat_post(&mut self, post: Call, now: u64) -> Result<Reply, Fault> {
        let Call::ChatPost {
            lead,
            targets,
            text,
            title,
            scope,
            step,
            ..
        } = post
        else {
            return Err(Fault::internal());
        };
        if lead.is_some() && (title.is_some() || scope.is_some()) {
            return Err(Fault::invalid_params());
        }
        if scope.is_some_and(|id| self.chats.scopes.values().any(|&s| id == s)) {
            return Err(denied());
        }
        let scoped = scope.is_some() || lead.is_some_and(|id| self.chats.scopes.contains_key(&id));
        if targets.is_empty() != matches!(step, Some(TeamStep::Handoff { .. }))
            || targets.len() > MEMBERS
        {
            return Err(full());
        }
        let planning = targets
            .iter()
            .any(|target| matches!(target, ChatTarget::Join { .. }));
        if planning
            && (lead.is_some()
                || text.is_none()
                || !matches!(targets[0], ChatTarget::Spawn { .. })
                || targets[1..]
                    .iter()
                    .any(|t| !matches!(t, ChatTarget::Join { .. })))
        {
            return Err(denied());
        }
        if text.as_ref().is_some_and(|text| !valid(text)) {
            return Err(Fault::new(
                -32005,
                "Remove possible credentials or control characters before sending",
            ));
        }
        let (known, offset) = match lead {
            Some(id) => {
                let posts = self.chats.rooms.get(&id).ok_or_else(denied)?;
                (members(posts).collect::<Vec<_>>(), posts.len())
            }
            None => (Vec::new(), 0),
        };
        if offset >= POSTS
            || known.len()
                + targets
                    .iter()
                    .filter(|t| !matches!(t, ChatTarget::Member { .. }))
                    .count()
                > MEMBERS
        {
            return Err(full());
        }
        let offset = offset as u16;
        let mut sessions = Vec::new();
        let mut deliveries = Vec::new();
        let rows = self.session_rows();
        for target in targets {
            let receives_text = text.is_some() && !matches!(target, ChatTarget::Join { .. });
            let (session, spawned) = match target {
                ChatTarget::Spawn { profile } | ChatTarget::Join { profile } => {
                    if scoped && !self.desktop_profile(&profile) {
                        return Err(denied());
                    }
                    let id = self.model.create(profile, None).map_err(domain)?;
                    let session = SessionRef::generate();
                    self.sessions.insert(id, session);
                    (session, true)
                }
                ChatTarget::Member { session } => {
                    if text.is_none()
                        || !known.contains(&session)
                        || sessions.contains(&session)
                        || !rows.iter().any(|s| {
                            s.id == session
                                && matches!(s.state, SessionState::Idle | SessionState::Running)
                        })
                    {
                        return Err(denied());
                    }
                    if self
                        .chats
                        .queue
                        .iter()
                        .filter(|q| q.session == session)
                        .count()
                        >= QUEUE
                    {
                        return Err(full());
                    }
                    (session, false)
                }
            };
            sessions.push(session);
            deliveries.push(ChatDelivery {
                session,
                spawned,
                state: if receives_text {
                    ChatState::Unsent
                } else {
                    ChatState::Added
                },
            });
        }
        let lead = lead
            .or_else(|| sessions.first().copied())
            .ok_or_else(denied)?;
        if let Some(scope) = scope {
            self.chats.scopes.insert(lead, scope);
        }
        if text.is_some() {
            self.chats.queue.extend(
                deliveries
                    .iter()
                    .filter(|d| d.state == ChatState::Unsent)
                    .map(|d| Pending {
                        lead,
                        offset,
                        session: d.session,
                    }),
            );
        }
        self.chats.rooms.entry(lead).or_default().push(ChatPost {
            step,
            offset,
            created_ms: now,
            title,
            text,
            deliveries,
        });
        let room = &self.chats.rooms[&lead];
        self.validate_step(lead, room)?;
        if !team::fits(&self.chats, lead, room) {
            return Err(full());
        }
        self.metadata.push(Change::ChatPosted { lead, offset });
        Ok(Reply::ChatAccepted {
            lead,
            offset,
            sessions,
        })
    }

    pub(super) fn chat_withdraw(
        &mut self,
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
    ) -> Result<Reply, Fault> {
        self.chats.settle(
            Pending {
                lead,
                offset,
                session,
            },
            ChatState::Withdrawn,
        )?;
        self.metadata.push(Change::ChatWithdrawn {
            lead,
            offset,
            session,
        });
        Ok(Reply::ChatWithdrawn {
            lead,
            offset,
            session,
        })
    }

    pub(super) fn prune_chat_queue(&mut self) {
        if self.chats.queue.is_empty() {
            return;
        }
        let rows = self.session_rows();
        self.chats.queue.retain(|q| {
            rows.iter()
                .any(|s| s.id == q.session && !s.state.is_terminal())
        });
    }

    pub(crate) async fn refresh_chat_access(&mut self, data: &std::path::Path) {
        if self.bindings.is_empty() || self.chats.queue.is_empty() {
            return;
        }
        let data = data.to_owned();
        let policies =
            tokio::task::spawn_blocking(move || policy::Profile::monitor_bindings(&data))
                .await
                .unwrap_or_default();
        self.chats.shareable = policies
            .into_iter()
            .filter_map(|(name, (binding, approvals))| {
                (binding.can_share_workspace(approvals)
                    && self.bindings.get(&name) == Some(&binding))
                .then_some(name)
            })
            .collect();
    }

    pub(crate) fn next_chat(&self) -> Option<Pending> {
        if self.chats.queue.is_empty() || self.pending().count() >= 8 {
            return None;
        }
        let rows = self.session_rows();
        let native: Vec<_> = rows
            .iter()
            .filter(|s| s.state == SessionState::Running && self.bindings.contains_key(&s.profile))
            .collect();
        let shared = native
            .iter()
            .all(|s| self.chats.contains(s.id) && self.chats.shareable.contains(&s.profile));
        // An ordinary plan or an approval-capable harness may assume sole
        // workspace access. Never extend parallelism into that turn.
        self.chats.queue.iter().copied().find(|q| {
            rows.iter().any(|s| {
                s.id == q.session
                    && s.state == SessionState::Idle
                    && (native.is_empty()
                        || !self.bindings.contains_key(&s.profile)
                        || (shared
                            && self.chats.shareable.contains(&s.profile)
                            && native.iter().filter(|a| a.profile == s.profile).count() < 2))
            })
        })
    }

    pub(crate) fn dispatch_chat(
        &mut self,
        id: Pending,
        key: RequestKey,
        now: u64,
    ) -> Result<Turn, Fault> {
        let text = self
            .chats
            .post(id)
            .text
            .clone()
            .ok_or_else(Fault::internal)?;
        let task = self.assign(id.session, text)?;
        let turn = self.begin(key, id.session, task, now / 1000)?;
        self.chats.settle(id, ChatState::Dispatched { task })?;
        self.metadata.push(Change::ChatDispatched {
            lead: id.lead,
            offset: id.offset,
            session: id.session,
            task,
        });
        Ok(turn)
    }

    pub(crate) fn reject_chat(&mut self, id: Pending) -> Result<(), Fault> {
        self.chats.settle(id, ChatState::Unsent)
    }
}

mod replay;
pub(super) use replay::Replay;
