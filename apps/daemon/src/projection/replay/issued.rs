//! Generated references cannot be recovered from the client's request.
//! Bind each one to the event that issued it under that request key.
use super::*;
use superquinch_protocol::{FactRef, MemoryAction, WorktreeState};

pub(crate) enum Issued {
    Chat {
        reply: Box<Reply>,
        digest: [u8; 32],
        created: std::collections::VecDeque<SessionRef>,
    },
    Profile(ProfileId, String),
    Session(SessionRef, bool),
    Team {
        members: Vec<SessionRef>,
        issued: usize,
    },
    Plan(PlanRef, [u8; 32]),
    Control(PlanRef, u16, bool, [u8; 32]),
    Task(TaskRef),
    Messages(Vec<MessageRef>),
    Fact(FactRef, bool),
    Workspace(TaskRef, SessionRef, WorktreeState),
    Check(TaskRef, String, String, bool),
    Interrupted(i32),
}

impl Issued {
    pub(crate) fn matches(self, key: RequestKey, outcome: Outcome, digest: &[u8]) -> bool {
        let reply = match outcome {
            Outcome::Result(reply) => reply,
            Outcome::Error(fault) => {
                return matches!(self, Self::Interrupted(code) if code == fault.code);
            }
        };
        match (self, reply) {
            (
                Self::Chat {
                    reply: expected,
                    digest: hash,
                    created,
                },
                actual,
            ) => *expected == actual && digest == hash && created.is_empty(),
            (Self::Profile(id, name), Reply::Registered { profile, provider }) => {
                id == profile && name == provider
            }
            (Self::Session(id, false), Reply::Created { session })
            | (Self::Session(id, true), Reply::EditorReady { session, turns: 0 }) => id == session,
            (Self::Team { members, issued }, Reply::EditorReady { session, turns: 0 }) => {
                members.len() == issued && members.first() == Some(&session)
            }
            (Self::Plan(id, expected), Reply::Submitted { plan }) => {
                id == plan && digest == expected
            }
            (
                Self::Control(id, next, state, expected),
                Reply::PlanControlled {
                    plan,
                    revision,
                    paused,
                },
            ) => (plan, revision, paused) == (id, next, state) && digest == expected,
            (Self::Task(id), Reply::Assigned { task }) => id == task,
            (Self::Messages(ids), Reply::Sent { message }) => ids == [message],
            (
                Self::Messages(ids),
                Reply::Broadcast {
                    messages,
                    correlation,
                },
            ) => key == correlation && ids == messages,
            (Self::Fact(id, false), Reply::Remembered { fact, .. })
            | (Self::Fact(id, true), Reply::Compacted { fact, .. }) => id == fact,
            (Self::Workspace(id, owner, status), Reply::Workspace { workspace }) => {
                (id, owner, status) == (workspace.task, workspace.session, workspace.state)
            }
            (Self::Check(id, name, revision, passed), Reply::Checked { task, evidence }) => {
                id == task
                    && name == evidence.check
                    && revision == evidence.revision
                    && passed == evidence.passed
            }
            _ => false,
        }
    }
}

impl Records {
    // The checkpoint must reproduce the journal's per-thread chronology.
    // Comparing membership and fingerprints alone misses reordered entries.
    pub(super) fn turn(&mut self, lead: SessionRef, offset: usize) -> Result<()> {
        let next = self.editor_offsets.entry(lead).or_default();
        ensure!(offset == *next, "editor transcript out of order");
        *next += 1;
        Ok(())
    }

