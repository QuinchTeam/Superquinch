use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::cmp::Reverse;

use crate::graph::{Graph, MAX_ATTEMPTS, MAX_TASKS};
use crate::{Claim, Control, Error, Meter, Outcome, Owner, Reason, Spec, State, TaskView, View};

// Controls alternate from an unpaused start. An even limit leaves room for
// the matching resume. Claims, finishes, ticks and cancellations keep their
// original allowance regardless of how many times the owner pauses.
const MAX_CONTROLS: u8 = 64;
const MAX_STEPS: usize = MAX_TASKS * (3 * MAX_ATTEMPTS as usize + 1) + 1 + MAX_CONTROLS as usize;
const _: () = assert!(MAX_STEPS <= u16::MAX as usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Waiting,
    Ready { since: u64 },
    Running { deadline: u64, stop: Option<Reason> },
    Retrying { at: u64 },
    Completed,
    Blocked,
    Failed(Reason),
    Cancelled,
    Uncertain,
}

impl Phase {
    fn running(self) -> bool {
        matches!(self, Self::Running { .. })
    }

    fn status(self) -> (State, Option<Reason>) {
        match self {
            Self::Waiting => (State::Waiting, None),
            Self::Ready { .. } => (State::Ready, None),
            Self::Running { stop: None, .. } => (State::Running, None),
            Self::Running {
                stop: Some(why), ..
            } => (State::Cancelling, Some(why)),
            Self::Retrying { .. } => (State::Retrying, None),
            Self::Completed => (State::Completed, None),
            Self::Blocked => (State::Blocked, Some(Reason::Dependency)),
            Self::Failed(why) => (State::Failed, Some(why)),
            Self::Cancelled => (State::Cancelled, Some(Reason::Requested)),
            Self::Uncertain => (State::Uncertain, Some(Reason::UnknownOutcome)),
        }
    }

    fn stop(self, reason: Reason) -> Self {
        match self {
            Self::Running {
                deadline,
                stop: None,
            } => Self::Running {
                deadline,
                stop: Some(reason),
            },
            Self::Waiting | Self::Ready { .. } | Self::Retrying { .. } => match reason {
                Reason::Requested => Self::Cancelled,
                other => Self::Failed(other),
            },
            other => other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Job {
    attempts: u8,
    phase: Phase,
}

/// Only inputs and decisions are durable. The permit set, phase, balance and
/// task identity of each live claim must be reconstructible from these facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    spec: Spec,
    owners: Vec<Owner>,
    started_ms: u64,
    steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Tick {
        at: u64,
    },
    // One bit per candidate denied by external contention at this instant.
    Claim {
        index: usize,
        at: u64,
        excluded: u32,
    },
    Finish {
        index: usize,
        attempt: u8,
        at: u64,
        outcome: Outcome,
        usage: Meter,
    },
    Cancel {
        index: Option<usize>,
    },
    Control {
        paused: bool,
        revision: u16,
        at: u64,
    },
}

/// A plan is changed only through checked transitions. Clone before staging an
/// atomic database mutation. Restoring a checkpoint never submits any work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    journal: Journal,
    graph: Graph,
    jobs: Vec<Job>,
    now: u64,
    deadline: u64,
    controls: u8,
    spent: Meter,
    charged: Meter,
}

impl Plan {
    /// Require one authoritative owner per distinct session in the proposal.
    pub fn admit(spec: Spec, owners: Vec<Owner>, now_ms: u64) -> Result<Self, Error> {
        let graph = Graph::admit(&spec, &owners)?;
        let deadline = now_ms
            .checked_add(spec.limits.elapsed_ms)
            .ok_or(Error::Limits)?;
        let jobs = vec![
            Job {
                phase: Phase::Waiting,
                attempts: 0
            };
            spec.tasks.len()
        ];
        let mut plan = Self {
            journal: Journal {
                spec,
                owners,
                started_ms: now_ms,
                steps: Vec::new(),
            },
            graph,
            jobs,
            now: now_ms,
            deadline,
            controls: 0,
            spent: Meter::ZERO,
            charged: Meter::ZERO,
        };
        plan.propagate();
        Ok(plan)
    }

