//! Turn I/O is supervised independently of the serialized journal writer.
//! A dropped client never owns the turn. All worker messages are scoped by attempt.
#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context, Result, ensure};
use superquinch_core::{ProfileId, ProviderError, Text, TurnResult};
use superquinch_orchestrator::Turn;
use superquinch_protocol::{
    Call, ChatScope, Fault, Observation, Outcome, Reply, RequestKey, SessionRef, TaskRef,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
};

use crate::{
    approvals::{Desk, Review},
    owner::Owner,
    policy::{self, Binding, Profile},
    projection::{editor, workspace},
    providers::{self, End},
    worker,
};

pub(super) type ReplyTx = oneshot::Sender<Outcome>;

pub(super) enum Admission {
    Verify {
        key: RequestKey,
        profile: ProfileId,
        provider: String,
    },
    Workspace(Box<workspace::Job>),
    Run(Box<Work>),
    Ready(Outcome),
}
impl Admission {
    pub(super) fn error(fault: Fault) -> Self {
        Self::Ready(Outcome::Error(fault))
    }
}

#[derive(Clone)]
pub(super) struct Target {
    pub(super) data: PathBuf,
    pub(super) profile: ProfileId,
    pub(super) binding: Binding,
    pub(super) resume: Option<String>,
    pub(super) checkout: Option<workspace::Scope>,
    pub(super) chat: Option<ChatScope>,
    pub(super) editor: Option<editor::Permit>,
}

impl Target {
    pub(super) fn chat_profile(&self, profile: Profile) -> Result<Profile, Fault> {
        let scope = self.chat.as_ref().ok_or_else(policy::denied)?;
        if self.editor.is_some() || self.checkout.is_some() {
            return Err(policy::denied());
        }
        let path = crate::setup::project::resolve(&self.data, scope)?;
        profile.in_chat(&self.data, path)
    }

    /// Steers and positive permissions extend the input to an existing process.
    /// Verify the same editor, original workspace and effective launch scope.
    pub(super) fn authorize_input(
        &self,
        workspace: &std::path::Path,
        expected: &Binding,
    ) -> Result<(), Fault> {
        if let Some(editor) = &self.editor {
            editor.recheck()?;
        }
        let mut profile = Profile::load(&self.data, &self.profile)?;
        if profile.binding()? != self.binding {
            return Err(policy::denied());
        }
        if self.chat.is_some() {
            profile = self.chat_profile(profile)?;
        } else if let Some(checkout) = &self.checkout {
            checkout
                .check_path(&profile.workspace, workspace)
                .map_err(|_| policy::denied())?;
            profile = profile.scoped(workspace.to_owned())?;
        }
        if profile.workspace != workspace || profile.binding()? != *expected {
            return Err(policy::denied());
        }
        Ok(())
    }
}

pub(super) struct Work {
    pub(super) team: Option<superquinch_harness::TeamTurn>,
    pub(super) session: SessionRef,
    pub(super) task: TaskRef,
    pub(super) key: RequestKey,
    pub(super) turn: Turn,
    pub(super) context: Option<Text>,
    pub(super) previous_usage: Option<superquinch_harness::Usage>,
    pub(super) target: Option<Target>,
    pub(super) tool: Option<Box<(editor::Permit, editor::Invocation)>>,
}

pub(super) enum Finished {
    Tool(String, Result<superquinch_mcp::Output, Fault>),
    Fake(Result<TurnResult, ProviderError>),
    Native(Box<Observation>, Result<End, Fault>),
}

#[derive(Default, Clone)]
pub(super) struct Progress {
    pub(super) observed: Observation,
    pub(super) preview: String,
}

pub(super) enum Effect {
    Bound(String),
    Permission(bool),
}
pub(super) enum Notice {
    Record(Effect, oneshot::Sender<bool>),
    Review(Box<Review>),
}

