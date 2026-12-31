//! Native ownership of a single reviewed installation and an ephemeral login.
//! Caller-supplied paths can propose a review. Only an approval of the retained
//! review can probe an executable or change the owner's private profile policy.
use super::Host;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use superquinch_client::request;
use superquinch_core::ProfileId;
use superquinch_daemon::setup::{self, Review};
use superquinch_ipc::DataDir;
use superquinch_protocol::{Call, Harness, Reply, RequestKey};
use tokio::sync::{Semaphore, oneshot};

pub use superquinch_daemon::setup::{Configured, Connected, LoginPrompt};

const STALE: &str = "This review expired. Review the harness again.";
const BUSY: &str = "A connection or sign-in is already in progress.";
const CANCELLED: &str = "Sign-in cancelled. Check the provider before trying again.";
const ENDED: &str = "That sign-in has already ended.";
const OFFLINE: &str =
    "The service is unavailable or out of date. Reconnect before setting up a harness.";
const INVALID: &str = "Could not verify the selected installation.";
const LIFETIME: Duration = Duration::from_secs(600);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    name: ProfileId,
    provider: Harness,
    binary: PathBuf,
}

#[derive(Clone, Serialize)]
pub struct Preview {
    id: RequestKey,
    #[serde(flatten)]
    review: Review,
}

struct Approved {
    view: Preview,
    created: Instant,
    connected: bool,
    attempts: LoginAttempts,
}

struct Login {
    cancel: Option<oneshot::Sender<()>>,
    prompt: Option<LoginPrompt>,
}

// Commands may arrive out of order. Retain the last attempt number for this
// review even after it ends, including a cancellation received before start.
#[derive(Default)]
struct LoginAttempts {
    latest: u32,
    active: Option<Login>,
}

impl LoginAttempts {
    fn begin(&mut self, attempt: u32) -> Result<oneshot::Receiver<()>, &'static str> {
        if attempt <= self.latest {
            return Err(CANCELLED);
        }
        let (cancel, rx) = oneshot::channel();
        self.latest = attempt;
        self.active = Some(Login {
            cancel: Some(cancel),
            prompt: None,
        });
        Ok(rx)
    }

    fn cancel(&mut self, attempt: u32) -> Result<(), &'static str> {
        if self.active.is_none() && attempt > self.latest {
            self.latest = attempt;
            return Ok(());
        }
        let sender = self
            .active
            .as_mut()
            .filter(|_| attempt == self.latest)
            .and_then(|login| login.cancel.take())
            .ok_or(ENDED)?;
        sender.send(()).map_err(|()| ENDED)?;
        self.active = None;
        Ok(())
    }
}

pub(super) struct Setup {
    gate: Semaphore,
    reviewed: Mutex<Option<Approved>>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            gate: Semaphore::new(1),
            reviewed: Mutex::default(),
        }
    }
}

impl Setup {
    // The deadline applies when starting sign-in. An in-flight attempt can
    // outlive its review and must remain cancellable until it completes.
    fn with_login<T>(
        &self,
        id: &str,
        operation: impl FnOnce(&mut LoginAttempts) -> Result<T, &'static str>,
    ) -> Result<T, String> {
        let mut guard = self.reviewed.lock().map_err(|_| STALE)?;
        let current = guard
            .as_mut()
            .filter(|item| item.connected && item.view.id.to_string() == id)
            .ok_or(STALE)?;
        operation(&mut current.attempts).map_err(String::from)
    }

    fn current(&self, id: &str, connected: bool) -> Result<Review, String> {
        let guard = self.reviewed.lock().map_err(|_| STALE)?;
        let current = guard
            .as_ref()
            .filter(|item| {
                item.view.id.to_string() == id
                    && item.connected == connected
                    && item.created.elapsed() < LIFETIME
            })
            .ok_or(STALE)?;
        Ok(current.view.review.clone())
    }
}

async fn verify_binding(data: &DataDir, review: &Review) -> Result<(), String> {
    let call = Call::VerifyProfile {
        profile: review.name.clone(),
    };
    match request(data, call).await {
        Ok(Reply::Registered { provider, .. }) if provider == review.provider.name() => Ok(()),
        _ => Err(
            "The service could not confirm the original profile binding. \
             Check the saved account and installation."
                .into(),
        ),
    }
}

impl Host {
    pub async fn configured(&self) -> Result<Vec<Configured>, String> {
        let path = self.path()?.to_owned();
        tokio::task::spawn_blocking(move || setup::configured(&path))
            .await
            .map_err(|_| INVALID)?
            .map_err(|e| e.message)
            .map(|mut profiles| {
                profiles.retain(|p| p.provider != Harness::Claude || p.direct);
                profiles
            })
    }

