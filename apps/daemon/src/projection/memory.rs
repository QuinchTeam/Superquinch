//! Memory operations resolve an authenticated local session through the
//! existing projection. Only reviewed references can be attached to a task.
mod catalog;
mod retention;

use super::{Action, Projection, now_ms};
pub(super) use catalog::Catalog;
use catalog::{Attachment, Record, Subject, distinct, source_valid, space_valid};

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use superquinch_context::{Candidate, compact, pack, terms};
use superquinch_core::{Text, sensitive};
use superquinch_orchestrator::Turn;
use superquinch_protocol::{
    Call, Change, FactInfo, FactRef, Fault, Kind, MemoryAction as Event, Packet, Reply, Scope,
    SessionRef, TaskRef,
};
use superquinch_storage::{MemoryChange, Store};

fn denied() -> Fault {
    Fault::new(
        -32005,
        "Memory unavailable. Check subject, profile, scope, grant and lifetime",
    )
}
fn invalid() -> Fault {
    Fault::new(
        -32021,
        "Invalid memory input, source, retention or context budget",
    )
}
fn expiry(now: u64, ttl: u64, max: u64) -> Result<u64, Fault> {
    if !(1..=max).contains(&ttl) || now == 0 {
        return Err(invalid());
    }
    now.checked_add(ttl).ok_or_else(invalid)
}
fn hash(body: &str) -> [u8; 32] {
    Sha256::digest(body.as_bytes()).into()
}

impl Projection {
    /// Reconcile private bodies even when no client requests that scope.
    /// Never expose these unrestricted startup reads in an RPC result.
    pub(crate) async fn verify_bodies(&self, store: &Store, ids: &[String]) -> anyhow::Result<()> {
        let rows = store.memory_search(ids, &[]).await?;
        anyhow::ensure!(
            rows.len() == self.memory.facts.len()
                && self
                    .memory
                    .facts
                    .iter()
                    .zip(rows)
                    .all(|((fact, record), (id, body))| fact.to_string() == id
                        && record.digest == hash(&body)
                        && !sensitive(&body)
                        && Text::new(body).is_ok()),
            "inconsistent private memory"
        );
        Ok(())
    }

    fn check_subject(&self, session: SessionRef, task: Option<TaskRef>) -> Result<(), Fault> {
        if !self.memory.subjects.contains_key(&session) {
            return Err(denied());
        }
        if let Some(task) = task {
            let id = self.task(task).map_err(|_| denied())?;
            if self.sessions[&self.tasks[&id].owner] != session {
                return Err(denied());
            }
        }
        Ok(())
    }

    fn pending_assignment(&self, session: SessionRef, task: TaskRef) -> bool {
        self.model.sessions().iter().any(|s| {
            self.sessions[&s.id] == session
                && s.task.is_some_and(|id| self.tasks[&id].public == task)
        })
    }

    fn note(
        &mut self,
        session: SessionRef,
        task: Option<TaskRef>,
        fact: Option<FactRef>,
        action: Event,
    ) {
        self.metadata.push(Change::Memory {
            session,
            task,
            fact,
            action,
        });
    }

    pub(crate) async fn memory_read(&self, store: &Store, call: Call) -> Result<Reply, Fault> {
        let now = now_ms() / 1000;
        match call {
            Call::Memories {
                session,
                task,
                after,
                limit,
            } => {
                self.check_subject(session, task)?;
                if !(1..=32).contains(&limit) {
                    return Err(invalid());
                }
                let mut rows = self
                    .memory
                    .facts
                    .iter()
                    .filter(|(id, _)| {
                        after.is_none_or(|n| **id > n)
                            && self.memory.visible(**id, session, task, now)
                    })
                    .map(|(_, record)| record.info.clone());
                let facts: Vec<_> = rows.by_ref().take(limit as usize).collect();
                let next = rows.next().and_then(|_| facts.last().map(|f| f.id));
                Ok(Reply::Memories { facts, next })
            }
            Call::Recall {
                session,
                task,
                query,
                budget,
            } => {
                if sensitive(&query) {
                    return Err(denied());
                }
                let words = terms(&query).map_err(|_| invalid())?;
                let candidates = self.candidates(store, session, task, None, &words).await?;
                let packet = pack(candidates, &words, budget).map_err(|_| invalid())?;
                Ok(Reply::Recalled {
                    packet: Box::new(packet),
                })
            }
            _ => Err(Fault::invalid_params()),
        }
    }