pub(super) struct Control {
    pub(super) cancel: watch::Receiver<bool>,
    pub(super) steer: mpsc::Receiver<(Text, ReplyTx)>,
    pub(super) progress: watch::Sender<Progress>,
    events: mpsc::Sender<(SessionRef, RequestKey, Notice)>,
}

impl Control {
    pub(super) async fn notify(&self, work: &Work, notice: Notice) -> Result<(), Fault> {
        self.events
            .send((work.session, work.key, notice))
            .await
            .map_err(|_| Fault::internal())
    }
    pub(super) async fn record(&self, work: &Work, effect: Effect) -> Result<(), Fault> {
        let (send, receive) = oneshot::channel();
        self.notify(work, Notice::Record(effect, send)).await?;
        if !receive.await.unwrap_or(false) {
            return Err(policy::denied());
        }
        Ok(())
    }
}

struct Active {
    task: TaskRef,
    key: RequestKey,
    target: Option<Target>,
    tool: bool,
    cancel: watch::Sender<bool>,
    steer: mpsc::Sender<(Text, ReplyTx)>,
    progress: watch::Receiver<Progress>,
}

pub(super) enum Signal {
    Verified {
        key: RequestKey,
        profile: ProfileId,
        provider: String,
        binding: Result<Binding, Fault>,
        reply: ReplyTx,
    },
    Event(SessionRef, RequestKey, Notice),
    Workspace(Box<Call>, Result<workspace::Update, Fault>, ReplyTx),
    Finished(Box<Work>, Finished, ReplyTx),
    Query,
}

pub(super) struct Live {
    active: BTreeMap<SessionRef, Active>,
    desk: Desk,
    tx: mpsc::Sender<(SessionRef, RequestKey, Notice)>,
    rx: mpsc::Receiver<(SessionRef, RequestKey, Notice)>,
    jobs: JoinSet<Signal>,
    stopping: watch::Sender<bool>,
}

fn stale() -> Fault {
    Fault::new(-32004, "No matching live provider turn")
}
fn reply_to(reply: ReplyTx, outcome: Result<Reply, Fault>) {
    let _ = reply.send(outcome.map_or_else(Outcome::Error, Outcome::Result));
}

