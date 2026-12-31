//! The user's private policy is the only source of launch authority. IPC callers
//! can select a label, never a path, command, environment, or authentication token.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use superquinch_core::ProfileId;
use superquinch_ipc::{DataDir, directory_identity};
use superquinch_protocol::{Fault, Harness, Reply, RequestKey};
use superquinch_supervisor::Program;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub(super) profiles: Vec<Profile>,
}

/// Private landing and sign-in directories belong to the installation, never
/// to an individual project. Keep the identity of each approved directory.
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Account {
    pub(super) id: RequestKey,
    pub(super) base: [u64; 2],
    pub(super) home: [u64; 2],
}

impl Account {
    pub(super) fn paths(
        data: &Path,
        provider: Harness,
        id: RequestKey,
    ) -> Result<(PathBuf, PathBuf), Fault> {
        let parent = data.parent().ok_or_else(denied)?;
        Ok((
            parent.join(format!("superquinch-base-{id}")),
            parent.join(format!("superquinch-{}-{id}", provider.name())),
        ))
    }

    fn verify(&self, data: &Path, profile: &Profile) -> Result<(), Fault> {
        let (base, home) = Self::paths(data, profile.provider, self.id)?;
        if directory(&profile.workspace)? != directory(&base)?
            || directory(&profile.home)? != directory(&home)?
            || profile.claude_key_file.is_some()
            || profile.approvals
            || directory_identity(&base).ok() != Some(self.base)
            || directory_identity(&home).ok() != Some(self.home)
            || base.ancestors().any(|dir| !absent(&dir.join(".git")))
        {
            return Err(denied());
        }
        DataDir::existing(&base).map_err(|_| denied())?;
        Ok(())
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub(super) name: ProfileId,
    pub(super) provider: Harness,
    pub(super) binary: PathBuf,
    pub(super) workspace: PathBuf,
    pub(super) home: PathBuf,
    pub(super) trusted: bool,
    #[serde(default)]
    pub(super) approvals: bool,
    pub(super) sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) claude_key_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) account: Option<Account>,
    #[serde(skip)]
    pub(super) scratch: bool,
    #[serde(skip)]
    pub(super) excluded: Vec<PathBuf>,
}

/// The only permanent record of provider configuration. No filesystem paths,
/// account details, config contents or credentials enter the durable projection.
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) provider: Harness,
    pub(super) policy: [u8; 32],
}

impl Binding {
    /// Only an explicitly non-interactive, non-mutating provider contract
    /// can overlap other chat turns without a worktree.
    pub(super) fn can_share_workspace(&self, approvals: bool) -> bool {
        !approvals && matches!(self.provider, Harness::Codex | Harness::Claude)
    }
}

pub(super) fn denied() -> Fault {
    Fault::new(
        -32012,
        "Provider policy missing, unsafe or changed. Check the private providers.json, workspace and profile home",
    )
}

pub(super) fn unknown() -> Fault {
    Fault::new(-32007, "Provider or capability unavailable")
}

fn key_denied() -> Fault {
    Fault::new(
        -32012,
        "Choose a private anthropic-api-key.txt in its own owner-only folder outside workspaces, repositories, profiles and daemon state",
    )
}

pub(super) fn disjoint(a: &Path, b: &Path) -> bool {
    !a.starts_with(b) && !b.starts_with(a)
}

pub(super) fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path),Err(e) if e.kind()==io::ErrorKind::NotFound)
}

// A placeholder .claude directory has no project instructions to load. Check
// only for emptiness and only inside the explicitly selected project.
fn empty_directory(path: &Path) -> bool {
    let Ok(id) = directory_identity(path) else {
        return false;
    };
    fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
        && directory_identity(path).ok() == Some(id)
}

pub(super) fn directory(path: &Path) -> Result<PathBuf, Fault> {
    if !path.is_absolute()
        || !path.is_dir()
        || path.as_os_str().len() > 2048
        || path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
        || path
            .ancestors()
            .any(|p| fs::symlink_metadata(p).map_or(true, |m| m.is_symlink()))
    {
        return Err(denied());
    }
    path.canonicalize().map_err(|_| denied())
}

