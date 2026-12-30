use std::collections::{BTreeMap, BTreeSet, VecDeque};

use superquinch_core::sensitive;

use crate::{Error, Owner, Spec};

// Each task owns a bit in the external contention mask stored with a claim.
pub(super) const MAX_TASKS: usize = u32::BITS as usize;
pub(super) const MAX_ATTEMPTS: u8 = 5;
const MAX_EDGES_PER_NODE: usize = 8;
const MAX_DEPTH: u8 = 8;
const MAX_ANCESTORS: usize = 4;
const MAX_ELAPSED_MS: u64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Graph {
    pub owners: Vec<usize>,
    pub needs: Vec<Vec<usize>>,
    pub order: Vec<usize>,
}

fn identifier(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !sensitive(value)
}

fn authorities(owners: &[Owner]) -> Result<BTreeMap<&str, usize>, Error> {
    if owners.len() > MAX_TASKS {
        return Err(Error::Owner);
    }
    let mut resolved = BTreeMap::new();
    let mut lineage = BTreeMap::new();
    for (index, owner) in owners.iter().enumerate() {
        if !identifier(&owner.session)
            || resolved.insert(owner.session.as_str(), index).is_some()
            || owner.ancestors.len() > MAX_ANCESTORS
            || owner.workspace.trim().is_empty()
            || owner.workspace.len() > 256
            || owner.workspace.chars().any(char::is_control)
            || sensitive(&owner.workspace)
            || sensitive(&owner.profile.to_string())
        {
            return Err(Error::Owner);
        }
        // Shared ancestors must agree, even when they have no node of their own.
        for (depth, session) in owner.ancestors.iter().chain([&owner.session]).enumerate() {
            let path = (&owner.profile, &owner.ancestors[..depth]);
            if !identifier(session)
                || lineage
                    .insert(session, path)
                    .is_some_and(|known| known != path)
            {
                return Err(Error::Owner);
            }
        }
    }
    Ok(resolved)
}

impl Graph {
    pub(super) fn admit(spec: &Spec, owners: &[Owner]) -> Result<Self, Error> {
        let limits = spec.limits;
        let count = spec.tasks.len();
        if !(1..=MAX_TASKS).contains(&count)
            || !(1..=MAX_ELAPSED_MS).contains(&limits.elapsed_ms)
            || [limits.parallel, limits.per_profile, limits.per_workspace]
                .into_iter()
                .any(|cap| !(1..=8).contains(&cap))
        {
            return Err(Error::Limits);
        }
        let resolved = authorities(owners)?;
        let mut assignments = Vec::with_capacity(count);
        let mut labels = BTreeMap::new();
        for (i, task) in spec.tasks.iter().enumerate() {
            if !identifier(&task.label)
                || !identifier(&task.session)
                || sensitive(task.instruction.as_str())
                || labels.insert(task.label.as_str(), i).is_some()
            {
                return Err(Error::InvalidTask);
            }
            if !(1..=MAX_ATTEMPTS).contains(&task.max_attempts)
                || !(1..=3_600_000).contains(&task.timeout_ms)
                || !(1..=60_000).contains(&task.backoff_ms)
            {
                return Err(Error::Limits);
            }
            let owner = *resolved.get(task.session.as_str()).ok_or(Error::Owner)?;
            if !owners[owner].ceiling().fits(limits) {
                return Err(Error::Unbounded);
            }
            assignments.push(owner);
        }
        if assignments.iter().collect::<BTreeSet<_>>().len() != owners.len() {
            return Err(Error::Owner);
        }

        let mut children = vec![Vec::new(); count];
        let mut needs = vec![Vec::new(); count];
        for (i, task) in spec.tasks.iter().enumerate() {
            if task.depends_on.len() > MAX_EDGES_PER_NODE
                || task.include_results && task.depends_on.is_empty()
            {
                return Err(Error::Dependency);
            }
            for name in &task.depends_on {
                let &parent = labels.get(name.as_str()).ok_or(Error::Dependency)?;
                if needs[i].contains(&parent) || children[parent].len() == MAX_EDGES_PER_NODE {
                    return Err(Error::Dependency);
                }
                needs[i].push(parent);
                children[parent].push(i);
            }
        }

        // A topological pass rejects cycles without recursing on planner-controlled input.
        let mut remaining: Vec<_> = needs.iter().map(Vec::len).collect();
        let mut ready: VecDeque<_> = (0..count).filter(|&i| remaining[i] == 0).collect();
        let mut depth = vec![0; count];
        let mut order = Vec::with_capacity(count);
        while let Some(i) = ready.pop_front() {
            order.push(i);
            for &child in &children[i] {
                depth[child] = depth[child].max(depth[i] + 1);
                if depth[child] > MAX_DEPTH {
                    return Err(Error::Dependency);
                }
                remaining[child] -= 1;
                if remaining[child] == 0 {
                    ready.push_back(child);
                }
            }
        }
        if order.len() != count {
            return Err(Error::Cycle);
        }
        Ok(Self {
            owners: assignments,
            needs,
            order,
        })
    }
}