    async fn candidates(
        &self,
        store: &Store,
        session: SessionRef,
        task: Option<TaskRef>,
        requested: Option<&[FactRef]>,
        words: &[String],
    ) -> Result<Vec<Candidate>, Fault> {
        self.check_subject(session, task)?;
        let ids = self
            .memory
            .select(session, task, requested, now_ms() / 1000)?;
        let rows = store
            .memory_search(&ids, words)
            .await
            .map_err(|_| Fault::internal())?;
        if requested.is_some() && rows.len() != ids.len() {
            return Err(denied());
        }
        let now = now_ms() / 1000;
        rows.into_iter()
            .map(|(id, body)| {
                let fact: FactRef = id.parse().map_err(|_| denied())?;
                if !ids.contains(&id) || !self.memory.visible(fact, session, task, now) {
                    return Err(denied());
                }
                let record = &self.memory.facts[&fact];
                if record.digest != hash(&body) || sensitive(&body) {
                    return Err(denied());
                }
                Ok(Candidate {
                    id,
                    body: Text::new(body).map_err(|_| denied())?,
                    kind: record.info.kind,
                    source: record.info.source.clone(),
                    created_at: record.info.created_at,
                })
            })
            .collect()
    }

    fn insert_fact(&mut self, info: FactInfo, body: Text) -> Result<(), Fault> {
        self.check_subject(info.owner, info.task)?;
        if !self.memory.scope_valid(&info)
            || !source_valid(&info.source)
            || sensitive(body.as_str())
        {
            return Err(denied());
        }
        if self.memory.facts.len() >= 256 {
            return Err(Fault::new(-32006, "Memory capacity reached"));
        }
        let fact = info.id;
        self.note(
            info.owner,
            info.task,
            Some(fact),
            if info.sources.is_empty() {
                Event::Added
            } else {
                Event::Compacted
            },
        );
        let digest = hash(body.as_str());
        self.memory.facts.insert(
            fact,
            Record {
                info,
                digest,
                grants: BTreeMap::new(),
            },
        );
        self.memory_changes.push(MemoryChange::Put {
            id: fact.to_string(),
            body: body.as_str().to_owned(),
        });
        Ok(())
    }

