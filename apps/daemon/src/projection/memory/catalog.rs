//! Durable metadata only. Bodies live in the revocable FTS store. Check
//! authorization before collecting candidate IDs, including every source of
//! a derived summary. No score depends on another partition's contents.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use superquinch_core::{ProfileId, sensitive};
use superquinch_protocol::{Budget, FactInfo, FactRef, Kind, Scope, SessionRef, Space, TaskRef};

use super::{Projection, denied, invalid};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Subject {
    pub(super) profile: ProfileId,
    pub(super) space: Space,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) info: FactInfo,
    pub(super) digest: [u8; 32],
    pub(super) grants: BTreeMap<SessionRef, u64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Attachment {
    pub(super) session: SessionRef,
    pub(super) facts: Vec<FactRef>,
    pub(super) budget: Budget,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Catalog {
    pub(super) subjects: BTreeMap<SessionRef, Subject>,
    pub(super) facts: BTreeMap<FactRef, Record>,
    pub(super) attachments: BTreeMap<TaskRef, Attachment>,
}

pub(super) fn space_valid(space: &Space) -> bool {
    (space.workspace.is_none() || space.project.is_some())
        && [&space.organization, &space.project, &space.workspace]
            .into_iter()
            .flatten()
            .all(|s| ProfileId::new(s.clone()).is_ok() && !sensitive(s))
}

pub(super) fn source_valid(source: &str) -> bool {
    !source.trim().is_empty()
        && source.len() <= 256
        && !source.chars().any(char::is_control)
        && !sensitive(source)
}

pub(super) fn distinct(facts: &[FactRef]) -> bool {
    (1..=16).contains(&facts.len()) && facts.iter().collect::<BTreeSet<_>>().len() == facts.len()
}

impl Catalog {
    pub(crate) fn ids(&self) -> Vec<String> {
        self.facts.keys().map(ToString::to_string).collect()
    }

    pub(in crate::projection) fn origins(
        &self,
    ) -> impl Iterator<Item = (FactRef, SessionRef, Option<TaskRef>)> {
        self.facts
            .iter()
            .map(|(&id, r)| (id, r.info.owner, r.info.task))
    }

    pub(crate) fn expiry(&self) -> Option<u64> {
        self.facts
            .values()
            .flat_map(|r| std::iter::once(r.info.expires_at).chain(r.grants.values().copied()))
            .min()
    }

    pub(super) fn scope_valid(&self, f: &FactInfo) -> bool {
        let Some(subject) = self.subjects.get(&f.owner) else {
            return false;
        };
        let space = &subject.space;
        if matches!(f.scope, Scope::Task | Scope::Temporary) != f.task.is_some() {
            return false;
        }
        match f.scope {
            Scope::Global => space.organization.is_none() && f.kind == Kind::Preference,
            Scope::Organization => space.organization.is_some(),
            Scope::Project => space.project.is_some(),
            Scope::Workspace => space.workspace.is_some(),
            Scope::Profile | Scope::Session | Scope::Task | Scope::Temporary => true,
        }
    }

    pub(super) fn shared_partition(&self, owner: SessionRef, reader: SessionRef) -> bool {
        self.subjects
            .get(&owner)
            .is_some_and(|s| Some(s) == self.subjects.get(&reader))
    }

    fn direct(&self, r: &Record, reader: SessionRef, task: Option<TaskRef>, now: u64) -> bool {
        let f = &r.info;
        let (Some(a), Some(b)) = (self.subjects.get(&f.owner), self.subjects.get(&reader)) else {
            return false;
        };
        if f.expires_at <= now
            || a.profile != b.profile
            || a.space.organization != b.space.organization
        {
            return false;
        }
        match f.scope {
            Scope::Global | Scope::Organization | Scope::Profile => true,
            Scope::Project => a.space.project == b.space.project,
            Scope::Workspace => a.space == b.space,
            Scope::Session | Scope::Task | Scope::Temporary => {
                if reader == f.owner {
                    return f.task.is_none() || f.task == task;
                }
                f.scope == Scope::Session
                    && a.space == b.space
                    && r.grants.get(&reader).is_some_and(|&at| at > now)
            }
        }
    }

    pub(super) fn sources_visible(
        &self,
        info: &FactInfo,
        reader: SessionRef,
        task: Option<TaskRef>,
        now: u64,
    ) -> bool {
        info.sources.iter().all(|id| {
            self.facts.get(id).is_some_and(|source| {
                source.info.sources.is_empty() && self.direct(source, reader, task, now)
            })
        })
    }

    pub(super) fn visible(
        &self,
        id: FactRef,
        reader: SessionRef,
        task: Option<TaskRef>,
        now: u64,
    ) -> bool {
        self.facts.get(&id).is_some_and(|r| {
            self.direct(r, reader, task, now) && self.sources_visible(&r.info, reader, task, now)
        })
    }

    pub(super) fn owner(
        &self,
        id: FactRef,
        session: SessionRef,
    ) -> Result<&Record, superquinch_protocol::Fault> {
        self.facts
            .get(&id)
            .filter(|r| r.info.owner == session)
            .ok_or_else(denied)
    }

    pub(crate) fn validate(&self, projection: &Projection) -> Result<()> {
        ensure!(self.facts.len() <= 256, "memory capacity exceeded");
        for (&session, subject) in &self.subjects {
            ensure!(
                projection.team_members(session).is_none()
                    && projection.profile(projection.session(session)?)? == subject.profile
                    && space_valid(&subject.space),
                "invalid memory subject"
            );
        }
        for (&id, r) in &self.facts {
            let f = &r.info;
            ensure!(
                id == f.id
                    && f.created_at < f.expires_at
                    && f.expires_at - f.created_at <= 31_536_000
                    && self.scope_valid(f)
                    && source_valid(&f.source),
                "invalid fact metadata"
            );
            projection.check_subject(f.owner, f.task)?;
            ensure!(
                r.grants.len() <= 16
                    && r.grants.iter().all(|(&reader, &end)| {
                        f.scope == Scope::Session
                            && self.shared_partition(f.owner, reader)
                            && reader != f.owner
                            && end <= f.expires_at
                    }),
                "invalid memory grant"
            );
            if !f.sources.is_empty() {
                ensure!(
                    f.kind == Kind::Summary
                        && distinct(&f.sources)
                        && f.sources
                            .iter()
                            .all(|id| self.facts.get(id).is_some_and(|s| s
                                .info
                                .sources
                                .is_empty()
                                && s.info.expires_at >= f.expires_at))
                        && self.sources_visible(f, f.owner, f.task, 0),
                    "invalid summary lineage"
                );
            }
        }
        for (&task, a) in &self.attachments {
            projection.check_subject(a.session, Some(task))?;
            ensure!(
                projection.pending_assignment(a.session, task) && distinct(&a.facts),
                "invalid context attachment"
            );
        }
        Ok(())
    }

    pub(super) fn select(
        &self,
        session: SessionRef,
        task: Option<TaskRef>,
        requested: Option<&[FactRef]>,
        now: u64,
    ) -> Result<Vec<String>, superquinch_protocol::Fault> {
        match requested {
            Some(ids) if !distinct(ids) => Err(invalid()),
            Some(ids) if ids.iter().any(|id| !self.visible(*id, session, task, now)) => {
                Err(denied())
            }
            Some(ids) => Ok(ids.iter().map(ToString::to_string).collect()),
            None => Ok(self
                .facts
                .keys()
                .filter(|&&id| self.visible(id, session, task, now))
                .map(ToString::to_string)
                .collect()),
        }
    }
}