    /// For trusted journal binding checks only. Contains the original instructions.
    pub fn spec(&self) -> &Spec {
        &self.journal.spec
    }

    pub fn owners(&self) -> &[Owner] {
        &self.journal.owners
    }

    fn owner(&self, i: usize) -> &Owner {
        &self.journal.owners[self.graph.owners[i]]
    }

    fn index(&self, label: &str) -> Result<usize, Error> {
        self.spec()
            .tasks
            .iter()
            .position(|t| t.label == label)
            .ok_or(Error::Stale)
    }

    fn running(&self) -> impl Iterator<Item = &Owner> {
        self.jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| j.phase.running())
            .map(|(i, _)| self.owner(i))
    }

    fn reserved(&self) -> Meter {
        self.running().fold(Meter::ZERO, |reserved, owner| {
            reserved.plus(owner.ceiling())
        })
    }

    pub fn done(&self) -> bool {
        self.jobs.iter().all(|j| j.phase.status().0.terminal())
    }

    fn held(&self) -> bool {
        self.controls % 2 == 1
    }

    fn can_change(&self, at: u64) -> bool {
        at >= self.now
            && at < self.deadline
            && self.next_wake().is_none_or(|wake| wake > at)
            && self.controls < MAX_CONTROLS
            && self
                .jobs
                .iter()
                .enumerate()
                .any(|(i, job)| match job.phase {
                    Phase::Ready { .. } | Phase::Waiting | Phase::Retrying { .. } => true,
                    Phase::Running { stop: None, .. } => {
                        matches!(self.retry(i, 0, at), Phase::Retrying { .. })
                    }
                    _ => false,
                })
    }

    /// A terminal plan cannot be reopened by a control request.
    pub fn control(&self) -> Control {
        self.control_at(self.now)
    }

    fn control_at(&self, now_ms: u64) -> Control {
        Control {
            paused: self.held() && !self.done(),
            revision: self.journal.steps.len() as u16,
            can_change: self.can_change(now_ms),
        }
    }

    /// Change future dispatch only, against the exact reviewed revision.
    /// Process a due wake separately before requesting a new decision. A
    /// rejected command cannot advance time or conceal a deadline.
    pub fn set_paused(
        &mut self,
        paused: bool,
        revision: u16,
        now_ms: u64,
    ) -> Result<Control, Error> {
        if usize::from(revision) != self.journal.steps.len()
            || paused == self.held()
            || !self.can_change(now_ms)
        {
            return Err(Error::Stale);
        }
        self.now = now_ms;
        self.controls += 1;
        self.journal.steps.push(Step::Control {
            paused,
            revision,
            at: now_ms,
        });
        Ok(self.control())
    }

