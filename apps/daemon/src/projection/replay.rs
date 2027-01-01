//! Independent, body-free replay. Validate evidence before the first recovery
//! write. Never replay an RPC, start an adapter or recover a missing secret.
mod issued;
mod metadata;
pub(crate) use issued::Issued;

use super::*;
use anyhow::{Context, bail};
use superquinch_core::{SessionState, TaskOutcome};
use superquinch_harness::Subagents;
use superquinch_orchestrator::INBOX_LIMIT;
use superquinch_protocol::PAGE_LIMIT;
use superquinch_storage::Store;

pub(crate) struct Execution {
    pub(crate) session: SessionRef,
    pub(crate) task: TaskRef,
    pub(crate) outcome: Option<TaskOutcome>,
    pub(crate) acknowledged: Option<MessageRef>,
    pub(crate) worker_subagents: Option<Subagents>,
}

#[derive(Default)]
pub(crate) struct Records {
    pub(crate) executions: BTreeMap<RequestKey, Execution>,
    pub(crate) issued: BTreeMap<RequestKey, Issued>,
    editor_offsets: BTreeMap<SessionRef, usize>,
    chats: chat::Replay,
}

struct Delivery {
    state: DeliveryState,
    last_offer: Option<TaskRef>,
    attempts: u16,
}

impl Delivery {
    fn matches(&self, saved: &Envelope, recipient: &Session) -> bool {
        // V1 never recorded offers. A carried-over envelope can acquire a
        // status on upgrade, but its counter then omits earlier attempts.
        if saved.state == DeliveryState::Unknown {
            return true;
        }
        let status = if self.state == DeliveryState::Queued
            && recipient.state == SessionState::Running
            && self.last_offer == recipient.task
        {
            DeliveryState::Leased
        } else {
            self.state
        };
        saved.state == status
            && (saved.correlation.is_none()
                || (saved.task, saved.attempts) == (self.last_offer, self.attempts))
    }
}

#[derive(Default)]
struct History {
    profiles: BTreeSet<ProfileId>,
    sessions: BTreeMap<SessionRef, Session>,
    tasks: BTreeSet<TaskRef>,
    worker_subagents: BTreeMap<TaskRef, Subagents>,
    records: Records,
    envelopes: BTreeMap<MessageRef, Delivery>,
    queues: BTreeMap<SessionRef, Vec<MessageRef>>,
    metadata: metadata::Evidence,
}

impl Projection {
    pub(crate) async fn replay(&self, store: &Store, head: u64) -> Result<Records> {
        // Editor prompts and plan attempts can assign tasks or forward
        // messages under a single execution key. Their result is the turn.
        let attempts: BTreeSet<_> = self.tasks.values().filter_map(|t| t.execution).collect();
        let mut log = History::default();
        let mut cursor = 0;
        while cursor < head {
            let page = store.journal(cursor, PAGE_LIMIT).await?;
            ensure!(!page.is_empty(), "journal ended before checkpoint");
            for (sequence, key, body) in page {
                ensure!(
                    sequence == cursor + 1 && sequence <= head,
                    "inconsistent journal sequence"
                );
                let change = serde_json::from_slice(&body)
                    .map_err(|_| anyhow::anyhow!("invalid journal event"))?;
                if let Change::PlanControlled {
                    guard: Some(guard), ..
                } = &change
                {
                    ensure!(guard.cursor == cursor, "stale dashboard control");
                }
                if !key
                    .parse::<RequestKey>()
                    .is_ok_and(|k| attempts.contains(&k))
                {
                    log.records.issue(self, &key, &change)?;
                }
                if let Change::WorkspaceInterrupted {
                    session,
                    task,
                    code,
                } = change
                {
                    log.metadata
                        .interrupted(self, store, &key, session, task, code)
                        .await?;
                } else {
                    log.apply(self, &key, change)?;
                }
                cursor = sequence;
            }
        }
        log.check(self)?;
        Ok(log.records)
    }
}

impl History {
    fn row(&mut self, session: SessionRef) -> Result<&mut Session> {
        self.sessions
            .get_mut(&session)
            .context("unknown event session")
    }

