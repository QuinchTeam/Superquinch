//! Reserve only empty, owner-private account directories at review. A cancelled
//! review may remove its own empty directories, never recursive user content.
use std::sync::atomic::{AtomicBool, Ordering};

use super::project::Selection;
use super::*;
use superquinch_supervisor::{ClaudeAction, ClaudeSettings};

/// One native Claude Code action. No chat content, launch arguments or
/// authentication state cross this boundary.
pub struct NativeClaude {
    data: PathBuf,
    project: Option<Selection>,
    profile: Profile,
    binding: Binding,
}

impl NativeClaude {
    /// Bind a human-readable native confirmation to an exact account, binary
    /// pin and project identity. Call on a blocking thread.
    pub fn prepare(
        data: &Path,
        name: &ProfileId,
        project: Option<Selection>,
    ) -> Result<Self, Fault> {
        let mut profile = Profile::configured(data, name)?;
        if !profile.direct_claude() {
            return Err(policy::denied());
        }
        if let Some(folder) = &project {
            profile = profile.in_chat(data, folder.resolve(data)?)?;
        }
        let binding = profile.binding()?;
        Ok(Self {
            data: data.to_owned(),
            project,
            profile,
            binding,
        })
    }

    /// Return only an explicitly selected project. Omit private working paths.
    pub fn folder(&self) -> Option<&Path> {
        self.project
            .as_ref()
            .map(|_| self.profile.workspace.as_path())
    }

    /// Show the original pinned installation in the native prompt.
    pub fn binary(&self) -> &Path {
        &self.profile.binary
    }

    async fn current(&self) -> Result<(), Fault> {
        let (data, name, selection) = (
            self.data.clone(),
            self.profile.name.clone(),
            self.project.clone(),
        );
        let fresh = tokio::task::spawn_blocking(move || Self::prepare(&data, &name, selection))
            .await
            .map_err(|_| changed())??;
        if fresh.binding != self.binding {
            return Err(changed());
        }
        Ok(())
    }

    async fn signed_in(&self, program: &Program) -> Result<bool, Fault> {
        self.current().await?;
        let result = program
            .claude_signed_in(&self.profile.home)
            .await
            .map_err(|_| {
                Fault::new(
                    -32012,
                    "Could not verify sign-in with this version of Claude Code",
                )
            })?;
        self.current().await?;
        Ok(result)
    }

    /// Ask Claude Code itself after user consent. A positive result describes
    /// this login only. The plan, organization and future access remain unknown.
    pub async fn check(&self) -> Result<bool, Fault> {
        let program = self.profile.scoped_program().await?;
        self.signed_in(&program).await
    }

    /// Launch only after explicit user approval. A started terminal does not
    /// establish a successful sign-in or a running session.
    pub async fn open(self, action: ClaudeAction) -> Result<(), Fault> {
        self.open_with_settings(action, ClaudeSettings::default())
            .await
    }

    /// Use the same reviewed session choices after rechecking the account,
    /// project, executable and login. No preferences are written to the profile.
    pub async fn open_with_settings(
        self,
        action: ClaudeAction,
        settings: ClaudeSettings,
    ) -> Result<(), Fault> {
        if action == ClaudeAction::SignIn && settings != ClaudeSettings::default() {
            return Err(policy::denied());
        }
        let program = self.profile.scoped_program().await?;
        if action == ClaudeAction::SignIn {
            if self.project.is_some() {
                return Err(policy::denied());
            }
            self.current().await?;
        } else if !self.signed_in(&program).await? {
            return Err(Fault::new(
                -32012,
                "Sign in with your Claude subscription first",
            ));
        }
        program
            .open_claude_with_settings(&self.profile.home, action, settings)
            .await
            .map_err(|_| {
                Fault::new(
                    -32012,
                    "Could not open Claude Code. Check the installation and terminal.",
                )
            })
    }
}

pub(super) struct Reservation {
    pub(super) base: PathBuf,
    pub(super) home: PathBuf,
    pub(super) account: Account,
    keep: AtomicBool,
}

impl Reservation {
    pub(super) fn new(data: &Path, provider: Harness) -> Result<Self, Fault> {
        let id = RequestKey::generate();
        let (base, home) = Account::paths(data, provider, id)?;
        let create = |path: &Path| {
            let dir = DataDir::create_new(path).map_err(|_| unsafe_home())?;
            let identity = directory_identity(path).map_err(|_| unsafe_home())?;
            dir.revalidate().map_err(|_| unsafe_home())?;
            Ok::<_, Fault>(identity)
        };
        let base_id = create(&base)?;
        let home_id = create(&home).inspect_err(|_| remove_empty(&base, base_id))?;
        let account = Account {
            id,
            base: base_id,
            home: home_id,
        };
        Ok(Self {
            base,
            home,
            account,
            keep: AtomicBool::new(false),
        })
    }

    pub(super) fn keep(&self) {
        self.keep.store(true, Ordering::Release);
    }
}

fn remove_empty(path: &Path, identity: [u64; 2]) {
    if directory_identity(path).ok() == Some(identity) {
        let _ = std::fs::remove_dir(path);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.keep.load(Ordering::Acquire) {
            remove_empty(&self.base, self.account.base);
            remove_empty(&self.home, self.account.home);
        }
    }
}