    /// Claims in dispatch order, including host rejections. Each tuple
    /// carries the original task label, assigned session and attempt number.
    pub fn claim_history(&self) -> impl Iterator<Item = (&str, &str, u8)> + '_ {
        let mut attempts = [0u8; MAX_TASKS];
        self.journal.steps.iter().filter_map(move |step| {
            let Step::Claim { index, .. } = *step else {
                return None;
            };
            let task = &self.spec().tasks[index];
            attempts[index] += 1;
            Some((task.label.as_str(), task.session.as_str(), attempts[index]))
        })
    }

    /// Match durable control events to their resulting revision, hold state
    /// and number of preceding claims, including claims rejected by the host.
    pub fn control_history(&self) -> impl Iterator<Item = (u16, bool, usize)> + '_ {
        let mut claims = 0;
        self.journal
            .steps
            .iter()
            .filter_map(move |step| match *step {
                Step::Claim { .. } => {
                    claims += 1;
                    None
                }
                Step::Control {
                    paused, revision, ..
                } => Some((revision + 1, paused, claims)),
                _ => None,
            })
    }

    /// The plan at the last recorded transition, suitable for replay.
    pub fn view(&self) -> View {
        self.view_at(self.now)
    }

    /// Evaluate control eligibility at read time without ticking the plan
    /// or changing any recorded state.
    pub fn view_at(&self, now_ms: u64) -> View {
        let tasks = self
            .spec()
            .tasks
            .iter()
            .zip(&self.jobs)
            .map(|(task, job)| {
                let (state, reason) = job.phase.status();
                TaskView {
                    label: task.label.clone(),
                    session: task.session.clone(),
                    depends_on: task.depends_on.clone(),
                    include_results: task.include_results,
                    priority: task.priority,
                    state,
                    attempts: job.attempts,
                    max_attempts: task.max_attempts,
                    deadline_ms: match job.phase {
                        Phase::Running { deadline, .. } => Some(deadline),
                        _ => None,
                    },
                    retry_at_ms: match job.phase {
                        Phase::Retrying { at } => Some(at),
                        _ => None,
                    },
                    requires_cancel: state == State::Cancelling,
                    reason,
                }
            })
            .collect();
        View {
            tasks,
            limits: self.spec().limits,
            started_ms: self.journal.started_ms,
            deadline_ms: self.deadline,
            done: self.done(),
            control: Some(self.control_at(now_ms)),
            spent: self.spent,
            reserved: self.reserved(),
            charged: self.charged,
        }
    }

    /// The host should also wake immediately on a released permit or new command.
    pub fn next_wake(&self) -> Option<u64> {
        let active = self.jobs.iter().filter_map(|job| match job.phase {
            Phase::Running {
                deadline,
                stop: None,
            } => Some(deadline),
            Phase::Retrying { at } => Some(at),
            Phase::Ready { .. } | Phase::Waiting => Some(self.deadline),
            _ => None,
        });
        active.filter(|at| *at > self.now).min()
    }

    /// Expiry signals cancellation without releasing a running attempt's permits.
    /// No-op ticks never grow a checkpoint or spend a durable revision.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let at = now_ms.max(self.now);
        if self.next_wake().is_none_or(|wake| at < wake) {
            return false;
        }
        self.now = at;
        self.propagate();
        self.journal.steps.push(Step::Tick { at });
        true
    }

    // A single topological walk handles every transitive failure and newly ready
    // join. Test settled charges separately from temporary reservations.
    fn propagate(&mut self) {
        for &i in &self.graph.order {
            let current = self.jobs[i].phase;
            let needs = &self.graph.needs[i];
            let mut next = match current {
                Phase::Running { deadline, .. } if self.now >= deadline => {
                    current.stop(Reason::Deadline)
                }
                Phase::Retrying { at } if self.now >= at => Phase::Ready { since: at },
                Phase::Waiting
                    if needs.iter().any(|&p| {
                        let phase = self.jobs[p].phase;
                        phase != Phase::Completed && phase.status().0.terminal()
                    }) =>
                {
                    Phase::Blocked
                }
                Phase::Waiting
                    if needs
                        .iter()
                        .all(|&p| self.jobs[p].phase == Phase::Completed) =>
                {
                    Phase::Ready { since: self.now }
                }
                phase => phase,
            };
            if self.now >= self.deadline {
                next = next.stop(Reason::Deadline);
            } else if matches!(next, Phase::Ready { .. } | Phase::Retrying { .. })
                && !self
                    .charged
                    .plus(self.owner(i).ceiling())
                    .fits(self.spec().limits)
            {
                next = Phase::Failed(Reason::Budget);
            }
            self.jobs[i].phase = next;
        }
    }

    /// Atomically reserve all capacities for the best eligible task. Supply one
    /// owner per live attempt *outside* this plan. The host serializes callers.
    /// Persist tick effects even when no task could be claimed.
    pub fn claim(&mut self, now_ms: u64, busy: &[Owner]) -> Option<Claim> {
        self.tick(now_ms);
        let excluded = if busy.is_empty() {
            0
        } else {
            (0..self.jobs.len())
                .filter(|&i| !self.permits(i, busy))
                .fold(0, |mask, i| mask | (1u32 << i))
        };
        self.take(now_ms.max(self.now), excluded)
    }

    fn permits(&self, i: usize, busy: &[Owner]) -> bool {
        let owner = self.owner(i);
        let limits = self.spec().limits;
        if busy.len() >= usize::from(limits.parallel) {
            return false;
        }
        // A safe retry can retain unconsumed inbox entries. Another task on
        // that session must not take them during backoff or after the wake.
        if self.jobs.iter().enumerate().any(|(other, job)| {
            i != other
                && self.graph.owners[i] == self.graph.owners[other]
                && job.attempts > 0
                && matches!(job.phase, Phase::Retrying { .. } | Phase::Ready { .. })
        }) {
            return false;
        }
        let mut total = 0;
        let mut profile = 0;
        let mut workspace = 0;
        for held in self.running().chain(busy) {
            if held.session == owner.session
                || held.ancestors.contains(&owner.session)
                || owner.ancestors.contains(&held.session)
            {
                return false;
            }
            total += 1;
            profile += u8::from(held.profile == owner.profile);
            workspace += u8::from(held.workspace == owner.workspace);
            if total >= limits.parallel
                || profile >= limits.per_profile
                || workspace >= limits.per_workspace
            {
                return false;
            }
        }
        true
    }

    fn take(&mut self, at: u64, excluded: u32) -> Option<Claim> {
        // Live claims and replay share this guard. The caller still ticks a
        // paused plan so retry clocks and deadlines keep their original time.
        if self.held() {
            return None;
        }
        let held = self.charged.plus(self.reserved());
        let limits = self.spec().limits;
        let (_, Reverse(index)) = self
            .jobs
            .iter()
            .enumerate()
            .filter_map(|(i, job)| {
                let Phase::Ready { since } = job.phase else {
                    return None;
                };
                if excluded & (1u32 << i) != 0
                    || !self.permits(i, &[])
                    || !held.plus(self.owner(i).ceiling()).fits(limits)
                {
                    return None;
                }
                let age = at.saturating_sub(since) / 1000;
                let priority = u64::from(self.spec().tasks[i].priority);
                Some((age + priority, Reverse(i)))
            })
            .max()?;
        let task = &self.journal.spec.tasks[index];
        let deadline_ms = at.saturating_add(task.timeout_ms).min(self.deadline);
        let job = &mut self.jobs[index];
        job.attempts += 1;
        job.phase = Phase::Running {
            deadline: deadline_ms,
            stop: None,
        };
        self.now = at;
        self.journal.steps.push(Step::Claim {
            index,
            at,
            excluded,
        });
        Some(Claim {
            label: task.label.clone(),
            session: task.session.clone(),
            instruction: task.instruction.clone(),
            attempt: job.attempts,
            deadline_ms,
            forward: if task.include_results {
                task.depends_on.clone()
            } else {
                Vec::new()
            },
        })
    }

    /// Cancel the whole plan or the selected node and all dependency descendants.
    /// Terminal evidence remains intact. A duplicate request has no further effect.
    pub fn cancel(&mut self, label: Option<&str>) -> Result<bool, Error> {
        let index = label.map(|name| self.index(name)).transpose()?;
        if index.is_some_and(|i| self.jobs[i].phase.status().0.terminal()) {
            return Ok(false);
        }
        let mut selected = vec![false; self.jobs.len()];
        let mut changed = false;
        for &i in &self.graph.order {
            if index.is_none()
                || index == Some(i)
                || self.graph.needs[i].iter().any(|&p| selected[p])
            {
                selected[i] = true;
                let next = self.jobs[i].phase.stop(Reason::Requested);
                changed |= next != self.jobs[i].phase;
                self.jobs[i].phase = next;
            }
        }
        if changed {
            self.journal.steps.push(Step::Cancel { index });
        }
        Ok(changed)
    }

    /// Settle exactly one live attempt. Stale or duplicate evidence changes nothing.
    /// An unconfirmed interruption or lost reply must use [Outcome::Uncertain].
    pub fn finish(
        &mut self,
        label: &str,
        attempt: u8,
        outcome: Outcome,
        usage: Meter,
        now_ms: u64,
    ) -> Result<(), Error> {
        let index = self.index(label)?;
        if self.jobs[index].attempts != attempt || !self.jobs[index].phase.running() {
            return Err(Error::Stale);
        }
        self.tick(now_ms);
        let at = now_ms.max(self.now);
        self.now = at;
        let bound = self.owner(index).ceiling();
        self.spent = self.spent.plus(usage);
        self.charged = self.charged.plus(usage.conservative(bound));
        let excess = usage.exceeds(bound);
        let Phase::Running { stop, .. } = self.jobs[index].phase else {
            return Err(Error::Stale);
        };
        self.jobs[index].phase = match (outcome, stop) {
            (Outcome::Uncertain, _) => Phase::Uncertain,
            _ if excess => Phase::Failed(Reason::MeterExceeded),
            (_, Some(Reason::Deadline)) => Phase::Failed(Reason::Deadline),
            (Outcome::Completed, _) => Phase::Completed,
            (Outcome::Failed, _) => Phase::Failed(Reason::Provider),
            (Outcome::Cancelled, _) | (_, Some(Reason::Requested)) => Phase::Cancelled,
            (_, Some(reason)) => Phase::Failed(reason),
            (Outcome::Retryable { retry_after_ms }, None) => self.retry(index, retry_after_ms, at),
        };
        self.propagate();
        if excess {
            // The host supplied a bad upper bound. No further work can safely rely on it.
            for job in &mut self.jobs {
                job.phase = job.phase.stop(Reason::MeterExceeded);
            }
        }
        self.journal.steps.push(Step::Finish {
            index,
            attempt,
            at,
            outcome,
            usage,
        });
        Ok(())
    }

    fn retry(&self, i: usize, retry_after_ms: u64, now: u64) -> Phase {
        let task = &self.spec().tasks[i];
        let attempts = self.jobs[i].attempts;
        if attempts >= task.max_attempts {
            return Phase::Failed(Reason::AttemptLimit);
        }
        if !self.owner(i).safe_retry {
            return Phase::Failed(Reason::UnsafeRetry);
        }
        let base = task.backoff_ms << (attempts - 1);
        // Stable, non-secret jitter spreads retries while keeping replay exact.
        let seed = task
            .label
            .bytes()
            .fold(self.journal.started_ms ^ u64::from(attempts), |v, b| {
                v.wrapping_mul(31).wrapping_add(u64::from(b))
            });
        let delay = retry_after_ms.max(base + seed % (base / 4 + 1));
        let at = now.saturating_add(delay);
        if at >= self.deadline {
            return Phase::Failed(Reason::Deadline);
        }
        Phase::Retrying { at }
    }

    /// Validate the entire decision sequence and its derived projection.
    pub fn validate(&self) -> Result<(), Error> {
        if Self::rebuild(self.journal.clone())? == *self {
            Ok(())
        } else {
            Err(Error::Checkpoint)
        }
    }

    fn rebuild(record: Journal) -> Result<Self, Error> {
        // Each attempt contributes at most one claim, one finish and one timed
        // transition. A cancellation must change at least one node.
        if record.steps.len() > MAX_STEPS {
            return Err(Error::Checkpoint);
        }
        let mut plan = Self::admit(record.spec, record.owners, record.started_ms)?;
        let label = |plan: &Self, i: usize| {
            plan.spec()
                .tasks
                .get(i)
                .map(|t| t.label.clone())
                .ok_or(Error::Checkpoint)
        };
        for &step in &record.steps {
            match step {
                Step::Tick { at } => {
                    plan.tick(at);
                }
                Step::Claim {
                    index,
                    at,
                    excluded,
                } => {
                    if excluded.checked_shr(plan.jobs.len() as u32).unwrap_or(0) != 0
                        || at < plan.now
                    {
                        return Err(Error::Checkpoint);
                    }
                    plan.tick(at);
                    let claim = plan.take(at, excluded).ok_or(Error::Checkpoint)?;
                    if claim.label != label(&plan, index)? {
                        return Err(Error::Checkpoint);
                    }
                }
                Step::Finish {
                    index,
                    attempt,
                    at,
                    outcome,
                    usage,
                } => {
                    plan.finish(&label(&plan, index)?, attempt, outcome, usage, at)?;
                }
                Step::Cancel { index } => {
                    let task = index.map(|i| label(&plan, i)).transpose()?;
                    plan.cancel(task.as_deref())?;
                }
                Step::Control {
                    paused,
                    revision,
                    at,
                } => {
                    plan.set_paused(paused, revision, at)
                        .map_err(|_| Error::Checkpoint)?;
                }
            }
        }
        if plan.journal.steps != record.steps {
            return Err(Error::Checkpoint);
        }
        Ok(plan)
    }
}

impl Serialize for Plan {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.journal.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Plan {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::rebuild(Journal::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}