    pub(super) fn issue(&mut self, state: &Projection, id: &str, change: &Change) -> Result<()> {
        use Change::*;
        let key = id.parse::<RequestKey>().ok();
        let generated = match change {
            ChatPosted { lead, offset } => {
                let post = state.chat_entry(*lead, *offset)?;
                self.chats.posted(*lead, post)?;
                let call = state.chat_request(key.context("invalid chat key")?, *lead, post)?;
                let sessions = post.deliveries.iter().map(|d| d.session).collect();
                let created = post
                    .deliveries
                    .iter()
                    .filter(|d| d.spawned)
                    .map(|d| d.session)
                    .collect();
                Issued::Chat {
                    reply: Box::new(Reply::ChatAccepted {
                        lead: *lead,
                        offset: *offset,
                        sessions,
                    }),
                    digest: fingerprint(&call)?,
                    created,
                }
            }
            ChatWithdrawn {
                lead,
                offset,
                session,
            } => {
                self.chats.withdraw(*lead, *offset, *session)?;
                let call = Call::ChatWithdraw {
                    key: key.context("invalid withdrawal key")?,
                    lead: *lead,
                    offset: *offset,
                    session: *session,
                };
                Issued::Chat {
                    reply: Box::new(Reply::ChatWithdrawn {
                        lead: *lead,
                        offset: *offset,
                        session: *session,
                    }),
                    digest: fingerprint(&call)?,
                    created: Default::default(),
                }
            }
            ProfileRegistered { profile } => Issued::Profile(
                profile.clone(),
                state
                    .adapters()
                    .remove(profile)
                    .context("unknown profile")?,
            ),
            SessionCreated { session, .. } => {
                if state.chats.contains(*session) {
                    let Some(Issued::Chat { created, .. }) =
                        key.and_then(|k| self.issued.get_mut(&k))
                    else {
                        bail!("missing chat origin")
                    };
                    ensure!(
                        created.pop_front() == Some(*session),
                        "unexpected chat member"
                    );
                    return Ok(());
                }
                if let Some(group) = state.team_members(*session) {
                    if let Some(Issued::Team { members, issued }) =
                        key.and_then(|k| self.issued.get_mut(&k))
                    {
                        ensure!(
                            members == group && members.get(*issued) == Some(session),
                            "unexpected team member"
                        );
                        *issued += 1;
                        return Ok(());
                    }
                    ensure!(group.first() == Some(session), "missing editor team lead");
                    Issued::Team {
                        members: group.to_vec(),
                        issued: 1,
                    }
                } else {
                    Issued::Session(*session, state.require_regular(*session).is_err())
                }
            }
            TaskAssigned { task, .. } => Issued::Task(*task),
            MessageQueued { message, .. } => {
                if let Some(Issued::Messages(ids)) = key.and_then(|k| self.issued.get_mut(&k)) {
                    ids.push(*message);
                    return Ok(());
                }
                Issued::Messages(vec![*message])
            }
            PlanSubmitted { plan, .. } | PlanPrepared { plan, .. } => {
                let key = key.context("invalid plan key")?;
                let prepared = matches!(change, PlanPrepared { .. });
                let call = match state.team_request(*plan, key) {
                    Some((lead, offset, call)) => {
                        ensure!(!prepared, "editor plan cannot be prepared");
                        self.turn(lead, offset)?;
                        call
                    }
                    None => {
                        let spec = Box::new(
                            state
                                .plans
                                .get(plan)
                                .context("unknown plan")?
                                .spec()
                                .clone(),
                        );
                        if prepared {
                            Call::PreparePlan { key, spec }
                        } else {
                            Call::Submit { key, spec }
                        }
                    }
                };
                Issued::Plan(*plan, fingerprint(&call)?)
            }
            PlanControlled {
                plan,
                revision,
                paused,
                guard,
            } => {
                let call = Call::ControlPlan {
                    key: key.context("invalid control key")?,
                    plan: *plan,
                    revision: revision
                        .checked_sub(1)
                        .context("invalid control revision")?,
                    paused: *paused,
                    guard: *guard,
                };
                Issued::Control(*plan, *revision, *paused, fingerprint(&call)?)
            }
            Memory {
                fact: Some(fact),
                action: MemoryAction::Added,
                ..
            } => Issued::Fact(*fact, false),
            Memory {
                fact: Some(fact),
                action: MemoryAction::Compacted,
                ..
            } => Issued::Fact(*fact, true),
            WorkspaceChanged {
                session,
                task,
                state,
            } => Issued::Workspace(*task, *session, *state),
            WorkspaceInterrupted { code, .. } => {
                ensure!(matches!(code, -32036..=-32030), "non-workspace failure");
                Issued::Interrupted(*code)
            }
            CheckFinished {
                task,
                check,
                passed,
                revision,
                ..
            } => Issued::Check(*task, check.clone(), revision.clone(), *passed),
            _ => return Ok(()),
        };
        let key = key.context("invalid issuance key")?;
        ensure!(
            self.issued.insert(key, generated).is_none(),
            "multiple results for a single request"
        );
        Ok(())
    }
}
