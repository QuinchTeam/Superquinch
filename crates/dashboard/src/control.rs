//! One action per operator gesture. Never retry after a lost reply.
use super::*;
use superquinch_core::{Text, sensitive};
use superquinch_protocol::{Challenge, PlanGuard, PlanRef, RequestKey, TaskRef};
use tokio::task::JoinSet;

pub(super) fn session(s: &str) -> Result<SessionRef, String> {
    s.parse::<SessionRef>()
        .ok()
        .filter(|id| id.to_string() == s)
        .ok_or_else(|| "Invalid session reference".into())
}

pub(super) fn task(s: &str) -> Result<TaskRef, String> {
    s.parse::<TaskRef>()
        .ok()
        .filter(|id| id.to_string() == s)
        .ok_or_else(|| "Invalid task reference".into())
}

// A JoinSet aborts the one outstanding long poll on drop. Dropping the
// receiver is never a grant. The server also checks its own expiry and proof.
pub(super) enum Listener {
    Waiting(JoinSet<Result<Reply, String>>),
    Review(Box<Challenge>),
}

impl Listener {
    async fn arm(data: &DataDir, session: SessionRef) -> Result<Self, String> {
        let held = data.clone();
        let mut jobs = JoinSet::new();
        let registration = RequestKey::generate();
        jobs.spawn(async move {
            call(
                &held,
                Call::Watch {
                    session,
                    listener: Some(registration),
                },
            )
            .await
        });
        // Close the race between starting a listener and submitting work
        // from another client. Do not report readiness simply after spawning.
        let mut checks = tokio::time::interval(Duration::from_millis(25));
        loop {
            tokio::select! {
                biased;
                r=jobs.join_next()=>return match r {
                    Some(Ok(Ok(Reply::Approval{challenge}))) if challenge.session==session=>Ok(Self::Review(challenge)),
                    Some(Ok(Err(e)))=>Err(e),
                    _=>Err("Approval listener stopped".into()),
                },
                _=checks.tick()=>{
                    if let Reply::Inspection{listener:Some(id),..}=call(data,Call::Inspect{session}).await? && id == registration {
                        return Ok(Self::Waiting(jobs));
                    }
                }
            }
        }
    }
}

// Harvest before reading the daemon. A decision arriving while gathering
// a snapshot must wait for the next live view, never a pre-request snapshot.
pub(super) fn harvest(state: &mut State) -> Result<(), String> {
    if let Some(Listener::Waiting(jobs)) = state.listener.as_mut()
        && let Some(reply) = jobs.try_join_next()
    {
        state.listener = match reply {
            Ok(Ok(Reply::Approval { challenge })) => Some(Listener::Review(challenge)),
            Ok(Err(error)) => return Err(error),
            _ => {
                return Err(
                    "Approval listener disconnected. Refresh and inspect the session".into(),
                );
            }
        };
    }
    Ok(())
}

pub(super) fn review(
    state: &mut State,
    row: &SessionStatus,
    detail: &mut Detail,
) -> Result<(), String> {
    if let Some(Listener::Review(challenge)) = state.listener.as_ref() {
        if let Some(ms) = row.remaining_ms
            && challenge.session == row.session.id
            && challenge.profile == row.session.profile
            && Some(challenge.task) == row.session.task
            && row.running
        {
            let arguments =
                serde_json::to_string_pretty(&challenge.arguments).map_err(|_| INVALID)?;
            // An approval view must never elide or silently change the operation.
            if !reviewable(&challenge.tool, &challenge.workspace, &arguments) {
                return Err("Approval contains unsafe display text. No decision sent".into());
            }
            detail.approval = Some(Approval {
                id: challenge.id.to_string(),
                task: challenge.task.to_string(),
                tool: challenge.tool.clone(),
                workspace: challenge.workspace.clone(),
                arguments,
                remaining_ms: ms,
            });
        } else {
            state.listener = None;
        }
    }
    detail.armed = matches!(state.listener, Some(Listener::Waiting(_)));
    detail.can_arm = row.can_arm && state.listener.is_none();
    Ok(())
}

fn reviewable(tool: &str, workspace: &str, arguments: &str) -> bool {
    arguments.len() <= 16384
        && !sensitive(arguments)
        && !sensitive(workspace)
        && !sensitive(tool)
        && project::patch(arguments) == arguments
        && project::safe(workspace) == workspace
        && project::safe(tool) == tool
}

impl Action {
    fn owner(&self) -> Result<SessionRef, String> {
        let id = match self {
            Self::Arm { session }
            | Self::ControlPlan { session, .. }
            | Self::Cancel { session, .. }
            | Self::Interrupt { session, .. }
            | Self::Steer { session, .. }
            | Self::Decide { session, .. } => session,
        };
        session(id)
    }
}

