//! Translate a single editor connection into authenticated daemon requests.
//! Dropping this client never stops an accepted execution.
mod team;
use crate::client;
use anyhow::Context;
use std::{path::PathBuf, time::Duration};
use superquinch_acp::{Backend, Error, Mode, Page, Server, Session, Stop, Updates};
use superquinch_core::{ProfileId, Text};
use superquinch_ipc::DataDir;
use superquinch_protocol::{
    Activity, Call, EditorPrompt, EditorScope, Fault, Reply, RequestKey, ServerSpec, SessionRef,
    TaskRef,
};
use tokio::{
    sync::watch,
    time::{Instant, interval, timeout},
};

struct Bridge {
    data: DataDir,
    scope: EditorScope,
}

pub(super) async fn serve(
    path: Option<PathBuf>,
    profile: String,
    repository: String,
    team: Option<String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !superquinch_core::sensitive(&profile)
            && !superquinch_core::sensitive(&repository)
            && !team.as_deref().is_some_and(superquinch_core::sensitive),
        "Remove possible credentials from editor labels"
    );
    let path = path
        .or_else(superquinch_client::default_directory)
        .context("Specify a private --data-dir")?;
    let data = DataDir::open(&path).context("Cannot open private daemon state")?;
    let scope = EditorScope {
        profile: ProfileId::new(profile)?,
        repository: ProfileId::new(repository)?,
        team: team.map(ProfileId::new).transpose()?,
    };
    superquinch_acp::serve(
        tokio::io::BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
        crate::BRAND,
        Bridge { data, scope },
    )
    .await?;
    Ok(())
}

fn map(fault: Fault) -> Error {
    match fault.code {
        -32005 | -32012 | -32031 => Error::Denied,
        -32002 => Error::NotFound,
        -32004 | -32009 => Error::Busy,
        -32006 => Error::Capacity,
        -32602 | -32010 => Error::Invalid,
        -32603 => Error::Internal,
        _ => Error::Unavailable,
    }
}

impl Bridge {
    async fn call(&self, call: Call) -> Result<Reply, Fault> {
        client::request(&self.data, call).await.map_err(|e| e.fault)
    }

    async fn replay(
        &self,
        session: SessionRef,
        turns: u32,
        updates: &Updates,
    ) -> Result<(), Error> {
        for offset in 0..turns {
            let history = self
                .call(Call::EditorHistory {
                    scope: self.scope.clone(),
                    session,
                    offset,
                })
                .await
                .map_err(map)?;
            if let Reply::EditorObjective { text, plan, .. } = history {
                updates.user(text.as_str()).await?;
                self.replay_plan(session, plan, updates).await?;
                continue;
            }
            let Reply::EditorEntry {
                task,
                text,
                activity,
                ..
            } = history
            else {
                return Err(Error::Internal);
            };
            updates.user(text.as_str()).await?;
            for item in &activity {
                updates.activity(item).await?;
            }
            let result = self.call(Call::Result { task }).await;
            match result {
                Err(fault) if fault.code == -32009 => {
                    updates
                        .agent("[This task is still running. Reload to retrieve its result.]")
                        .await?
                }
                Err(fault) if fault.code == -32014 => updates.agent("[Cancelled]").await?,
                Err(fault) if fault.code == -32011 => {
                    updates
                        .agent("[Outcome unknown. Inspect external effects before retrying.]")
                        .await?
                }
                Err(fault) if matches!(fault.code, -32016..=-32005) => {
                    updates
                        .agent("[The prior attempt ended without a successful result.]")
                        .await?
                }
                other => {
                    emit(other, updates, false).await?;
                }
            }
        }
        Ok(())
    }

    async fn permissions(
        &self,
        registration: RequestKey,
        session: SessionRef,
        task: TaskRef,
        updates: &Updates,
    ) -> Result<(), Error> {
        loop {
            match self
                .call(Call::Watch {
                    session,
                    listener: Some(registration),
                })
                .await
            {
                Ok(Reply::Approval { challenge })
                    if challenge.task == task && challenge.profile == self.scope.profile =>
                {
                    let allow = updates.permission(&challenge).await;
                    // The daemon binds the exact decision to its live attempt.
                    // A cancelled or expired request may already be gone.
                    let _ = self
                        .call(Call::Decide {
                            session,
                            id: challenge.id,
                            digest: challenge.digest,
                            allow,
                        })
                        .await;
                }
                Err(fault) if fault.code == -32015 => continue,
                Err(error) => return Err(map(error)),
                _ => return Err(Error::Denied),
            }
        }
    }