impl Live {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::channel(16);
        Self {
            active: BTreeMap::new(),
            desk: Desk::default(),
            tx,
            rx,
            jobs: JoinSet::new(),
            stopping: watch::channel(false).0,
        }
    }
    pub(super) async fn drive(&mut self, owner: &mut Owner) -> Result<()> {
        // Detached runs use the same supervisor as manual Execute. Dropping
        // the response half cannot change ownership of a durable attempt.
        while let Some(work) = owner.schedule().await? {
            self.start(work, oneshot::channel().0);
        }
        for task in owner.cancellations() {
            if let Some((&session, active)) = self.active.iter().find(|(_, a)| a.task == task)
                && !*active.cancel.borrow()
            {
                active.cancel.send_replace(true);
                self.desk.clear(session);
            }
        }
        Ok(())
    }

    pub(super) async fn next(&mut self) -> Result<Signal> {
        tokio::select! {
            Some((session,key,message))=self.rx.recv()=>Ok(Signal::Event(session,key,message)),
            Some(result)=self.jobs.join_next()=>result.context("provider I/O task lost"),
        }
    }

    pub(super) async fn receive(&mut self, owner: &mut Owner, signal: Signal) -> Result<()> {
        match signal {
            Signal::Event(session, key, event) => {
                let Some(active) = self.active.get(&session).filter(|a| a.key == key) else {
                    return Ok(());
                };
                match event {
                    Notice::Record(effect, ack) => {
                        if matches!(effect, Effect::Permission(true)) && *active.cancel.borrow() {
                            let _ = ack.send(false);
                        } else {
                            let _ = ack.send(owner.observe(session, active.task, effect).await?);
                        }
                    }
                    Notice::Review(review) if !*active.cancel.borrow() => {
                        self.desk.request(*review)
                    }
                    Notice::Review(_) => (),
                }
            }
            Signal::Finished(work, mut finished, reply) => {
                let active = self
                    .active
                    .remove(&work.session)
                    .context("missing live reservation")?;
                ensure!(active.key == work.key, "unexpected completion");
                self.desk.clear(work.session);
                // Interrupt can be accepted while the provider drains or its
                // completion waits here. Honor it before creating new work,
                // without claiming the provider confirmed an interruption.
                if *active.cancel.borrow()
                    && let Finished::Native(_, Ok(end @ End::Delegated(_))) = &mut finished
                {
                    *end = End::Complete(
                        "Interruption requested. Worker assignments withheld.".into(),
                        None,
                    );
                }
                let _ = reply.send(owner.finish(*work, finished).await?);
            }
            Signal::Verified {
                key,
                profile,
                provider,
                binding,
                reply,
            } => {
                let outcome = match binding {
                    Err(error) => Outcome::Error(error),
                    Ok(binding) => owner.register(key, profile, provider, binding).await?,
                };
                let _ = reply.send(outcome);
            }
            Signal::Workspace(call, result, reply) => {
                let _ = reply.send(owner.finish_job(*call, result).await?);
            }
            Signal::Query => (),
        }
        Ok(())
    }

    pub(super) fn idle(&self) -> bool {
        self.active.is_empty() && !self.draining() && self.desk.idle()
    }

    pub(super) fn draining(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub(super) fn stop(&mut self) {
        self.stopping.send_replace(true);
        self.desk = Desk::default();
        for active in self.active.values() {
            if active.target.is_some() || active.tool {
                active.cancel.send_replace(true);
            }
        }
    }

    pub(super) async fn submit(
        &mut self,
        owner: &mut Owner,
        call: Call,
        reply: ReplyTx,
    ) -> Result<()> {
        if let Call::Steer { text, .. }
        | Call::Assign {
            instruction: text, ..
        }
        | Call::Broadcast { body: text, .. }
        | Call::Send { body: text, .. } = &call
            && superquinch_core::sensitive(text.as_str())
        {
            reply_to(
                reply,
                Err(Fault::new(
                    -32005,
                    "Possible credential detected. Remove secrets before submitting content",
                )),
            );
            return Ok(());
        }
        if workspace::external(&call) && self.jobs.len() >= 16 {
            reply_to(
                reply,
                Err(Fault::new(-32009, "Too many outstanding operations")),
            );
            return Ok(());
        }
        match call {
            Call::Discover { ref profile } | Call::NativeList { ref profile } => {
                let profile = profile.clone();
                if self.jobs.len() >= 16 {
                    reply_to(
                        reply,
                        Err(Fault::new(-32009, "Too many outstanding provider queries")),
                    );
                    return Ok(());
                }
                let data = owner.data.clone();
                let binding = owner.registered(&profile);
                let list = matches!(call, Call::NativeList { .. });
                self.jobs.spawn(async move {
                    let result = if list {
                        match binding {
                            Err(fault) => Err(fault),
                            Ok(binding) => {
                                providers::list(Target {
                                    data,
                                    profile,
                                    binding,
                                    resume: None,
                                    checkout: None,
                                    chat: None,
                                    editor: None,
                                })
                                .await
                            }
                        }
                    } else {
                        Profile::check(data, profile, None)
                            .await
                            .map(|(_, _, reply)| reply)
                    };
                    reply_to(reply, result);
                    Signal::Query
                });
            }
            Call::Monitor {} => {
                let mut snapshot = owner.monitor();
                let mut candidates = BTreeMap::new();
                if let Reply::Monitor { sessions, .. } = &mut snapshot {
                    for status in sessions {
                        let id = status.session.id;
                        status.remaining_ms = self.desk.remaining_ms(id);
                        status.can_arm &= !self.desk.listening(id) && status.remaining_ms.is_none();
                        if let Some(active) = self.active.get(&id) {
                            status.running = true;
                            let caps = active.progress.borrow().observed.capabilities;
                            let live = !*active.cancel.borrow();
                            status.can_interrupt =
                                live && (active.tool || caps.is_some_and(|c| c.interrupt));
                            status.can_steer = live && caps.is_some_and(|c| c.steer);
                            status.can_arm &= live && caps.is_some_and(|c| c.approvals);
                        }
                        if (status.can_arm || status.can_steer)
                            && let Ok(binding) = owner.registered(&status.session.profile)
                        {
                            candidates.insert(status.session.profile.clone(), binding);
                        }
                    }
                }
                if candidates.is_empty() {
                    reply_to(reply, Ok(snapshot));
                } else if self.jobs.len() >= 16 {
                    reply_to(
                        reply,
                        Err(Fault::new(-32009, "Too many outstanding operations")),
                    );
                } else {
                    let data = owner.data.clone();
                    self.jobs.spawn_blocking(move || {
                        let eligible = Profile::monitor_bindings(&data);
                        if let Reply::Monitor { sessions, .. } = &mut snapshot {
                            for status in sessions {
                                let label = &status.session.profile;
                                let policy = eligible
                                    .get(label)
                                    .filter(|(pin, _)| candidates.get(label) == Some(pin));
                                status.can_arm &= policy.is_some_and(|(_, approvals)| *approvals);
                                status.can_steer &= policy.is_some();
                            }
                        }
                        reply_to(reply, Ok(snapshot));
                        Signal::Query
                    });
                }
            }
            Call::Inspect { session } if self.active.contains_key(&session) => {
                let active = &self.active[&session];
                let p = active.progress.borrow();
                reply_to(
                    reply,
                    Ok(Reply::Inspection {
                        session,
                        task: Some(active.task),
                        running: true,
                        listening: self.desk.listening(session),
                        listener: self.desk.registration(session),
                        pending_approval: self.desk.pending(session),
                        preview: (!p.preview.is_empty()).then(|| p.preview.clone()),
                        observed: Box::new(p.observed.clone()),
                    }),
                );
            }
            Call::Watch { session, listener } => {
                if owner.session_exists(session) {
                    self.desk.listen(session, listener, reply);
                } else {
                    reply_to(reply, Err(stale()));
                }
            }
            Call::Decide {
                session,
                id,
                digest,
                allow,
            } => {
                let result = self
                    .active
                    .get(&session)
                    .filter(|a| !*a.cancel.borrow())
                    .filter(|a| a.target.is_some() || a.tool)
                    .map(|a| (a.task, a.target.as_ref()))
                    .ok_or_else(stale)
                    .and_then(|(task, target)| {
                        self.desk.decide(target, session, task, id, &digest, allow)
                    });
                reply_to(reply, result);
            }
            Call::Steer {
                session,
                task,
                text,
            } => {
                if let Some(active) = self
                    .active
                    .get(&session)
                    .filter(|a| a.task == task && !*a.cancel.borrow())
                {
                    if !active
                        .progress
                        .borrow()
                        .observed
                        .capabilities
                        .is_some_and(|caps| caps.steer)
                    {
                        reply_to(reply, Err(policy::unknown()));
                    } else if let Err(error) = active.steer.try_send((text, reply)) {
                        reply_to(
                            error.into_inner().1,
                            Err(Fault::new(-32009, "Steering queue unavailable")),
                        );
                    }
                } else {
                    reply_to(reply, Err(stale()));
                }
            }
            Call::Interrupt { session, task } => {
                if let Some(active) = self
                    .active
                    .get(&session)
                    .filter(|a| a.task == task && (a.target.is_some() || a.tool))
                {
                    active.cancel.send_replace(true);
                    self.desk.clear(session);
                    reply_to(reply, Ok(Reply::InterruptRequested { session, task }));
                } else {
                    reply_to(reply, Err(stale()));
                }
            }
            _ => match owner.admit(call).await? {
                Admission::Ready(mut outcome) => {
                    if let Outcome::Result(Reply::Inspection {
                        session,
                        listening,
                        listener,
                        ..
                    }) = &mut outcome
                    {
                        *listening = self.desk.listening(*session);
                        *listener = self.desk.registration(*session);
                    }
                    let _ = reply.send(outcome);
                }
                Admission::Run(work) => self.start(work, reply),
                Admission::Workspace(job) => {
                    let mut stop = self.stopping.subscribe();
                    self.jobs.spawn(async move {
                        let result = tokio::select! {
                            value=job.run()=>value,
                            _=stop.changed()=>Err(workspace::uncertain()),
                        };
                        Signal::Workspace(Box::new(job.call), result, reply)
                    });
                }
                Admission::Verify {
                    key,
                    profile,
                    provider,
                } => {
                    if self.jobs.len() >= 16 {
                        reply_to(
                            reply,
                            Err(Fault::new(-32009, "Too many outstanding provider queries")),
                        );
                        return Ok(());
                    }
                    let data = owner.data.clone();
                    self.jobs.spawn(async move {
                        let binding = Profile::authorize(data, &profile, &provider).await;
                        Signal::Verified {
                            key,
                            profile,
                            provider,
                            binding,
                            reply,
                        }
                    });
                }
            },
        }
        Ok(())
    }

    fn start(&mut self, work: Box<Work>, reply: ReplyTx) {
        let (cancel, cancellation) = watch::channel(false);
        let (steer, requests) = mpsc::channel(1);
        let (progress, updates) = watch::channel(Progress::default());
        let active = Active {
            task: work.task,
            key: work.key,
            target: if work.tool.is_none() {
                work.target.clone()
            } else {
                None
            },
            tool: work.tool.is_some(),
            cancel,
            steer,
            progress: updates,
        };
        self.active.insert(work.session, active);
        let mut control = Control {
            cancel: cancellation,
            steer: requests,
            progress,
            events: self.tx.clone(),
        };
        self.jobs.spawn(async move {
            let result = if let Some((permit, tool)) = work.tool.as_deref() {
                Finished::Tool(
                    tool.name.clone(),
                    run_tool(&work, &mut control, permit, tool).await,
                )
            } else if let Some(target) = &work.target {
                let result = providers::execute(&work, target, &mut control).await;
                let observed = control.progress.borrow().observed.clone();
                Finished::Native(Box::new(observed), result)
            } else {
                Finished::Fake(worker::dispatch(&work.turn, work.context.as_ref()).await)
            };
            Signal::Finished(work, result, reply)
        });
    }
}