    fn execution(
        &mut self,
        key: &str,
        session: SessionRef,
        task: TaskRef,
    ) -> Result<&mut Execution> {
        let key = key
            .parse::<RequestKey>()
            .ok()
            .context("invalid execution key")?;
        self.records
            .executions
            .get_mut(&key)
            .filter(|run| run.session == session && run.task == task && run.outcome.is_none())
            .context("event outside execution")
    }

    fn apply(&mut self, state: &Projection, key: &str, change: Change) -> Result<()> {
        use Change::*;
        use SessionState as S;
        match change {
            ProfileRegistered { profile } => {
                ensure!(
                    state.model.profiles().contains_key(&profile) && self.profiles.insert(profile),
                    "duplicate or missing profile"
                );
            }
            SessionCreated {
                session,
                profile,
                parent,
            } => {
                ensure!(
                    self.profiles.contains(&profile)
                        && parent.is_none_or(|p| self
                            .sessions
                            .get(&p)
                            .is_some_and(|s| s.profile == profile && !s.state.is_terminal())),
                    "invalid session origin"
                );
                let row = Session {
                    id: session,
                    profile,
                    parent,
                    state: S::Starting,
                    task: None,
                    queued: 0,
                };
                ensure!(
                    self.sessions.len() < state.sessions.len()
                        && self.sessions.insert(session, row).is_none(),
                    "duplicate session"
                );
            }
            Transition { session, from, to } => {
                let row = self.row(session)?;
                ensure!(row.state == from, "transition source mismatch");
                row.state.transition(to)?;
                if to == S::Running {
                    let task = row.task.context("unassigned execution")?;
                    let (request, owner) = state.execution(task)?;
                    ensure!(
                        owner == session && request.to_string() == key,
                        "wrong execution owner or key"
                    );
                    let run = Execution {
                        session,
                        task,
                        outcome: None,
                        acknowledged: None,
                        worker_subagents: self.worker_subagents.remove(&task),
                    };
                    ensure!(
                        self.records.executions.insert(request, run).is_none(),
                        "repeated execution"
                    );
                    // Dispatch freezes the offer. Later arrivals may be at
                    // the front by receipt time but were never in this turn.
                    for id in self.queues.get(&session).into_iter().flatten() {
                        let delivery = self.envelopes.get_mut(id).context("missing envelope")?;
                        delivery.last_offer = Some(task);
                        delivery.attempts = delivery
                            .attempts
                            .checked_add(1)
                            .context("too many offers")?;
                    }
                } else {
                    ensure!(row.task.is_none(), "unfinished task at transition");
                }
            }
            ChatPosted { .. } | ChatWithdrawn { .. } => {
                ensure!(
                    key.parse::<RequestKey>()
                        .is_ok_and(|key| self.records.issued.contains_key(&key)),
                    "missing chat request"
                );
            }
            ChatDispatched {
                lead,
                offset,
                session,
                task,
            } => {
                let (request, owner) = state.execution(task)?;
                ensure!(
                    owner == session && request.to_string() == key,
                    "wrong chat dispatch owner or key"
                );
                self.records.chats.dispatched(lead, offset, session, task)?;
                if session != lead
                    && let Some((superquinch_protocol::Harness::Codex, team)) = state
                        .team_turn_at(lead, offset, session)
                        .map_err(|_| anyhow::anyhow!("invalid worker preferences"))?
                {
                    self.worker_subagents
                        .insert(task, team.preferences.subagents);
                }
            }
            TaskAssigned { session, task } => {
                if state.chats.contains(session) {
                    self.records.chats.assigned(session, task)?;
                }
                if let Some(offset) = state.editors.turn_offset(session, task) {
                    self.records.turn(session, offset)?;
                }
                let saved = &state.tasks[&state.task(task)?];
                ensure!(
                    state.sessions[&saved.owner] == session && self.tasks.insert(task),
                    "duplicate or reassigned task"
                );
                let row = self.row(session)?;
                ensure!(
                    row.state == S::Assigned && row.task.replace(task).is_none(),
                    "unexpected assignment"
                );
            }
            TaskFinished {
                session,
                task,
                outcome,
            } => {
                let row = self.row(session)?;
                ensure!(row.task.take() == Some(task), "unexpected task completion");
                match row.state {
                    S::Running => self.execution(key, session, task)?.outcome = Some(outcome),
                    S::Assigned if outcome == TaskOutcome::Cancelled => (),
                    _ => bail!("completion outside assignment"),
                }
            }
            MessageQueued { message, from, to } => {
                let saved = state
                    .messages
                    .values()
                    .nth(self.envelopes.len())
                    .context("extra message")?;
                ensure!(
                    (saved.public, saved.from, saved.to) == (message, from, to)
                        && saved.correlation.is_none_or(|k| k.to_string() == key)
                        && !self.row(from)?.state.is_terminal(),
                    "incorrect message origin or order"
                );
                let row = self.row(to)?;
                ensure!(
                    !row.state.is_terminal() && row.queued < INBOX_LIMIT,
                    "invalid inbox"
                );
                row.queued += 1;
                self.queues.entry(to).or_default().push(message);
                self.envelopes.insert(
                    message,
                    Delivery {
                        state: DeliveryState::Queued,
                        last_offer: None,
                        attempts: 0,
                    },
                );
            }
            MessageAcknowledged {
                message,
                task,
                from,
                to,
            } => {
                ensure!(
                    self.envelopes
                        .get(&message)
                        .is_some_and(|d| d.last_offer == Some(task)),
                    "acknowledgement outside offer"
                );
                self.execution(key, to, task)?.acknowledged = Some(message);
                self.remove(state, message, from, to, DeliveryState::Acknowledged)?;
            }
            MessageUnconfirmed { message, from, to } => {
                self.remove(state, message, from, to, DeliveryState::Unconfirmed)?;
            }
            MessageEvicted {
                message,
                from,
                to,
                reason,
            } => {
                ensure!(
                    matches!(reason, DeliveryState::Expired | DeliveryState::Revoked),
                    "invalid eviction reason"
                );
                self.remove(state, message, from, to, reason)?;
            }
            ProviderFailed { session, .. } => {
                self.row(session)?;
            }
            other => self.metadata.observe(state, key, other)?,
        }
        Ok(())
    }

