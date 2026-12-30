//! Operator-owned selection of roots, eligible profiles and immutable checks.
use super::*;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use superquinch_ipc::{DataDir, directory_identity};
use superquinch_verification::Check;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    repositories: Vec<Policy>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::projection) struct Policy {
    pub(in crate::projection) name: ProfileId,
    pub(in crate::projection) root: PathBuf,
    pub(in crate::projection) managed_root: PathBuf,
    pub(in crate::projection) profiles: Vec<ProfileId>,
    trusted: bool,
    pub(super) checks: Vec<Check>,
    pub(super) max_corrections: u8,
    pub(super) elapsed_ms: u64,
    #[serde(skip)]
    pub(in crate::projection) excluded: Vec<PathBuf>,
}

fn disjoint(a: &Path, b: &Path) -> bool {
    !a.starts_with(b) && !b.starts_with(a)
}

/// A desktop folder is never a substitute for a checkout lease. Keep this
/// check read-only, including when no repository policy has been installed.
pub(crate) fn check_chat_folder(dir: &DataDir, path: &Path) -> Result<(), Fault> {
    const NAME: &str = "workspaces.json";
    let input = match dir.read_policy(NAME) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return dir.validate_file(NAME).map_err(|_| denied());
        }
        Err(_) => return Err(denied()),
    };
    let config: Config = serde_json::from_slice(&input).map_err(|_| denied())?;
    for repo in config.repositories {
        let managed = crate::policy::directory(&repo.managed_root)?;
        if !crate::policy::disjoint(path, &managed) {
            return Err(denied());
        }
    }
    Ok(())
}

impl Policy {
    pub(in crate::projection) fn load(data: &Path, name: &ProfileId) -> Result<Self, Fault> {
        let input = DataDir::open(data)
            .and_then(|d| d.read_policy("workspaces.json"))
            .map_err(|_| denied())?;
        let config: Config = serde_json::from_slice(&input).map_err(|_| denied())?;
        if config.repositories.is_empty() || config.repositories.len() > 16 {
            return Err(denied());
        }
        let mut roots: Vec<PathBuf> = vec![data.to_owned()];
        let mut names = BTreeSet::new();
        let mut result = None;
        for policy in config.repositories {
            if !policy.trusted
                || !names.insert(policy.name.clone())
                || policy.profiles.is_empty()
                || policy.profiles.len() > 16
                || policy.profiles.iter().collect::<BTreeSet<_>>().len() != policy.profiles.len()
                || policy.max_corrections > 8
                || !(1..=86_400_000).contains(&policy.elapsed_ms)
                || policy.checks.len() > 8
            {
                return Err(denied());
            }
            for path in [&policy.root, &policy.managed_root] {
                if !path.is_absolute()
                    || path.to_str().is_none_or(|s| {
                        s.len() > 512 || s.chars().any(char::is_control) || sensitive(s)
                    })
                    || !roots.iter().all(|r| disjoint(r, path))
                    || path.canonicalize().as_ref().ok() != Some(path)
                    || directory_identity(path).is_err()
                {
                    return Err(denied());
                }
                roots.push(path.clone());
            }
            DataDir::open(&policy.managed_root).map_err(|_| denied())?;
            let mut names = BTreeSet::new();
            for check in &policy.checks {
                if !names.insert(check.name.clone()) || check.digest().is_err() {
                    return Err(denied());
                }
            }
            if &policy.name == name {
                result = Some(policy);
            }
        }
        let mut selected = result.ok_or_else(unknown)?;
        selected.excluded = roots;
        Ok(selected)
    }

    pub(in crate::projection) fn digest(&self) -> Result<[u8; 32], Fault> {
        let source = directory_identity(&self.root).map_err(|_| denied())?;
        let managed = directory_identity(&self.managed_root).map_err(|_| denied())?;
        let bytes = serde_json::to_vec(&(self, source, managed)).map_err(|_| denied())?;
        Ok(Sha256::digest(bytes).into())
    }

    pub(super) fn check(&self, name: &str) -> Result<&Check, Fault> {
        self.checks
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(denied)
    }
}

/// A provider may enter only the recorded checkout. Every session keeps that
/// mapping until retirement. No path comes from a prompt or tool request.
#[derive(Clone)]
pub(crate) struct Scope {
    data: PathBuf,
    name: ProfileId,
    policy: [u8; 32],
    tree: Workspace,
}

impl Scope {
    pub(super) fn new(data: &Path, lease: &Lease) -> Option<Self> {
        Some(Self {
            data: data.to_owned(),
            name: lease.repository.clone(),
            policy: lease.policy,
            tree: lease.tree.clone()?,
        })
    }
    fn current(&self) -> Result<Policy, Fault> {
        let policy = Policy::load(&self.data, &self.name)?;
        if policy.digest()? != self.policy {
            return Err(denied());
        }
        Ok(policy)
    }

    pub(crate) async fn resolve(&self, original: &Path) -> Result<PathBuf, Fault> {
        let policy = self.current()?;
        if policy.root != original {
            return Err(denied());
        }
        let repo = git::Repository::open(original, &policy.managed_root)
            .await
            .map_err(git_error)?;
        let path = repo.path(&self.tree).await.map_err(git_error)?;
        let report = repo.inspect(&self.tree).await.map_err(git_error)?;
        if report.locked || !report.outside_claims.is_empty() {
            return Err(conflict());
        }
        Ok(path)
    }

    pub(crate) fn check_path(&self, original: &Path, actual: &Path) -> Result<(), Fault> {
        let policy = self.current()?;
        if policy.root == original
            && policy.managed_root.join(&self.tree.reservation.name) == actual
        {
            return Ok(());
        }
        Err(denied())
    }
}