impl Dashboard {
    pub async fn act(&self, action: Action) -> Result<String, String> {
        // Do not queue a second gesture behind a slow operation. Serialize
        // selection changes and control admission until the proof is checked.
        let _permit = self
            .controls
            .try_acquire()
            .map_err(|_| "Another action is in progress")?;
        let mut state = timeout(Duration::from_secs(2), self.state.lock())
            .await
            .map_err(|_| STALE)?;
        let data = self.connect()?;
        let target = action.owner()?;
        let current = timeout(READ_LIMIT, frame(&data))
            .await
            .map_err(|_| STALE)??;
        if state.selection != Some((current.pid, target)) {
            return Err(STALE.into());
        }
        let row = current
            .sessions
            .iter()
            .find(|row| row.session.id == target)
            .ok_or(STALE)?;
        let active = |id: &str| {
            let id = task(id)?;
            (row.running && row.session.task == Some(id))
                .then_some(id)
                .ok_or_else(|| STALE.to_owned())
        };
        let (command, success) = match action {
            Action::ControlPlan {
                plan,
                cursor,
                revision,
                paused,
                ..
            } if current.cursor == cursor && state.history.cursor() == cursor => {
                let shown = state
                    .facts
                    .as_ref()
                    .filter(|facts| facts.revision == current.revision)
                    .and_then(|facts| facts.plan.as_ref())
                    .filter(|p| {
                        p.id == plan && p.revision == revision && p.can_change && p.paused != paused
                    })
                    .ok_or(STALE)?;
                let plan = plan.parse::<PlanRef>().map_err(|_| STALE)?;
                let Reply::Plan { view, .. } =
                    timeout(READ_LIMIT, call(&data, Call::Plan { plan }))
                        .await
                        .map_err(|_| STALE)??
                else {
                    return Err(INVALID.into());
                };
                // A pause affects every owner in this plan. Recheck the exact
                // display and leave any pending approval on this session intact.
                if !shown.affected.contains(&target.to_string())
                    || project::plan_control(plan, &view)?.as_ref() != Some(shown)
                {
                    return Err(STALE.into());
                }
                (
                    Call::ControlPlan {
                        key: RequestKey::generate(),
                        plan,
                        revision,
                        paused,
                        guard: Some(PlanGuard {
                            session: target,
                            cursor,
                        }),
                    },
                    if paused {
                        "Plan scheduling paused. Running tasks and deadlines continue"
                    } else {
                        "Plan scheduling resumed"
                    },
                )
            }
            Action::Cancel { cursor, .. }
                if row.can_cancel
                    && current.cursor == cursor
                    && state.history.cursor() == cursor =>
            {
                state.listener = None;
                (
                    Call::CancelAt {
                        key: RequestKey::generate(),
                        session: target,
                        cursor,
                    },
                    "Session subtree cancelled",
                )
            }
            Action::Arm { .. } if row.can_arm && state.listener.is_none() => {
                state.listener = Some(
                    timeout(READ_LIMIT, Listener::arm(&data, target))
                        .await
                        .map_err(|_| "Could not confirm approval listener")??,
                );
                return Ok("Listening for one approval".into());
            }
            Action::Interrupt { task, .. } if row.can_interrupt => {
                let task = active(&task)?;
                state.listener = None;
                (
                    Call::Interrupt {
                        session: target,
                        task,
                    },
                    "Interruption requested. Inspect the outcome",
                )
            }
            Action::Steer { task, text, .. } if row.can_steer => {
                let task = active(&task)?;
                let text = Text::new(text).map_err(|_| "Enter 1 to 4096 bytes of nonblank text")?;
                if project::safe(text.as_str()) != text.as_str() {
                    return Err(
                        "Remove control characters and possible secrets before sending".into(),
                    );
                }
                (
                    Call::Steer {
                        session: target,
                        task,
                        text,
                    },
                    "Steering accepted",
                )
            }
            Action::Decide {
                task, id, allow, ..
            } if row.remaining_ms.is_some() => {
                let task = active(&task)?;
                let Some(Listener::Review(c)) = state.listener.as_ref() else {
                    return Err(STALE.into());
                };
                if c.session != target
                    || c.task != task
                    || c.id.to_string() != id
                    || c.profile != row.session.profile
                {
                    return Err(STALE.into());
                }
                let command = Call::Decide {
                    session: target,
                    id: c.id,
                    digest: c.digest.clone(),
                    allow,
                };
                state.listener = None;
                (command, if allow { "Allowed once" } else { "Denied once" })
            }
            _ => return Err(STALE.into()),
        };
        timeout(Duration::from_secs(8), call(&data, command))
            .await
            .map_err(
                |_| "Action timed out. Outcome unknown. Check the timeline before retrying",
            )??;
        Ok(success.into())
    }
}
