//! An editor can select a named team. Only the local owner supplies the
//! recipients, instructions and spending policy. Keep unrelated threads and
//! worktree leases usable when the owner edits this separate inventory.
use super::*;
use sha2::{Digest, Sha256};
use superquinch_ipc::DataDir;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    teams: Vec<Definition>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::projection::editor) struct Definition {
    repository: ProfileId,
    name: ProfileId,
    pub(super) roles: Vec<Role>,
    pub(super) parallel: u8,
    pub(super) elapsed_ms: u64,
    allow_unmetered: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Role {
    pub(super) label: ProfileId,
    pub(super) profile: ProfileId,
    pub(super) brief: Text,
}

impl Definition {
    fn valid(&self) -> bool {
        let mut labels = BTreeSet::new();
        (2..=4).contains(&self.roles.len())
            && (1..=self.roles.len()).contains(&usize::from(self.parallel))
            && (1..=300_000).contains(&self.elapsed_ms)
            && !sensitive(&self.repository.to_string())
            && !sensitive(&self.name.to_string())
            && self.roles.iter().all(|role| {
                labels.insert(&role.label)
                    && !sensitive(&role.label.to_string())
                    && !sensitive(&role.profile.to_string())
                    && role.brief.as_str().len() <= 512
                    && !sensitive(role.brief.as_str())
            })
    }

    fn load(data: &Path, scope: &EditorScope) -> Result<Option<Self>, Fault> {
        let Some(name) = &scope.team else {
            return Ok(None);
        };
        let bytes = DataDir::existing(data)
            .and_then(|d| d.read_policy("teams.json"))
            .map_err(|_| denied())?;
        // Struct deserialization also accepts positional arrays. Require a
        // named recipient and named spending decision at each boundary.
        let value = superquinch_protocol::strict_json(&bytes).map_err(|_| denied())?;
        let teams = value
            .get("teams")
            .and_then(|v| v.as_array())
            .ok_or_else(denied)?;
        for team in teams {
            let roles = team
                .get("roles")
                .and_then(|v| v.as_array())
                .ok_or_else(denied)?;
            if !roles.iter().all(|role| role.is_object()) {
                return Err(denied());
            }
        }
        let inventory: Inventory = serde_json::from_value(value).map_err(|_| denied())?;
        let mut names = BTreeSet::new();
        if inventory.teams.len() > 16
            || inventory
                .teams
                .iter()
                .any(|t| !t.valid() || !names.insert((&t.repository, &t.name)))
        {
            return Err(denied());
        }
        let matched = inventory
            .teams
            .into_iter()
            .find(|t| &t.name == name && t.repository == scope.repository)
            .filter(|t| t.roles[0].profile == scope.profile)
            .ok_or_else(denied)?;
        Ok(Some(matched))
    }
}

pub(in crate::projection::editor) struct Selection {
    pub(in crate::projection::editor) workspace: Policy,
    pub(in crate::projection::editor) digest: [u8; 32],
    pub(in crate::projection::editor) team: Option<Definition>,
}

impl Selection {
    pub(in crate::projection::editor) fn load(
        data: &Path,
        scope: &EditorScope,
    ) -> Result<Self, Fault> {
        let workspace = Policy::load(data, &scope.repository).map_err(|_| denied())?;
        let mut digest = workspace.digest().map_err(|_| denied())?;
        let team = Definition::load(data, scope)?;
        if let Some(definition) = &team {
            let encoded = serde_json::to_vec(definition).map_err(|_| denied())?;
            digest = Sha256::new()
                .chain_update(digest)
                .chain_update(encoded)
                .finalize()
                .into();
        }
        Ok(Self {
            workspace,
            digest,
            team,
        })
    }

    pub(in crate::projection::editor) fn profiles<'a>(
        &'a self,
        scope: &'a EditorScope,
    ) -> Vec<&'a ProfileId> {
        match &self.team {
            Some(t) => t.roles.iter().map(|role| &role.profile).collect(),
            None => vec![&scope.profile],
        }
    }

    pub(in crate::projection::editor) fn authorize(
        &self,
        data: &Path,
        label: &ProfileId,
        binding: Option<&Binding>,
    ) -> Result<(), Fault> {
        if !self.workspace.profiles.contains(label) {
            return Err(denied());
        }
        if let Some(binding) = binding {
            let profile = crate::policy::Profile::load(data, label)?;
            if profile.workspace != self.workspace.root
                || &profile.binding()? != binding
                || self
                    .team
                    .as_ref()
                    .is_some_and(|t| !t.allow_unmetered || profile.approvals)
            {
                return Err(denied());
            }
        }
        Ok(())
    }
}
