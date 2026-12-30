//! A private editor team owns independent session roots, one per role. The
//! only fan-in is presentation to the initiating client. No message, tool,
//! credential or provider output is automatically forwarded between roles.
mod policy;
use super::*;
use policy::Definition;
pub(super) use policy::Selection;
use superquinch_scheduler::{Limits, Spec, Task};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Team {
    pub(super) members: Vec<SessionRef>,
    objectives: Vec<Objective>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Objective {
    plan: PlanRef,
    text: Text,
}

/// Only this module can generate an editor proposal for protected owners.
pub(in crate::projection) struct TeamPlan(Spec);

impl TeamPlan {
    pub(in crate::projection) fn into_spec(self) -> Spec {
        self.0
    }
}

fn allowed(text: &Text) -> bool {
    !sensitive(text.as_str()) && text.as_str().split_whitespace().next() != Some("/mcp")
}

fn input(brief: &Text, objective: &Text) -> Result<Text, Fault> {
    let text = Text::new(format!("{}\n\n{}", brief.as_str(), objective.as_str()))
        .map_err(|_| Fault::invalid_params())?;
    if sensitive(text.as_str()) {
        return Err(denied());
    }
    Ok(text)
}

impl Team {
    pub(super) fn new(members: Vec<SessionRef>) -> Self {
        Self {
            members,
            objectives: Vec::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.objectives.len()
    }

    pub(super) fn contains(&self, plan: PlanRef) -> bool {
        self.objectives.iter().any(|o| o.plan == plan)
    }

    pub(super) fn history(&self, session: SessionRef, offset: u32) -> Result<Reply, Fault> {
        let item = self.objectives.get(offset as usize).ok_or_else(missing)?;
        Ok(Reply::EditorObjective {
            session,
            offset,
            plan: item.plan,
            text: item.text.clone(),
        })
    }

    fn proposal(
        &self,
        state: &Projection,
        definition: &Definition,
        objective: &Text,
    ) -> Result<TeamPlan, Fault> {
        if !allowed(objective) || self.members.len() != definition.roles.len() {
            return Err(denied());
        }
        let mut tasks = Vec::new();
        let mut metered = Some(0);
        for (role, member) in definition.roles.iter().zip(&self.members) {
            let prompt = input(&role.brief, objective)?;
            let instruction = if state.bindings.contains_key(&role.profile) {
                // Selection has already required explicit unmetered consent.
                metered = None;
                prompt
            } else {
                Text::new(superquinch_fake::COUNT).map_err(|_| Fault::internal())?
            };
            tasks.push(Task {
                label: role.label.to_string(),
                session: member.to_string(),
                instruction,
                depends_on: Vec::new(),
                include_results: false,
                priority: 0,
                max_attempts: 1,
                timeout_ms: definition.elapsed_ms,
                backoff_ms: 1000,
            });
        }
        Ok(TeamPlan(Spec {
            tasks,
            limits: Limits {
                parallel: definition.parallel,
                per_profile: definition.parallel.min(2),
                per_workspace: 1,
                elapsed_ms: definition.elapsed_ms,
                tokens: metered,
                cost_micros: metered,
            },
        }))
    }

    // Recovery runs without policy files. Check internal ownership here and
    // rederive the complete plan from current authority before every launch.
    pub(super) fn validate(
        &self,
        state: &Projection,
        lead: SessionRef,
        plans: &mut BTreeSet<PlanRef>,
        tasks: &mut BTreeSet<TaskRef>,
    ) -> Result<()> {
        ensure!(
            (2..=4).contains(&self.members.len()) && self.members[0] == lead,
            "invalid editor team"
        );
        for objective in &self.objectives {
            ensure!(
                allowed(&objective.text) && plans.insert(objective.plan),
                "invalid team objective"
            );
            let item = state.plans.get(&objective.plan).ok_or_else(missing)?;
            let spec = item.spec();
            ensure!(
                spec.tasks.len() == self.members.len()
                    && spec.tasks.iter().zip(&self.members).all(|(task, member)| {
                        task.session == member.to_string()
                            && task.max_attempts == 1
                            && task.depends_on.is_empty()
                            && !task.include_results
                    })
                    && item.attempts().iter().all(|a| tasks.insert(a.task)),
                "invalid team plan"
            );
        }
        Ok(())
    }
}

impl Projection {
    pub(crate) fn editor_submit(
        &mut self,
        data: &Path,
        scope: EditorScope,
        session: SessionRef,
        text: Text,
    ) -> Result<Action, Fault> {
        let selection = self.selection(data, &scope, None)?;
        let thread = self.selected_thread(&scope, session, &selection)?;
        let team = thread.team.as_ref().ok_or_else(denied)?;
        if team.len() >= TURN_LIMIT {
            return Err(limit());
        }
        let sessions = self.model.sessions();
        for &member in &team.members {
            let id = self.session(member)?;
            if sessions.iter().any(|s| s.id == id && s.state.is_terminal()) {
                return Err(Fault::new(
                    -32004,
                    "Team member closed. Review prior effects and start a new team thread",
                ));
            }
        }
        let definition = selection.team.as_ref().ok_or_else(denied)?;
        let proposal = team.proposal(self, definition, &text)?;
        let plan = self.submit_team(proposal, now_ms())?;
        self.editors
            .0
            .get_mut(&session)
            .and_then(|t| t.team.as_mut())
            .ok_or_else(denied)?
            .objectives
            .push(Objective { plan, text });
        Ok(Action::Complete(Reply::Submitted { plan }))
    }

    pub(crate) fn planned_editor_dispatch(
        &self,
        data: &Path,
        step: &plans::Dispatch,
    ) -> Result<Option<Dispatch>, Fault> {
        let Some((lead, thread)) = self.editors.owner(step.session) else {
            return Ok(None);
        };
        let selection = self.selection(data, &thread.scope, None)?;
        let thread = self.selected_thread(&thread.scope, lead, &selection)?;
        let team = thread.team.as_ref().ok_or_else(denied)?;
        let definition = selection.team.as_ref().ok_or_else(denied)?;
        let objective = team
            .objectives
            .last()
            .filter(|item| item.plan == step.plan)
            .ok_or_else(denied)?;
        let expected = team.proposal(self, definition, &objective.text)?;
        if self
            .plans
            .get(&step.plan)
            .is_none_or(|item| item.spec() != &expected.0)
        {
            return Err(denied());
        }
        let role = definition
            .roles
            .iter()
            .zip(&team.members)
            .find_map(|(role, member)| (*member == step.session).then_some(role))
            .ok_or_else(denied)?;
        if role.label.to_string() != step.claim.label || !step.inputs.is_empty() {
            return Err(denied());
        }
        let provider = self.binding(&role.profile);
        let context = provider
            .is_none()
            .then(|| input(&role.brief, &objective.text))
            .transpose()?;
        let permit = Permit {
            data: data.to_owned(),
            scope: thread.scope.clone(),
            policy: thread.policy,
            profile: role.profile.clone(),
            provider,
        };
        Ok(Some(Dispatch {
            permit,
            context,
            tool: None,
        }))
    }

    pub(in crate::projection) fn team_members(&self, session: SessionRef) -> Option<&[SessionRef]> {
        let (_, thread) = self.editors.owner(session)?;
        Some(&thread.team.as_ref()?.members)
    }

    /// Reconstruct the original typed command to authenticate the objective
    /// against its own receipt, independent of the scheduler's execution keys.
    pub(in crate::projection) fn team_request(
        &self,
        plan: PlanRef,
        key: RequestKey,
    ) -> Option<(SessionRef, usize, Call)> {
        self.editors.0.iter().find_map(|(&session, thread)| {
            let (offset, objective) = thread
                .team
                .as_ref()?
                .objectives
                .iter()
                .enumerate()
                .find(|(_, o)| o.plan == plan)?;
            Some((
                session,
                offset,
                Call::EditorSubmit {
                    key,
                    scope: thread.scope.clone(),
                    session,
                    text: objective.text.clone(),
                },
            ))
        })
    }
}
