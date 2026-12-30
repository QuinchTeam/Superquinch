//! Generated references cannot be recovered from the client's request.
//! Bind each one to the event that issued it under that request key.
use super::*;
use superquinch_protocol::{FactRef, MemoryAction, WorktreeState};

pub(crate) enum Issued {
    Profile(ProfileId, String),
    Session(SessionRef, bool),
    Task(TaskRef),
    Messages(Vec<MessageRef>),
    Plan(PlanRef),
    Fact(FactRef, bool),
    Workspace(TaskRef, SessionRef, WorktreeState),
    Check(TaskRef, String, String, bool),
    Interrupted(i32),
}

impl Issued {
    pub(crate) fn matches(self, key: RequestKey, outcome: Outcome) -> bool {
        let reply = match outcome {
            Outcome::Result(reply) => reply,
            Outcome::Error(fault) => {
                return matches!(self, Self::Interrupted(code) if code == fault.code);
            }
        };
        match (self, reply) {
            (Self::Profile(id, name), Reply::Registered { profile, provider }) => {
                id == profile && name == provider
            }
            (Self::Session(id, false), Reply::Created { session })
            | (Self::Session(id, true), Reply::EditorReady { session, turns: 0 }) => id == session,
            (Self::Task(id), Reply::Assigned { task }) => id == task,
            (Self::Messages(ids), Reply::Sent { message }) => ids == [message],
            (
                Self::Messages(ids),
                Reply::Broadcast {
                    messages,
                    correlation,
                },
            ) => key == correlation && ids == messages,
            (Self::Plan(id), Reply::Submitted { plan }) => id == plan,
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
    pub(super) fn issue(&mut self, state: &Projection, id: &str, change: &Change) -> Result<()> {
        use Change::*;
        let key = id.parse::<RequestKey>().ok();
        let generated = match change {
            ProfileRegistered { profile } => Issued::Profile(
                profile.clone(),
                state
                    .adapters()
                    .remove(profile)
                    .context("unknown profile")?,
            ),
            SessionCreated { session, .. } => {
                Issued::Session(*session, state.require_regular(*session).is_err())
            }
            TaskAssigned { task, .. } => Issued::Task(*task),
            MessageQueued { message, .. } => {
                if let Some(Issued::Messages(ids)) = key.and_then(|k| self.issued.get_mut(&k)) {
                    ids.push(*message);
                    return Ok(());
                }
                Issued::Messages(vec![*message])
            }
            PlanSubmitted { plan, .. } => Issued::Plan(*plan),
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