    pub async fn review(&self, proposal: Proposal) -> Result<Preview, String> {
        let _guard = self.setup.gate.try_acquire().map_err(|_| BUSY)?;
        *self.setup.reviewed.lock().map_err(|_| BUSY)? = None;
        let path = self.path()?.to_owned();
        let review = tokio::task::spawn_blocking(move || {
            setup::review_account(&path, proposal.name, proposal.provider, proposal.binary)
        })
        .await
        .map_err(|_| INVALID)?
        .map_err(|e| e.message)?;
        let view = Preview {
            id: RequestKey::generate(),
            review,
        };
        *self.setup.reviewed.lock().map_err(|_| BUSY)? = Some(Approved {
            view: view.clone(),
            created: Instant::now(),
            connected: false,
            attempts: LoginAttempts::default(),
        });
        Ok(view)
    }

    /// Render these exact values in a native confirmation. The caller can
    /// subsequently approve only this id, never new launch parameters.
    pub fn confirmation(&self, id: &str) -> Result<String, String> {
        let view = self.setup.current(id, false)?;
        Ok(format!(
            "Trust {} for {}?\n\nProgram  {}\nSHA-256  {}\n\nThis runs the program to check its version and saves the account on this device. Only continue if you trust this installation.",
            view.provider.name(),
            view.name,
            view.resolved_binary.display(),
            view.sha256
        ))
    }

    pub async fn connect(&self, id: &str) -> Result<Connected, String> {
        let _guard = self.setup.gate.try_acquire().map_err(|_| BUSY)?;
        let review = self.setup.current(id, false)?;
        let data = DataDir::existing(self.path()?).map_err(|_| OFFLINE)?;
        let Ok(Reply::Chats { .. }) = request(&data, Call::DesktopTeams {}).await else {
            return Err(OFFLINE.into());
        };
        let Ok(Reply::Profiles { adapters, .. }) = request(&data, Call::Profiles {}).await else {
            return Err(OFFLINE.into());
        };
        let registered = adapters.get(&review.name);
        let direct = review.provider == Harness::Claude;
        if direct && registered.is_some()
            || registered.is_some_and(|p| !review.existing || p != review.provider.name())
            || !direct
                && adapters
                    .iter()
                    .any(|(name, p)| p == review.provider.name() && name != &review.name)
        {
            return Err(
                "This service already has a different binding for that profile or provider.".into(),
            );
        }
        // The label alone cannot authenticate a previously registered
        // profile. Ask the owner to compare its original private binding
        // before the reviewed program can run or receive sign-in.
        if registered.is_some() {
            verify_binding(&data, &review).await?;
        }
        let result = review.connect().await.map_err(|e| e.message)?;
        if !direct && registered.is_none() {
            let call = Call::Register {
                key: RequestKey::generate(),
                profile: review.name.clone(),
                provider: review.provider.name().to_owned(),
            };
            let reply = request(&data, call).await;
            if !matches!(reply, Ok(Reply::Registered { .. })) {
                *self.setup.reviewed.lock().map_err(|_| STALE)? = None;
                let code = reply
                    .err()
                    .map(|e| format!(" ({})", e.fault.code))
                    .unwrap_or_default();
                return Err(format!(
                    "Configuration saved. Registration could not be verified{code}. Review the saved profile and reconnect."
                ));
            }
        }
        let mut reviewed = self.setup.reviewed.lock().map_err(|_| STALE)?;
        let current = reviewed.as_mut().ok_or(STALE)?;
        current.connected = true;
        current.created = Instant::now();
        Ok(result)
    }

    pub async fn login(&self, id: &str, attempt: u32) -> Result<(), String> {
        let _guard = self.setup.gate.try_acquire().map_err(|_| BUSY)?;
        let review = self.setup.current(id, true)?;
        if review.provider == Harness::Claude {
            return Err("Open Claude Code directly to sign in.".into());
        }
        let data = DataDir::existing(self.path()?).map_err(|_| OFFLINE)?;
        let mut rx = self.setup.with_login(id, |logins| logins.begin(attempt))?;
        let status = async {
            tokio::select! {
                biased;
                _ = &mut rx => return Err(CANCELLED.to_owned()),
                result = verify_binding(&data, &review) => result?,
            }
            review
                .login(rx, |prompt| {
                    let _ = self.setup.with_login(id, |logins| {
                        if logins.latest == attempt
                            && let Some(login) = &mut logins.active
                        {
                            login.prompt = Some(prompt);
                        }
                        Ok(())
                    });
                })
                .await
                .map_err(|e| e.message)
        }
        .await;
        self.setup.with_login(id, |logins| {
            if logins.latest == attempt && logins.active.take().is_some() {
                Ok(())
            } else {
                Err(CANCELLED)
            }
        })?;
        status
    }