// A prompt can request a policy-listed MCP tool. The live operator grants the
// exact call once. Losing contact before the grant cannot start the process.
async fn run_tool(
    work: &Work,
    control: &mut Control,
    permit: &editor::Permit,
    tool: &editor::Invocation,
) -> Result<superquinch_mcp::Output, Fault> {
    let stopped = || Fault::new(-32014, "MCP request cancelled before launch");
    if *control.cancel.borrow() {
        return Err(stopped());
    }
    let challenge = tool.challenge(permit, work.session, work.task, work.key)?;
    let deadline = tokio::time::Instant::now() + crate::approvals::TTL;
    let (answer, rx) = oneshot::channel();
    control
        .notify(
            work,
            Notice::Review(Box::new(Review::tool(challenge, answer))),
        )
        .await?;
    let allowed = tokio::select! {
        biased;
        _=control.cancel.changed()=>return Err(stopped()),
        result=tokio::time::timeout_at(deadline,rx)=>matches!(result,Ok(Ok(true))),
    };
    control.record(work, Effect::Permission(allowed)).await?;
    if *control.cancel.borrow() {
        return Err(stopped());
    }
    if !allowed || tokio::time::Instant::now() >= deadline {
        return Err(Fault::new(-32005, "MCP operation not approved"));
    }
    tokio::select! {
        biased;
        _=control.cancel.changed()=>Err(Fault::new(-32011,"MCP interruption requested. Check external effects before continuing")),
        result=tool.invoke(permit)=>result,
    }
}
