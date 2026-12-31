//! Explicit local profile setup for the trusted desktop host. These operations
//! are deliberately absent from daemon RPC. Never deserialize an approval from
//! a web view. Retain the original review and show it before calling connect.

mod accounts;
mod login;
mod models;
pub mod project;
mod store;

pub use accounts::NativeClaude;
pub use login::LoginPrompt;
pub use models::{ModelCatalog, ModelChoice};

#[cfg(test)]
mod tests;

use std::{
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use serde::Serialize;
use superquinch_core::{ProfileId, sensitive};
use superquinch_ipc::{DataDir, directory_identity};
use superquinch_protocol::{Fault, Harness, RequestKey};
use superquinch_supervisor::Program;

use crate::policy::{self, Account, Binding, Config, Profile};
use accounts::Reservation;

/// A previously approved entry. Absence of a digest requires pinning before use.
#[derive(Clone, Serialize)]
pub struct Configured {
    /// Store-local label.
    pub name: ProfileId,
    /// Compiled adapter.
    pub provider: Harness,
    /// Owned by the native Claude Code client, outside automated chat routing.
    pub direct: bool,
    /// Path supplied by the owner.
    pub binary: PathBuf,
    /// Authorized working directory.
    #[serde(skip)]
    pub workspace: PathBuf,
    /// Dedicated profile directory.
    #[serde(skip)]
    pub home: PathBuf,
    /// Whether the policy allows requesting interactive tool decisions.
    pub approvals: bool,
    /// Existing executable pin, if present.
    pub sha256: Option<String>,
    /// Explicit operator-selected Claude API key file, never its contents.
    #[serde(skip)]
    pub claude_key_file: Option<PathBuf>,
}

/// Read only bounded owner-private configuration. No installation is opened
/// or started and no account state is read. Run on a blocking thread.
pub fn configured(data: &Path) -> Result<Vec<Configured>, Fault> {
    let dir = match DataDir::existing(data) {
        Ok(dir) => dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(store::unsafe_policy()),
    };
    let (config, _) = store::catalog(&dir)?;
    Ok(config
        .profiles
        .into_iter()
        .map(|profile| Configured {
            direct: profile.direct_claude(),
            name: profile.name,
            provider: profile.provider,
            binary: profile.binary,
            workspace: profile.workspace,
            home: profile.home,
            approvals: profile.approvals,
            sha256: profile.sha256,
            claude_key_file: profile.claude_key_file,
        })
        .collect())
}

/// The immutable values a person must review before authorizing a probe.
#[derive(Clone, Serialize)]
pub struct ReviewDetails {
    /// Store-local label.
    pub name: ProfileId,
    /// Compiled adapter.
    pub provider: Harness,
    /// Configured program, possibly a supported launcher link on Unix.
    pub binary: PathBuf,
    /// Resolved program or script.
    pub resolved_binary: PathBuf,
    /// Authorized working directory.
    #[serde(skip)]
    pub workspace: PathBuf,
    /// Exact profile directory to create or reuse.
    #[serde(skip)]
    pub home: PathBuf,
    /// Whether this is a new, private home.
    #[serde(skip)]
    pub create_home: bool,
    /// Whether this label and provider already occur in the private policy.
    pub existing: bool,
    /// Existing approval setting, always false for newly proposed entries.
    pub approvals: bool,
    /// Digest covering the program and any recognized interpreter.
    pub sha256: String,
    /// Sole supported version, checked only after approval.
    pub expected_version: String,
    /// Optional private key file selected exclusively for Claude's bare mode.
    #[serde(skip)]
    pub claude_key_file: Option<PathBuf>,
}

/// Retain this object in native code. Only the presentation fields serialize.
#[derive(Clone, Serialize)]
pub struct Review {
    #[serde(flatten)]
    details: ReviewDetails,
    #[serde(skip)]
    proof: Arc<Proof>,
}

impl Deref for Review {
    type Target = ReviewDetails;

    fn deref(&self) -> &Self::Target {
        &self.details
    }
}

struct Proof {
    data: DataDir,
    source: Option<Vec<u8>>,
    workspace: [u64; 2],
    home: Option<[u64; 2]>,
    key_file: Option<[u64; 2]>,
    program: Program,
    connected: OnceLock<Binding>,
    account: Option<Account>,
    reservation: Option<Reservation>,
}

/// Evidence of a pinned, version-checked private configuration. Registration
/// and provider sign-in are separate operations.
#[derive(Clone, Serialize)]
pub struct Connected {
    /// Store-local label.
    pub name: ProfileId,
    /// Compiled adapter.
    pub provider: Harness,
    /// Confirmed compatible version.
    pub version: String,
    /// Confirmed program digest.
    pub sha256: String,
}

fn unsafe_home() -> Fault {
    Fault::new(
        -32012,
        "Cannot verify private account storage. Check permissions and keep the service data outside repositories",
    )
}

fn changed() -> Fault {
    Fault::new(
        -32012,
        "The installation, directories or policy changed. Review the connection again",
    )
}

fn executable(error: superquinch_supervisor::Error) -> Fault {
    if error == superquinch_supervisor::Error::SharedInstallation {
        return Fault::new(
            -32012,
            "Superquinch can’t verify who can change this installation folder. Choose a native executable in a private folder or a trusted system installation",
        );
    }
    Fault::new(
        -32012,
        "Choose a trusted, executable installation outside repositories, workspaces and profile directories",
    )
}

fn key_identity(profile: &Profile) -> Result<Option<[u64; 2]>, Fault> {
    // Keep only the validated file identity. Only the authorized turn launcher
    // can read the key. Retaining the handle would block Windows file updates.
    profile
        .open_key_file()?
        .as_ref()
        .map(superquinch_ipc::file_identity)
        .transpose()
        .map_err(|_| changed())
}

fn visible(path: &Path) -> Result<(), Fault> {
    if !path.is_absolute()
        || path.to_str().is_none_or(|text| {
            text.len() > 2048
                || sensitive(text)
                || text.chars().any(|c| {
                    c.is_control()
                        || matches!(c,
                '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
                '\u{2060}'..='\u{206f}' | '\u{feff}')
                })
        })
    {
        return Err(Fault::new(
            -32012,
            "Choose a readable absolute path without hidden characters or sensitive values",
        ));
    }
    Ok(())
}

fn dedicated(home: &Path) -> Result<(), Fault> {
    // Compare paths only. Do not open ambient profile files or settings.
    let personal = [
        std::env::home_dir(),
        std::env::var_os("USERPROFILE").map(PathBuf::from),
    ];
    let mut reserved = ["CODEX_HOME", "CLAUDE_CONFIG_DIR"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from);
    if personal
        .into_iter()
        .flatten()
        .any(|dir| dir.starts_with(home))
        || reserved.any(|dir| !policy::disjoint(home, &dir))
        || home.components().any(|part| {
            matches!(
                part.as_os_str().to_str(),
                Some(".codex" | ".claude" | ".gemini" | ".antigravity")
            )
        })
    {
        return Err(unsafe_home());
    }
    Ok(())
}

/// Prepare an exact, non-executing review on a blocking thread. Passing no home
/// reuses an existing approved profile or proposes a fresh sibling of the store.
/// An explicit home must already be a private, dedicated directory.
pub fn review(
    data: &Path,
    name: ProfileId,
    provider: Harness,
    binary: PathBuf,
    workspace: PathBuf,
    home: Option<PathBuf>,
    claude_key_file: Option<PathBuf>,
) -> Result<Review, Fault> {
    prepare(
        data,
        name,
        provider,
        binary,
        Some(Legacy {
            workspace,
            home,
            claude_key_file,
        }),
    )
}

/// Review a desktop account without selecting a project, providing credentials,
/// or opening any provider's own files.
pub fn review_account(
    data: &Path,
    name: ProfileId,
    provider: Harness,
    binary: PathBuf,
) -> Result<Review, Fault> {
    prepare(data, name, provider, binary, None)
}

struct Legacy {
    workspace: PathBuf,
    home: Option<PathBuf>,
    claude_key_file: Option<PathBuf>,
}

fn prepare(
    data: &Path,
    name: ProfileId,
    provider: Harness,
    binary: PathBuf,
    legacy: Option<Legacy>,
) -> Result<Review, Fault> {
    if sensitive(&name.to_string()) {
        return Err(Fault::new(-32012, "Choose a non-sensitive profile label"));
    }
    visible(&binary)?;
    let data = DataDir::existing(data).map_err(|_| store::unsafe_policy())?;
    let (mut config, source) = store::catalog(&data)?;
    let desktop = legacy.is_none();
    let direct = desktop && provider == Harness::Claude;
    let prior = config
        .profiles
        .iter()
        .find(|p| p.name == name || (!direct && !p.direct_claude() && p.provider == provider));
    let existing = prior.is_some();
    let mut reservation = None;
    let Legacy {
        workspace,
        home,
        claude_key_file,
    } = match (legacy, prior) {
        (Some(explicit), _) => explicit,
        (None, Some(old)) => Legacy {
            workspace: old.workspace.clone(),
            home: Some(old.home.clone()),
            claude_key_file: None,
        },
        (None, None) => {
            let dirs = Reservation::new(data.path(), provider)?;
            let settings = Legacy {
                workspace: dirs.base.clone(),
                home: Some(dirs.home.clone()),
                claude_key_file: None,
            };
            reservation = Some(dirs);
            settings
        }
    };
    visible(&workspace)?;
    if let Some(path) = &claude_key_file {
        if provider != Harness::Claude {
            return Err(Fault::new(
                -32012,
                "Only Claude Code can use a private API key file",
            ));
        }
        visible(path)?;
    }
    let create_home = !existing && home.is_none();
    let profile = if let Some(prior) = prior {
        if prior.direct_claude() != direct
            || prior.provider != provider
            || prior.name != name
            || prior.binary != binary
            || prior.workspace != workspace
            || home.as_ref().is_some_and(|h| h != &prior.home)
            || claude_key_file.is_some() && claude_key_file != prior.claude_key_file
        {
            return Err(Fault::new(
                -32012,
                "A profile already uses this name or provider. Select its existing configuration",
            ));
        }
        prior.clone()
    } else {
        let home = match home {
            Some(home) => home,
            None => data.path().parent().ok_or_else(unsafe_home)?.join(format!(
                "superquinch-{}-{}",
                provider.name(),
                RequestKey::generate()
            )),
        };
        Profile {
            name,
            provider,
            binary,
            workspace,
            home,
            approvals: false,
            trusted: true,
            sha256: None,
            claude_key_file,
            account: reservation.as_ref().map(|r| r.account.clone()),
            scratch: false,
            excluded: Vec::new(),
        }
    };
    visible(&profile.home)?;
    dedicated(&profile.home)?;
    let workspace = directory_identity(&profile.workspace).map_err(|_| {
        Fault::new(
            -32012,
            "Choose an existing local workspace without directory links",
        )
    })?;
    let home = if create_home {
        if !policy::absent(&profile.home) {
            return Err(changed());
        }
        None
    } else {
        DataDir::existing(&profile.home).map_err(|_| unsafe_home())?;
        if !existing {
            config.profiles.push(profile.clone());
        }
        Some(directory_identity(&profile.home).map_err(|_| unsafe_home())?)
    };
    let mut excluded = config.exclusions(data.path())?;
    if create_home {
        // The home does not exist yet. Check every boundary now, then run the
        // complete catalog validation again after exclusive directory creation.
        let workspace = policy::directory(&profile.workspace)?;
        if !policy::disjoint(&workspace, &policy::directory(data.path())?)
            || config
                .profiles
                .iter()
                .any(|p| !policy::disjoint(&workspace, &p.home))
            || !policy::disjoint(&workspace, &profile.home)
            || excluded.iter().any(|p| !policy::disjoint(p, &profile.home))
        {
            return Err(unsafe_home());
        }
        excluded.push(workspace);
        if let Some(path) = &profile.claude_key_file {
            let parent = policy::directory(path.parent().ok_or_else(policy::denied)?)?;
            if excluded.iter().any(|p| !policy::disjoint(p, &parent)) {
                return Err(Fault::new(
                    -32012,
                    "Use a private API key directory outside the store, workspaces and provider homes",
                ));
            }
            excluded.push(parent);
        }
    }
    profile.check_settings()?;
    let key_file = key_identity(&profile)?;
    let program = Program::check_harness(&profile.binary, &profile.workspace, &excluded)
        .map_err(executable)?;
    visible(program.binary())?;
    let sha256 = policy::hex(&program.sha256());
    if profile.sha256.as_ref().is_some_and(|pin| pin != &sha256) {
        return Err(Fault::new(
            -32012,
            "Executable digest differs from the approved pin. Restore the trusted installation",
        ));
    }
    Ok(Review {
        details: ReviewDetails {
            name: profile.name,
            provider,
            binary: profile.binary,
            resolved_binary: program.binary().to_owned(),
            workspace: profile.workspace,
            home: profile.home,
            create_home,
            existing,
            approvals: profile.approvals,
            sha256,
            expected_version: policy::version(provider).1.to_owned(),
            claude_key_file: profile.claude_key_file,
        },
        proof: Arc::new(Proof {
            data,
            source,
            workspace,
            home,
            key_file,
            program,
            connected: OnceLock::new(),
            account: profile.account,
            reservation,
        }),
    })
}
