//! One scoped editor objective becomes one durable plan. Observation never
//! holds a provider slot or requires a second model call for aggregation.
use super::*;
use superquinch_protocol::{Attempt, PlanRef, PlanView, TaskState};

fn state_label(state: TaskState) -> &'static str {
    match state {
        TaskState::Waiting => "waiting",
        TaskState::Ready => "ready",
        TaskState::Running => "running",
        TaskState::Cancelling => "cancelling",
        TaskState::Retrying => "retrying",
        TaskState::Completed => "completed",
        TaskState::Blocked => "blocked",
        TaskState::Failed => "failed",
        TaskState::Cancelled => "cancelled",
        TaskState::Uncertain => "outcome unknown",
    }
}

struct Snapshot {
    view: Box<PlanView>,
    attempts: Vec<Attempt>,
}

impl Snapshot {
    fn status(&self) -> String {
        let roles = self
            .view
            .tasks
            .iter()
            .map(|node| format!("{} {}", node.label, state_label(node.state)))
            .collect::<Vec<_>>();
        let scheduling = if self.view.control.is_some_and(|c| c.paused) {
            "[Scheduling paused. Running turns and deadlines continue.]\n"
        } else {
            ""
        };
        format!("{scheduling}[{}]\n", roles.join(" · "))
    }
}

impl Bridge {
    async fn team_snapshot(&self, session: SessionRef, plan: PlanRef) -> Result<Snapshot, Error> {
        let Reply::Plan { view, attempts, .. } = self
            .call(Call::EditorPlan {
                session,
                scope: self.scope.clone(),
                plan,
            })
            .await
            .map_err(map)?
        else {
            return Err(Error::Internal);
        };
        if !(2..=4).contains(&view.tasks.len())
            || attempts.len() > view.tasks.len()
            || view
                .tasks
                .iter()
                .any(|t| ProfileId::new(t.label.clone()).is_err())
        {
            return Err(Error::Invalid);
        }
        Ok(Snapshot { view, attempts })
    }

    async fn report_team(&self, snapshot: &Snapshot, updates: &Updates) -> Result<(), Error> {
        for role in &snapshot.view.tasks {
            let answer = match role.state {
                TaskState::Completed => {
                    let attempt = snapshot
                        .attempts
                        .iter()
                        .find(|a| {
                            a.label == role.label
                                && a.session.to_string() == role.session
                                && a.attempt == 1
                        })
                        .ok_or(Error::Internal)?;
                    // Result checks the same editor authority again at read time.
                    match self
                        .call(Call::Result { task: attempt.task })
                        .await
                        .map_err(map)?
                    {
                        Reply::Completed { output, .. } => output.as_str().to_owned(),
                        Reply::ProviderCompleted { output, .. } => output,
                        _ => return Err(Error::Internal),
                    }
                }
                TaskState::Uncertain => {
                    "[Outcome unknown. Check external effects before retrying.]".into()
                }
                other => format!("[{}]", state_label(other)),
            };
            updates
                .agent(&format!("\n### {}\n\n{answer}\n", role.label))
                .await?;
        }
        Ok(())
    }

    pub(super) async fn replay_plan(
        &self,
        session: SessionRef,
        plan: PlanRef,
        updates: &Updates,
    ) -> Result<(), Error> {
        let snapshot = self.team_snapshot(session, plan).await?;
        updates
            .agent(&format!("[Plan {plan}]\n{}", snapshot.status()))
            .await?;
        self.report_team(&snapshot, updates).await?;
        if !snapshot.view.done {
            updates
                .agent("[Plan unfinished. Reload to check its outcome.]\n")
                .await?;
        }
        Ok(())
    }

    pub(super) async fn run_team(
        &self,
        session: SessionRef,
        text: Text,
        updates: &Updates,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Stop, Error> {
        if *cancel.borrow() {
            return Ok(Stop::Cancelled);
        }
        let plan = match self
            .call(Call::EditorSubmit {
                key: RequestKey::generate(),
                scope: self.scope.clone(),
                session,
                text,
            })
            .await
        {
            Ok(Reply::Submitted { plan }) => plan,
            Err(fault) if fault.code == -32004 => {
                updates
                    .agent("A role closed. Review prior effects and start a new team thread.")
                    .await?;
                return Ok(Stop::Refusal);
            }
            Err(fault) => return Err(map(fault)),
            _ => return Err(Error::Internal),
        };
        updates.agent(&format!("[Plan {plan}]\n")).await?;
        let mut prior = String::new();
        let mut interrupted = false;
        let mut tick = interval(Duration::from_millis(125));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            // A closed watch channel means the client left. Only an explicit
            // cancel affects the accepted plan, never a subsequent prompt.
            if !interrupted && *cancel.borrow() {
                self.call(Call::CancelPlan {
                    key: RequestKey::generate(),
                    plan,
                    label: None,
                })
                .await
                .map_err(map)?;
                interrupted = true;
            }
            tokio::select! {
                result=cancel.changed(), if !interrupted => {
                    result.map_err(|_|Error::Unavailable)?;
                    continue;
                },
                _=tick.tick()=>(),
            }
            let snapshot = self.team_snapshot(session, plan).await?;
            let status = snapshot.status();
            if status != prior {
                updates.agent(&status).await?;
                prior = status;
            }
            if snapshot.view.done {
                self.report_team(&snapshot, updates).await?;
                let cancelled = *cancel.borrow()
                    || snapshot
                        .view
                        .tasks
                        .iter()
                        .all(|node| node.state == TaskState::Cancelled);
                return Ok(if cancelled {
                    Stop::Cancelled
                } else {
                    Stop::EndTurn
                });
            }
        }
    }
}