impl Config {
    /// Validate the whole catalog before publishing it or selecting any entry.
    pub(super) fn exclusions(&self, data: &Path) -> Result<Vec<PathBuf>, Fault> {
        let mut providers = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut homes = Vec::new();
        let mut roots = Vec::new();
        let state = directory(data)?;
        let mut direct = 0;
        for profile in &self.profiles {
            if let Some(account) = &profile.account {
                account.verify(data, profile)?;
            }
            if profile.direct_claude() {
                direct += 1;
                if direct > 8 {
                    return Err(Fault::new(
                        -32012,
                        "At most eight separate Claude Code accounts can be saved",
                    ));
                }
            }
            if superquinch_core::sensitive(&profile.name.to_string()) {
                return Err(denied());
            }
            if !names.insert(profile.name.clone())
                || (!profile.direct_claude() && !providers.insert(profile.provider))
            {
                return Err(Fault::new(
                    -32012,
                    "Use one distinct label and home per real provider. Multiple accounts require separate OS identities",
                ));
            }
            let home = directory(&profile.home)?;
            let workspace = directory(&profile.workspace)?;
            if !disjoint(&state, &home)
                || !disjoint(&state, &workspace)
                || homes.iter().any(|other: &PathBuf| !disjoint(&home, other))
                || home.ancestors().any(|p| !absent(&p.join(".git")))
                || !profile.binary.is_absolute()
                || !profile.trusted
                || profile.sha256.as_ref().is_some_and(|s| {
                    s.len() != 64
                        || !s
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
            {
                return Err(denied());
            }
            DataDir::existing(&profile.home).map_err(|_| denied())?;
            homes.push(home);
            roots.push(workspace);
        }
        if roots
            .iter()
            .any(|root| homes.iter().any(|home| !disjoint(root, home)))
        {
            return Err(denied());
        }
        let mut excluded: Vec<_> = roots.into_iter().chain(homes).chain([state]).collect();
        for profile in &self.profiles {
            if let Some(path) = &profile.claude_key_file {
                let parent = directory(path.parent().ok_or_else(denied)?)?;
                if profile.provider != Harness::Claude
                    || excluded.iter().any(|p| !disjoint(&parent, p))
                {
                    return Err(key_denied());
                }
                excluded.push(parent);
            }
        }
        Ok(excluded)
    }
}

impl Profile {
    /// These accounts are only opened in the provider's own interactive client.
    /// They can never enter the service's noninteractive API adapter.
    pub(super) fn direct_claude(&self) -> bool {
        self.account.is_some() && self.provider == Harness::Claude
    }

    fn catalog(data: &Path) -> Result<(Vec<Self>, Vec<PathBuf>), Fault> {
        let bytes = DataDir::open(data)
            .and_then(|dir| dir.read_policy("providers.json"))
            .map_err(|_| denied())?;
        let config: Config = serde_json::from_slice(&bytes).map_err(|_| denied())?;
        let excluded = config.exclusions(data)?;
        Ok((config.profiles, excluded))
    }

    pub(super) fn tool_exclusions(data: &Path, checkout: &Path) -> Result<Vec<PathBuf>, Fault> {
        if absent(&data.join("providers.json")) {
            return Ok(Vec::new());
        }
        let (profiles, excluded) = Self::catalog(data)?;
        let checkout = directory(checkout)?;
        for p in profiles {
            if !disjoint(&checkout, &directory(&p.home)?)
                || p.account.is_some() && !disjoint(&checkout, &directory(&p.workspace)?)
            {
                return Err(Fault::new(
                    -32012,
                    "Choose a project separate from all private accounts and their starting folders.",
                ));
            }
            if let Some(private) = p.claude_key_file.as_deref().and_then(Path::parent)
                && !disjoint(&checkout, &directory(private)?)
            {
                return Err(Fault::new(
                    -32012,
                    "Choose a project separate from private key storage.",
                ));
            }
        }
        Ok(excluded)
    }

    /// Read eligibility off the owner loop. For monitoring and scheduling
    /// hints only. Launch and grant still check fresh policy.
    pub(super) fn monitor_bindings(
        data: &Path,
    ) -> std::collections::BTreeMap<ProfileId, (Binding, bool)> {
        let Ok((profiles, excluded)) = Self::catalog(data) else {
            return Default::default();
        };
        profiles
            .into_iter()
            .filter(|p| !p.direct_claude())
            .filter_map(|mut profile| {
                profile.excluded = excluded.clone();
                profile.check_settings().ok()?;
                let binding = profile.binding().ok()?;
                Some((profile.name, (binding, profile.approvals)))
            })
            .collect()
    }

    pub(super) fn load(data: &Path, label: &ProfileId) -> Result<Self, Fault> {
        let profile = Self::configured(data, label)?;
        if profile.direct_claude() {
            return Err(Fault::new(
                -32012,
                "Open this account directly in Claude Code",
            ));
        }
        Ok(profile)
    }

    pub(super) fn configured(data: &Path, label: &ProfileId) -> Result<Self, Fault> {
        let (profiles, excluded) = Self::catalog(data)?;
        let mut profile = profiles
            .into_iter()
            .find(|p| &p.name == label)
            .ok_or_else(denied)?;
        profile.excluded = excluded;
        profile.check_settings()?;
        Ok(profile)
    }

    /// A chat grant is a separate authorization from a Git worktree. The
    /// operator may explicitly select a legacy profile's original checkout.
    pub(super) fn in_chat(mut self, data: &Path, path: PathBuf) -> Result<Self, Fault> {
        let state = directory(data)?;
        if directory(&path)? != path || !disjoint(&path, &state) {
            return Err(denied());
        }
        self.excluded = Self::tool_exclusions(data, &path)?;
        self.scratch = path.parent() == state.parent()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("superquinch-chat-"))
                .is_some_and(|id| {
                    id.parse::<RequestKey>()
                        .is_ok_and(|key| key.to_string() == id)
                });
        if self.scratch {
            DataDir::existing(&path).map_err(|_| denied())?;
            if path.ancestors().any(|dir| !absent(&dir.join(".git"))) {
                return Err(denied());
            }
        }
        self.excluded.push(path.clone());
        self.workspace = path;
        self.check_settings()?;
        Ok(self)
    }

    pub(super) fn scoped(mut self, path: PathBuf) -> Result<Self, Fault> {
        if directory(&path)? != path || self.excluded.iter().any(|root| !disjoint(root, &path)) {
            return Err(denied());
        }
        self.excluded.push(path.clone());
        self.workspace = path;
        self.check_settings()?;
        Ok(self)
    }

    pub(super) async fn scoped_program(&self) -> Result<Program, Fault> {
        let current = self.clone();
        let program = tokio::task::spawn_blocking(move || {
            Program::check_harness(&current.binary, &current.workspace, &current.excluded)
        })
        .await
        .map_err(|_| denied())?
        .map_err(|_| denied())?;
        if self.sha256.as_ref() != Some(&hex(&program.sha256())) {
            return Err(denied());
        }
        Ok(program)
    }

    /// Validate only the explicitly chosen file handle. No provider sign-in
    /// cache, credential directory or secret content is examined here.
    pub(super) fn open_key_file(&self) -> Result<Option<fs::File>, Fault> {
        let Some(path) = &self.claude_key_file else {
            return Ok(None);
        };
        let parent = path.parent().ok_or_else(key_denied)?;
        if self.provider != Harness::Claude
            || path.file_name() != Some("anthropic-api-key.txt".as_ref())
            || !disjoint(parent, &self.workspace)
            || !disjoint(parent, &self.home)
            || parent.ancestors().any(|p| !absent(&p.join(".git")))
        {
            return Err(key_denied());
        }
        let file = DataDir::existing(parent)
            .and_then(|dir| dir.open_private("anthropic-api-key.txt"))
            .map_err(|_| key_denied())?;
        Ok(Some(file))
    }

    fn check_project_settings(&self) -> Result<(), Fault> {
        // Use a fixed message for each blocked entry. Never send paths or
        // settings contents to the caller, even on a dangling link.
        let rules: &[(&str, &str)] = match self.provider {
            Harness::Codex => &[
                (
                    ".codex",
                    "Codex requires a trusted project without automatic .codex settings.",
                ),
                (
                    ".agents",
                    "Codex requires a trusted project without automatic .agents settings.",
                ),
            ],
            Harness::Claude => &[
                (
                    ".claude",
                    "Claude Code requires a trusted project without automatic .claude settings.",
                ),
                (
                    ".mcp.json",
                    "Claude Code requires a trusted project without automatic .mcp.json settings.",
                ),
            ],
            Harness::Antigravity => &[
                (
                    ".agents",
                    "Antigravity requires a trusted project without automatic .agents settings.",
                ),
                (
                    ".gemini",
                    "Antigravity requires a trusted project without automatic .gemini settings.",
                ),
                (
                    ".antigravity",
                    "Antigravity requires a trusted project without automatic .antigravity settings.",
                ),
            ],
        };
        // Private chat directories and the account landing directory live
        // outside Git checkouts. Their parent is often the user's own HOME.
        // The provider gets its dedicated HOME, never the desktop user's.
        let private = self.scratch
            || self
                .account
                .as_ref()
                .is_some_and(|a| directory_identity(&self.workspace).ok() == Some(a.base));
        for dir in self.workspace.ancestors() {
            for &(name, message) in rules {
                let path = dir.join(name);
                if absent(&path)
                    || (self.direct_claude()
                        && !private
                        && dir == self.workspace
                        && name == ".claude"
                        && empty_directory(&path))
                {
                    continue;
                }
                return Err(Fault::new(-32012, message));
            }
            if private || !absent(&dir.join(".git")) {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn check_settings(&self) -> Result<(), Fault> {
        self.open_key_file()?;
        self.check_project_settings()?;
        if self.direct_claude() {
            // The standalone CLI owns its private account settings.
            return Ok(());
        }
        let home: &[&str] = match self.provider {
            Harness::Codex => &["config.toml", "hooks.json", ".codex", ".agents"],
            Harness::Claude => &["settings.json", "settings.local.json", ".claude"],
            Harness::Antigravity => &[
                ".gemini/config/hooks.json",
                ".gemini/config/mcp_config.json",
                ".gemini/config/permissions.json",
                ".gemini/config/plugins",
                ".gemini/antigravity-cli/settings.json",
                ".agents",
            ],
        };
        if self.provider == Harness::Antigravity
            && [".gemini", ".gemini/config", ".gemini/antigravity-cli"]
                .iter()
                .any(|path| {
                    let dir = self.home.join(path);
                    !absent(&dir) && directory(&dir).is_err()
                })
        {
            return Err(denied());
        }
        if home.iter().any(|name| !absent(&self.home.join(name))) {
            return Err(Fault::new(
                -32012,
                "Automatic home settings are not permitted in this profile. Choose a clean, dedicated home",
            ));
        }
        Ok(())
    }

    pub(super) fn binding(&self) -> Result<Binding, Fault> {
        let file = self.open_key_file()?;
        self.bound(file.as_ref())
    }

    /// Bind the selected file's identity, never its contents. Check the same
    /// handle that the supervisor will read after program preflight.
    pub(super) fn authentication(
        &self,
        binding: &Binding,
    ) -> Result<superquinch_supervisor::Authentication, Fault> {
        use superquinch_supervisor::Authentication;
        if self.direct_claude() {
            return Err(denied());
        }
        let Some(file) = self.open_key_file()? else {
            return Ok(if self.provider == Harness::Claude {
                Authentication::ClaudeEnvironment
            } else {
                Authentication::None
            });
        };
        if &self.bound(Some(&file))? != binding {
            return Err(key_denied());
        }
        Ok(Authentication::ClaudeFile(file))
    }

    fn bound(&self, file: Option<&fs::File>) -> Result<Binding, Fault> {
        if self.sha256.is_none() {
            return Err(Fault::new(
                -32012,
                "Discover the trusted executable and pin sha256 before registration",
            ));
        }
        let mut hash = Sha256::new();
        hash.update(
            serde_json::to_vec(&(
                self,
                superquinch_ipc::directory_identity(&self.workspace).map_err(|_| denied())?,
                superquinch_ipc::directory_identity(&self.home).map_err(|_| denied())?,
            ))
            .map_err(|_| denied())?,
        );
        if let Some(file) = file {
            for id in superquinch_ipc::file_identity(file).map_err(|_| key_denied())? {
                hash.update(id.to_le_bytes());
            }
        }
        Ok(Binding {
            provider: self.provider,
            policy: hash.finalize().into(),
        })
    }

    pub(super) fn environment(&self) -> Vec<(&'static str, &Path)> {
        let mut paths = vec![("HOME", self.home.as_path())];
        #[cfg(windows)]
        paths.extend([
            ("USERPROFILE", self.home.as_path()),
            ("LOCALAPPDATA", self.home.as_path()),
            ("APPDATA", self.home.as_path()),
        ]);
        match self.provider {
            Harness::Codex => paths.push(("CODEX_HOME", &self.home)),
            Harness::Claude => paths.push(("CLAUDE_CONFIG_DIR", &self.home)),
            Harness::Antigravity => (),
        }
        paths
    }

    pub(super) async fn authorize(
        data: PathBuf,
        label: &ProfileId,
        name: &str,
    ) -> Result<Binding, Fault> {
        let profile = Self::load(&data, label)?;
        if profile.provider.name() != name {
            return Err(denied());
        }
        let binding = profile.binding()?;
        Self::check(data, label.clone(), Some(binding.clone())).await?;
        Ok(binding)
    }

    /// Pin before running a version command on an already bound profile.
    pub(super) async fn check(
        data: PathBuf,
        label: ProfileId,
        expected: Option<Binding>,
    ) -> Result<(Self, Program, Reply), Fault> {
        let (profile, program) = tokio::task::spawn_blocking(move || {
            let profile = Self::load(&data, &label)?;
            if let Some(binding) = expected && binding != profile.binding()? {
                return Err(denied());
            }
            let program = Program::check_harness(&profile.binary, &profile.workspace, &profile.excluded)
                .map_err(|_| Fault::new(-32012,
                    "Missing or unsafe executable or workspace. Use a trusted absolute path outside repository control"))?;
            Ok((profile, program))
        }).await.map_err(|_| Fault::internal())??;
        let sha256 = hex(&program.sha256());
        if profile.sha256.as_ref().is_some_and(|p| p != &sha256) {
            return Err(Fault::new(
                -32012,
                "Executable digest differs from the trusted pin. Recheck the installation",
            ));
        }
        let version = probe(profile.provider, &program).await?;
        let reply = Reply::Discovered {
            profile: profile.name.clone(),
            provider: profile.provider,
            version,
            sha256,
            pinned: profile.sha256.is_some(),
        };
        Ok((profile, program, reply))
    }
}

pub(super) fn version(provider: Harness) -> (&'static str, &'static str) {
    match provider {
        Harness::Codex => ("codex-cli 0.169.0", "0.169.0"),
        Harness::Claude => ("2.1.353 (Claude Code)", "2.1.353"),
        Harness::Antigravity => ("1.6.4", "1.6.4"),
    }
}

pub(super) async fn probe(provider: Harness, program: &Program) -> Result<String, Fault> {
    let (expected, version) = version(provider);
    let line = program
        .probe()
        .await
        .map_err(|_| Fault::new(-32013, "Provider version probe failed"))?;
    if line != expected {
        return Err(Fault::new(
            -32013,
            "Unexpected provider version. Check the qualified version matrix",
        ));
    }
    Ok(version.to_owned())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}