    fn remove(
        &mut self,
        state: &Projection,
        message: MessageRef,
        from: SessionRef,
        to: SessionRef,
        end: DeliveryState,
    ) -> Result<()> {
        let queue = self.queues.get_mut(&to).context("missing inbox")?;
        let pos = queue
            .iter()
            .position(|&m| m == message)
            .context("missing queued message")?;
        ensure!(
            state
                .messages
                .values()
                .any(|m| (m.public, m.from, m.to) == (message, from, to))
                && (end != DeliveryState::Acknowledged || pos == 0),
            "inconsistent delivery or non-prefix acknowledgement"
        );
        queue.remove(pos);
        self.row(to)?.queued -= 1;
        self.envelopes
            .get_mut(&message)
            .context("missing envelope")?
            .state = end;
        Ok(())
    }

    fn check(&self, state: &Projection) -> Result<()> {
        ensure!(
            self.profiles.len() == state.model.profiles().len()
                && self.sessions.len() == state.sessions.len()
                && state
                    .session_rows()
                    .iter()
                    .all(|s| self.sessions.get(&s.id) == Some(s)),
            "session history disagrees with checkpoint"
        );
        ensure!(
            self.tasks.len() == state.tasks.len()
                && state.tasks.values().filter_map(|t| t.execution).count()
                    == self.records.executions.len(),
            "assignment history disagrees with checkpoint"
        );
        for (&session, queue) in &self.queues {
            let pending = state
                .model
                .queued_routes()
                .filter(|(_, _, id)| state.sessions[id] == session)
                .map(|(id, _, _)| state.messages[&id].public);
            ensure!(
                pending.eq(queue.iter().copied()),
                "inbox order disagrees with history"
            );
        }
        ensure!(
            self.envelopes.len() == state.messages.len()
                && state.messages.values().all(|m| {
                    self.envelopes.get(&m.public).is_some_and(|delivery| {
                        self.sessions
                            .get(&m.to)
                            .is_some_and(|row| delivery.matches(m, row))
                    })
                }),
            "delivery history disagrees with checkpoint"
        );
        self.records.chats.check(state)?;
        self.metadata.check(state)
    }
}