    pub fn challenge(&self, id: &str, attempt: u32) -> Result<Option<LoginPrompt>, String> {
        self.setup.with_login(id, |logins| {
            Ok(logins
                .active
                .as_ref()
                .filter(|_| logins.latest == attempt)
                .and_then(|login| login.prompt.clone()))
        })
    }

    pub fn cancel_login(&self, id: &str, attempt: u32) -> Result<(), String> {
        self.setup.with_login(id, |logins| logins.cancel(attempt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn approvals_without_a_live_native_review_cannot_start_anything() {
        let host = Host::new(Some(PathBuf::new()));
        let other = RequestKey::generate().to_string();
        assert!(host.confirmation(&other).is_err());
        assert_eq!(host.connect(&other).await.err().as_deref(), Some(STALE));
        assert_eq!(host.login(&other, 1).await.err().as_deref(), Some(STALE));
        assert!(host.challenge(&other, 1).is_err());
        assert!(host.cancel_login(&other, 1).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_outdated_daemon_blocks_connect_before_the_reviewed_program_runs() {
        use std::{fs, os::unix::fs::PermissionsExt};
        use superquinch_ipc::Listener;
        use superquinch_protocol::{
            Fault, Incoming, Outcome, Response, decode, read_frame, write_frame,
        };
        use tokio::io::BufReader;

        let root = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
            .unwrap();
        let data = DataDir::create_new(&root.path().join("store")).unwrap();
        let host = Host::new(Some(data.path().to_owned()));
        let binary = root.path().join("codex");
        fs::write(&binary, "#!/bin/sh\ntouch \"$0-ran\"\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let preview = host
            .review(Proposal {
                name: ProfileId::new("work").unwrap(),
                provider: Harness::Codex,
                binary,
            })
            .await
            .unwrap();
        let id = preview.id.to_string();
        let mut listener = Listener::bind(&data).unwrap();
        let peer = async {
            let mut stream = BufReader::new(listener.accept().await.unwrap());
            let bytes = read_frame(&mut stream).await.unwrap().unwrap();
            let Incoming::Request(request) = decode(&bytes) else {
                panic!("expected a compatibility check");
            };
            assert_eq!(request.call, Call::DesktopTeams {});
            let reply = Response::new(
                request.id,
                Outcome::Error(Fault::new(-32601, "Method not found")),
            );
            write_frame(stream.get_mut(), &reply).await.unwrap();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(host.connect(&id), peer)
        })
        .await
        .unwrap();
        assert_eq!(result.err().as_deref(), Some(OFFLINE));
        assert!(!root.path().join("codex-ran").exists());
    }

    #[test]
    fn cancellation_before_start_prevents_launch_and_old_requests_cannot_cancel_a_retry() {
        let mut attempts = LoginAttempts::default();
        attempts.cancel(1).unwrap();
        assert!(matches!(attempts.begin(1), Err(CANCELLED)));
        let mut second = attempts.begin(2).unwrap();
        assert!(attempts.cancel(1).is_err());
        assert!(matches!(
            second.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        attempts.cancel(2).unwrap();
        assert_eq!(second.try_recv(), Ok(()));
        assert!(attempts.active.is_none());
        assert!(attempts.begin(2).is_err());
    }

    #[test]
    fn late_cancellation_cannot_replace_a_completed_sign_in() {
        let mut attempts = LoginAttempts::default();
        drop(attempts.begin(1).unwrap());
        assert!(attempts.cancel(1).is_err());
        assert!(attempts.active.is_some());
    }

    #[test]
    fn webview_cannot_supply_key_paths_or_approve_in_the_proposal() {
        let base = json!({"name":"local","provider":"claude","binary":"/example"});
        assert!(serde_json::from_value::<Proposal>(base.clone()).is_ok());
        for field in [
            "claude_key_file",
            "workspace",
            "home",
            "use_key_file",
            "trusted",
            "approvals",
            "environment",
            "args",
            "sha256",
        ] {
            let mut value = base.clone();
            value[field] = json!("injected");
            assert!(serde_json::from_value::<Proposal>(value).is_err());
        }
    }
}
