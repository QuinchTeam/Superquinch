//! Owner-initiated sign-in on a fresh supervised connection, never a session.

mod antigravity;
mod codex;

use std::time::Duration;

use serde_json::{Value, json};
use superquinch_harness::{Action, Input, Operation, Start};
use superquinch_supervisor::LineProcess;
use tokio::{sync::oneshot, time::timeout};

use super::*;

const LOGIN_TIME: Duration = Duration::from_secs(15 * 60);

fn failed() -> Fault {
    Fault::new(
        -32012,
        "Provider sign-in could not be verified. Check the account and managed sign-in requirements before trying again",
    )
}

fn cancelled() -> Fault {
    Fault::new(
        -32012,
        "Sign-in stopped. Check the provider before trying again",
    )
}

/// Ephemeral challenge. Do not log, persist, or show outside the initiating
/// window. Empty fields mean an agent handles its browser flow directly.
#[derive(Clone, Serialize)]
pub struct LoginPrompt {
    /// Fixed official device login page.
    pub url: Option<String>,
    /// One-time provider code for the initiating user only.
    pub code: Option<String>,
}

impl Review {
    /// Check a connected profile and begin provider-managed authentication only
    /// on explicit request. Dropping the sender also requests cancellation.
    pub async fn login(
        &self,
        cancel: oneshot::Receiver<()>,
        prompt: impl FnOnce(LoginPrompt) + Send,
    ) -> Result<(), Fault> {
        self.login_with_timeout(cancel, prompt, LOGIN_TIME).await
    }

    pub(super) async fn login_with_timeout(
        &self,
        mut cancel: oneshot::Receiver<()>,
        prompt: impl FnOnce(LoginPrompt) + Send,
        duration: Duration,
    ) -> Result<(), Fault> {
        if self.provider == Harness::Claude {
            return Err(Fault::new(
                -32012,
                "Claude Code requires an operator-provisioned API key file or foreground daemon",
            ));
        }
        if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
            return Err(cancelled());
        }
        let this = self.clone();
        let (_guard, profile) = tokio::task::spawn_blocking(move || {
            let guard = store::lock(&this.proof.data)?;
            Ok::<_, Fault>((guard, this.authorized()?))
        })
        .await
        .map_err(|_| Fault::internal())??;
        let program = profile.scoped_program().await?;
        if program.binary() != self.resolved_binary {
            return Err(changed());
        }
        policy::probe(self.provider, &program).await?;
        self.authorized()?;
        if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
            return Err(cancelled());
        }
        let cwd = program.workspace().to_str().ok_or_else(changed)?.to_owned();
        // Reuse pinned adapter flags and initialization. Do not take the
        // adapter's normal next step, which could open or resume a session.
        let mut adapter = crate::providers::adapter(
            self.provider,
            Start {
                cwd: cwd.clone(),
                operation: Operation::List,
            },
        );
        let args = adapter.args().map_err(|_| failed())?;
        let launch = adapter.step(Input::Launch).map_err(|_| failed())?;
        let [Action::Write(init)] = launch.as_slice() else {
            return Err(failed());
        };
        let process = program
            .launch(
                &args,
                &profile.environment(),
                if self.provider == Harness::Antigravity {
                    superquinch_supervisor::Authentication::BrowserSignIn
                } else {
                    superquinch_supervisor::Authentication::None
                },
                duration + Duration::from_secs(10),
            )
            .await
            .map_err(|_| failed())?;
        let mut channel = Channel {
            process,
            remaining: 128,
            pending: None,
        };
        let exchange = async {
            channel.send(init).await?;
            match self.provider {
                Harness::Codex => channel.codex(prompt).await,
                Harness::Antigravity => channel.antigravity(&cwd, prompt).await,
                Harness::Claude => Err(policy::unknown()),
            }
        };
        let result = tokio::select! {
            biased;
            _ = &mut cancel => Err(cancelled()),
            result = timeout(duration, exchange) => result.unwrap_or_else(|_| Err(Fault::new(
                -32012, "Sign-in timed out. Check the provider before trying again"
            ))),
        };
        channel.close(result.is_ok()).await?;
        result?;
        self.authorized()?;
        Ok(())
    }

    fn authorized(&self) -> Result<Profile, Fault> {
        let binding = self.proof.connected.get().ok_or_else(changed)?;
        self.proof
            .data
            .validate_file("providers.json")
            .map_err(|_| changed())?;
        let profile = Profile::load(self.proof.data.path(), &self.name)?;
        if &profile.binding()? != binding {
            return Err(changed());
        }
        Ok(profile)
    }
}

struct Channel {
    process: LineProcess,
    remaining: usize,
    pending: Option<String>,
}

impl Channel {
    async fn send(&mut self, frame: &Value) -> Result<(), Fault> {
        let bytes = serde_json::to_vec(frame).map_err(|_| failed())?;
        self.process.send(&bytes).await.map_err(|_| failed())
    }

    async fn receive(&mut self) -> Result<Value, Fault> {
        self.remaining = self.remaining.checked_sub(1).ok_or_else(failed)?;
        let bytes = self
            .process
            .recv()
            .await
            .map_err(|_| failed())?
            .ok_or_else(failed)?;
        if bytes.len() > 65536 {
            return Err(failed());
        }
        let frame = superquinch_protocol::strict_json(&bytes).map_err(|_| failed())?;
        if !frame.is_object()
            || (frame.get("method").is_some()
                && (frame.get("id").is_some()
                    || frame.get("result").is_some()
                    || frame.get("error").is_some()))
        {
            // No server request can obtain a token, filesystem access, or
            // authorization from this narrow sign-in connection.
            return Err(failed());
        }
        Ok(frame)
    }

    async fn close(mut self, success: bool) -> Result<(), Fault> {
        if let Some(id) = self.pending.take() {
            // Only a locally pending challenge can be cancelled. An absent
            // acknowledgement leaves provider-side effects uncertain.
            let _ = timeout(Duration::from_secs(1), async {
                self.send(&json!({"id":5,"method":"account/login/cancel","params":{"loginId":id}}))
                    .await?;
                self.receive().await
            })
            .await;
        }
        if success {
            self.process.close_input();
            let drain = async {
                while self.process.recv().await?.is_some() {}
                Ok::<_, superquinch_supervisor::Error>(())
            };
            if let Ok(result) = timeout(Duration::from_secs(3), drain).await {
                return result.map_err(|_| failed());
            }
        }
        match self.process.terminate().await {
            Err(superquinch_supervisor::Error::Cleanup) => Err(failed()),
            Err(_) if success => Err(failed()),
            _ => Ok(()),
        }
    }
}