    async fn listening(&self, session: SessionRef, registration: RequestKey) -> Result<(), Error> {
        let mut tick = interval(Duration::from_millis(10));
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            tick.tick().await;
            match self.call(Call::Inspect { session }).await.map_err(map)? {
                Reply::Inspection { running: true, .. } => return Err(Error::Busy),
                Reply::Inspection {
                    listener: Some(id), ..
                } if id == registration => return Ok(()),
                _ => (),
            }
        }
        Err(Error::Unavailable)
    }

    async fn execute(
        &self,
        session: SessionRef,
        task: TaskRef,
        text: Text,
        updates: &Updates,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Stop, Error> {
        let prompt = EditorPrompt {
            scope: self.scope.clone(),
            session,
            task,
            text,
        };
        let request = self.call(Call::EditorRun {
            key: RequestKey::generate(),
            prompt: Box::new(prompt),
        });
        tokio::pin!(request);
        let mut tick = interval(Duration::from_millis(125));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut seen = Vec::new();
        let mut interrupted = false;
        let result = loop {
            tokio::select! {
                biased;
                result = &mut request => break result,
                _ = cancel.changed(), if !interrupted && !*cancel.borrow() => {
                    if !*cancel.borrow() {
                        return Err(Error::Unavailable);
                    }
                }
                _ = tick.tick() => {
                    if *cancel.borrow() && !interrupted {
                        // A cancel can arrive before admission. Retry the live
                        // control only, never the original prompt.
                        interrupted = self.call(Call::Interrupt { session, task }).await.is_ok();
                    } else if !interrupted
                        && let Ok(Reply::Inspection { task: Some(active), observed, .. }) =
                            self.call(Call::Inspect { session }).await
                        && active == task
                        && !observed.activity.is_empty()
                    {
                        self.call(Call::EditorActivity {
                            scope: self.scope.clone(), session, task,
                        }).await.map_err(map)?;
                        report(updates, &mut seen, &observed.activity).await?;
                    }
                }
            }
        };
        if *cancel.borrow() && result.is_ok() {
            return Ok(Stop::Cancelled);
        }
        if result.is_ok() {
            let Reply::EditorActivity { activity, .. } = self
                .call(Call::EditorActivity {
                    scope: self.scope.clone(),
                    session,
                    task,
                })
                .await
                .map_err(map)?
            else {
                return Err(Error::Internal);
            };
            report(updates, &mut seen, &activity).await?;
        }
        let cancelled = *cancel.borrow();
        emit(result, updates, cancelled).await
    }
}

async fn report(
    updates: &Updates,
    seen: &mut Vec<Activity>,
    activity: &[Activity],
) -> Result<(), Error> {
    // The daemon exposes a rolling activity window. Do not repeat its overlap.
    let overlap = (0..=seen.len().min(activity.len()))
        .rev()
        .find(|n| seen.ends_with(&activity[..*n]))
        .unwrap_or(0);
    for item in &activity[overlap..] {
        updates.activity(item).await?;
    }
    *seen = activity.to_vec();
    Ok(())
}

async fn emit(
    result: Result<Reply, Fault>,
    updates: &Updates,
    cancelled: bool,
) -> Result<Stop, Error> {
    match result {
        Err(fault) if fault.code == -32014 || (cancelled && fault.code == -32005) => {
            return Ok(Stop::Cancelled);
        }
        Err(fault) if fault.code == -32005 => return Ok(Stop::Refusal),
        Err(fault) => return Err(map(fault)),
        Ok(Reply::Completed { output, .. }) => updates.agent(output.as_str()).await?,
        Ok(Reply::ProviderCompleted { output, .. }) => updates.agent(&output).await?,
        _ => return Err(Error::Internal),
    }
    Ok(if cancelled {
        Stop::Cancelled
    } else {
        Stop::EndTurn
    })
}

impl Backend for Bridge {
    async fn open(
        &self,
        cwd: String,
        servers: Vec<Server>,
        mode: Mode,
        updates: Updates,
    ) -> Result<SessionRef, Error> {
        let scope = self.scope.clone();
        let servers = servers
            .into_iter()
            .map(|s| ServerSpec {
                name: s.name,
                command: s.command,
                args: s.args,
            })
            .collect();
        let call = match mode {
            Mode::New => Call::EditorNew {
                key: RequestKey::generate(),
                scope,
                cwd,
                servers,
            },
            Mode::Load(session) | Mode::Resume(session) => Call::EditorOpen {
                scope,
                session,
                cwd,
                servers,
            },
        };
        let Reply::EditorReady { session, turns } = self.call(call).await.map_err(map)? else {
            return Err(Error::Internal);
        };
        if matches!(mode, Mode::Load(_)) {
            self.replay(session, turns, &updates).await?;
        }
        Ok(session)
    }

    async fn list(&self, cwd: Option<String>, cursor: Option<String>) -> Result<Page, Error> {
        let after = cursor
            .map(|id| id.parse().map_err(|_| Error::Invalid))
            .transpose()?;
        let Reply::EditorPage {
            cwd,
            sessions,
            next,
        } = self
            .call(Call::EditorList {
                scope: self.scope.clone(),
                cwd,
                after,
            })
            .await
            .map_err(map)?
        else {
            return Err(Error::Internal);
        };
        Ok(Page {
            sessions: sessions
                .into_iter()
                .map(|id| Session {
                    id,
                    cwd: cwd.clone(),
                    title: Some(format!(
                        "{} · {}",
                        self.scope.team.as_ref().unwrap_or(&self.scope.profile),
                        &id.to_string()[..8]
                    )),
                })
                .collect(),
            next: next.map(|s| s.to_string()),
        })
    }

    async fn prompt(
        &self,
        session: SessionRef,
        text: Text,
        updates: Updates,
        cancel: watch::Receiver<bool>,
    ) -> Result<Stop, Error> {
        if self.scope.team.is_some() {
            return self.run_team(session, text, &updates, cancel).await;
        }
        let task = TaskRef::generate();
        let registration = RequestKey::generate();
        let listener = self.permissions(registration, session, task, &updates);
        tokio::pin!(listener);
        tokio::select! {
            biased;
            result=&mut listener=>{result?;return Err(Error::Unavailable);}
            ready=timeout(Duration::from_secs(5),self.listening(session, registration))=>ready.map_err(|_|Error::Unavailable)??,
        }
        if *cancel.borrow() {
            return Ok(Stop::Cancelled);
        }
        let running = self.execute(session, task, text, &updates, cancel);
        tokio::pin!(running);
        tokio::select! {
            result=&mut running=>result,
            // Losing approval access cannot grant a tool or cancel unrelated
            // work. The daemon remains responsible for terminal evidence.
            _=listener=>running.await,
        }
    }
}