    pub(crate) async fn memory_change(
        &mut self,
        store: &Store,
        call: Call,
    ) -> Result<Action, Fault> {
        let now = now_ms() / 1000;
        let reply = match call {
            Call::MemoryBind { session, space, .. } => {
                if self.team_members(session).is_some() {
                    return Err(denied());
                }
                let profile = self.profile(self.session(session)?)?;
                if !space_valid(&space) || self.memory.subjects.contains_key(&session) {
                    return Err(denied());
                }
                self.memory.subjects.insert(
                    session,
                    Subject {
                        profile,
                        space: space.clone(),
                    },
                );
                self.note(session, None, None, Event::Bound);
                Reply::MemoryBound { session, space }
            }
            Call::Remember {
                session,
                task,
                scope,
                kind,
                source,
                body,
                ttl_secs,
                ..
            } => {
                if scope == Scope::Temporary
                    && !task.is_some_and(|t| self.pending_assignment(session, t))
                {
                    return Err(denied());
                }
                let expires_at = expiry(now, ttl_secs, 31_536_000)?;
                let fact = FactRef::generate();
                self.insert_fact(
                    FactInfo {
                        id: fact,
                        owner: session,
                        scope,
                        kind,
                        source,
                        task,
                        created_at: now,
                        expires_at,
                        sources: Vec::new(),
                    },
                    body,
                )?;
                Reply::Remembered { fact, expires_at }
            }
            Call::MemoryGrant {
                session,
                fact,
                to,
                ttl_secs,
                ..
            } => {
                let entry = self.memory.owner(fact, session)?;
                if session == to
                    || !self.memory.shared_partition(session, to)
                    || entry.info.scope != Scope::Session
                    || !self.memory.visible(fact, session, None, now)
                    || !self.memory.sources_visible(&entry.info, to, None, now)
                    || (entry.grants.len() >= 16 && !entry.grants.contains_key(&to))
                {
                    return Err(denied());
                }
                let expires_at = expiry(now, ttl_secs, 86400)?.min(entry.info.expires_at);
                self.memory
                    .facts
                    .get_mut(&fact)
                    .ok_or_else(denied)?
                    .grants
                    .insert(to, expires_at);
                self.note(session, None, Some(fact), Event::Granted);
                Reply::MemoryGranted {
                    fact,
                    to,
                    expires_at,
                }
            }
            Call::MemoryRevoke {
                session, fact, to, ..
            } => {
                if !self.memory.owner(fact, session)?.grants.contains_key(&to) {
                    return Err(denied());
                }
                self.memory
                    .facts
                    .get_mut(&fact)
                    .ok_or_else(denied)?
                    .grants
                    .remove(&to);
                self.note(session, None, Some(fact), Event::Revoked);
                Reply::MemoryRevoked { fact, to }
            }
            Call::Forget { session, fact, .. } => {
                self.memory.owner(fact, session)?;
                self.erase(fact, Event::Forgotten);
                Reply::Forgotten { fact }
            }
            Call::Reindex { .. } => {
                let facts = self.memory.facts.len();
                self.memory_changes.push(MemoryChange::Rebuild);
                self.metadata.push(Change::MemoryIndexRebuilt { facts });
                Reply::Reindexed { facts }
            }
            Call::Compact {
                session,
                task,
                facts,
                max_bytes,
                ttl_secs,
                ..
            } => {
                let items = self
                    .candidates(store, session, task, Some(&facts), &[])
                    .await?;
                if facts
                    .iter()
                    .any(|f| !self.memory.facts[f].info.sources.is_empty())
                {
                    return Err(denied());
                }
                let packet = compact(items, max_bytes as usize).map_err(|_| invalid())?;
                let sources = packet
                    .ids
                    .iter()
                    .map(|s| s.parse::<FactRef>().map_err(|_| invalid()))
                    .collect::<Result<Vec<_>, _>>()?;
                if !distinct(&sources) {
                    return Err(invalid());
                }
                let mut expires_at = expiry(now, ttl_secs, 31_536_000)?;
                for id in &sources {
                    expires_at = expires_at.min(self.memory.facts[id].info.expires_at);
                }
                let fact = FactRef::generate();
                let scope = if task.is_some() {
                    Scope::Task
                } else {
                    Scope::Session
                };
                self.insert_fact(
                    FactInfo {
                        id: fact,
                        owner: session,
                        scope,
                        kind: Kind::Summary,
                        task,
                        created_at: now,
                        source: "extractive-v1".to_string(),
                        expires_at,
                        sources: sources.clone(),
                    },
                    Text::new(packet.text).map_err(|_| invalid())?,
                )?;
                Reply::Compacted {
                    fact,
                    expires_at,
                    sources,
                }
            }
            Call::Attach {
                session,
                task,
                facts,
                budget,
                ..
            } => {
                if !self.pending_assignment(session, task) || self.execution(task).is_ok() {
                    return Err(denied());
                }
                let attachment = Attachment {
                    session,
                    facts: facts.clone(),
                    budget,
                };
                self.packet(store, task, &attachment, 0).await?;
                self.memory.attachments.insert(task, attachment);
                for &id in &facts {
                    self.note(session, Some(task), Some(id), Event::Attached);
                }
                Reply::Attached { task, facts }
            }
            _ => return Err(Fault::invalid_params()),
        };
        Ok(Action::Complete(reply))
    }

    async fn packet(
        &self,
        store: &Store,
        task: TaskRef,
        a: &Attachment,
        objective: u32,
    ) -> Result<Packet, Fault> {
        let items = self
            .candidates(store, a.session, Some(task), Some(&a.facts), &[])
            .await?;
        let mut budget = a.budget;
        // The caller can reserve extra room but cannot understate the
        // serialized assignment and leased messages observed at dispatch.
        budget.objective = budget.objective.max(objective);
        if budget.policy == 0 || budget.response == 0 {
            return Err(invalid());
        }
        let packet = pack(items, &[], budget).map_err(|_| invalid())?;
        if packet.omitted > 0 || packet.ids.len() != a.facts.len() {
            return Err(invalid());
        }
        Ok(packet)
    }

    pub(crate) async fn prepare_context(
        &mut self,
        store: &Store,
        turn: &Turn,
    ) -> Result<Option<Text>, Fault> {
        let task = self.tasks[&turn.task.id].public;
        let Some(a) = self.memory.attachments.remove(&task) else {
            return Ok(None);
        };
        if self.sessions[&turn.task.owner] != a.session {
            return Err(denied());
        }
        let bytes = crate::providers::prompt(turn)?.len() + 2;
        let packet = self
            .packet(store, task, &a, bytes.try_into().map_err(|_| invalid())?)
            .await?;
        for id in a.facts {
            self.note(a.session, Some(task), Some(id), Event::Selected);
        }
        Text::new(packet.text).map(Some).map_err(|_| invalid())
    }
}
