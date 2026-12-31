//! Explicit desktop model lookups. Codex lists directly. Antigravity may
//! create and close an empty native session after confirmation. No prompts.

use std::time::Duration;

use serde_json::Value;
use superquinch_antigravity::models::Catalog as Antigravity;
use superquinch_codex::models::Catalog as Codex;
use superquinch_harness::Error;
pub use superquinch_harness::models::Model as ModelChoice;
use superquinch_harness::models::Step;
use superquinch_supervisor::{Authentication, LineProcess};

use super::*;

enum Catalog {
    Codex(Codex),
    Antigravity(Antigravity),
}

impl Catalog {
    fn start(provider: Harness, cwd: String) -> Result<(Self, Vec<String>, Value), Fault> {
        match provider {
            Harness::Codex => {
                Codex::start(cwd).map(|(state, args, init)| (Self::Codex(state), args, init))
            }
            Harness::Antigravity => Antigravity::start(cwd)
                .map(|(state, args, init)| (Self::Antigravity(state), args, init)),
            Harness::Claude => return Err(failed()),
        }
        .map_err(|_| failed())
    }

    fn step(&mut self, frame: Value) -> Result<Step, Error> {
        match self {
            Self::Codex(state) => state.step(frame),
            Self::Antigravity(state) => state.step(frame),
        }
    }
}

fn failed() -> Fault {
    Fault::new(
        -32012,
        "Could not load this model list. Check the account and provider settings, then try again.",
    )
}

fn display(model: ModelChoice) -> Result<ModelChoice, Fault> {
    if std::iter::once(&model.id)
        .chain(&model.efforts)
        .chain(&model.tiers)
        .chain(&model.default_effort)
        .any(|s| !superquinch_harness::valid_setting(s) || sensitive(s))
    {
        return Err(failed());
    }
    Ok(model)
}

/// A saved, pinned installation held across the service's registration
/// check. The chooser cannot supply a program, workspace, home or model source.
pub struct ModelCatalog {
    data: DataDir,
    profile: Profile,
    binding: Binding,
    _guard: store::PolicyGuard,
}

impl ModelCatalog {
    /// Capture private policy before asking the service to verify the binding.
    /// This performs file checks only. Call it on a blocking thread.
    pub fn prepare(data: &DataDir, name: &ProfileId, expected: Harness) -> Result<Self, Fault> {
        if expected == Harness::Claude {
            return Err(failed());
        }
        let guard = store::lock(data)?;
        let (config, _) = store::catalog(data)?;
        if !config
            .profiles
            .iter()
            .any(|p| &p.name == name && p.provider == expected && p.sha256.is_some())
        {
            return Err(Fault::new(
                -32012,
                "Choose a connected, verified account for this harness.",
            ));
        }
        let profile = Profile::load(data.path(), name)?;
        let binding = profile.binding()?;
        if binding.provider != expected {
            return Err(changed());
        }
        Ok(Self {
            data: data.clone(),
            profile,
            binding,
            _guard: guard,
        })
    }

    async fn current(&self) -> Result<(), Fault> {
        let data = self.data.clone();
        let name = self.profile.name.clone();
        let binding = self.binding.clone();
        tokio::task::spawn_blocking(move || {
            data.revalidate().map_err(|_| changed())?;
            if Profile::load(data.path(), &name)?.binding()? != binding {
                return Err(changed());
            }
            Ok(())
        })
        .await
        .map_err(|_| Fault::internal())?
    }

    /// List once, after the owner has verified the original registration.
    /// Authentication and pagination remain on this one supervised connection.
    pub async fn list(self) -> Result<Vec<ModelChoice>, Fault> {
        self.list_with_timeout(Duration::from_secs(12)).await
    }

    pub(super) async fn list_with_timeout(
        self,
        duration: Duration,
    ) -> Result<Vec<ModelChoice>, Fault> {
        self.current().await?;
        let program = self.profile.scoped_program().await?;
        policy::probe(self.binding.provider, &program).await?;
        self.current().await?;
        let cwd = program.workspace().to_str().ok_or_else(changed)?;
        let (catalog, args, init) = Catalog::start(self.binding.provider, cwd.to_owned())?;
        let mut process = program
            .launch(
                &args,
                &self.profile.environment(),
                Authentication::None,
                duration,
            )
            .await
            .map_err(|_| failed())?;
        let result = exchange(&mut process, catalog, init).await;
        match result {
            Ok(models) => {
                // Closing stdin and awaiting the supervisor also observes a
                // late nonzero exit, timeout or process-tree cleanup failure.
                process.finish().await.map_err(|_| failed())?;
                self.current().await?;
                self.profile.scoped_program().await?;
                Ok(models)
            }
            Err(error) => {
                if matches!(
                    process.terminate().await,
                    Err(superquinch_supervisor::Error::Cleanup)
                ) {
                    return Err(failed());
                }
                Err(error)
            }
        }
    }
}

async fn exchange(
    process: &mut LineProcess,
    mut catalog: Catalog,
    init: Value,
) -> Result<Vec<ModelChoice>, Fault> {
    let mut outgoing = vec![init];
    for _ in 0..64 {
        for message in outgoing {
            let bytes = serde_json::to_vec(&message).map_err(|_| failed())?;
            process.send(&bytes).await.map_err(|_| failed())?;
        }
        let bytes = process
            .recv()
            .await
            .map_err(|_| failed())?
            .ok_or_else(failed)?;
        if bytes.len() > 256 * 1024 {
            return Err(failed());
        }
        let frame = superquinch_protocol::strict_json(&bytes).map_err(|_| failed())?;
        outgoing = match catalog.step(frame) {
            Ok(Step::Send(requests)) => requests,
            Ok(Step::Complete(rows)) => return rows.into_iter().map(display).collect(),
            Err(Error::Authentication) => {
                return Err(Fault::new(
                    -32012,
                    "Sign in with the selected harness before loading models.",
                ));
            }
            Err(_) => return Err(failed()),
        };
    }
    Err(failed())
}
