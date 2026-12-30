//! The coordinator owns live routing policy. Keep a durable, body-free audit
//! record for every copy, including deliveries no longer in an inbox.
use super::*;
use superquinch_core::{Text, sensitive};
use superquinch_protocol::{Delivery, Grant};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Envelope {
    pub(super) public: MessageRef,
    pub(super) from: SessionRef,
    pub(super) to: SessionRef,
    #[serde(default)]
    pub(super) correlation: Option<RequestKey>,
    #[serde(default)]
    expires_at: Option<u64>,
    #[serde(default)]
    pub(super) state: DeliveryState,
    #[serde(default)]
    pub(super) attempts: u16,
    #[serde(default)]
    pub(super) task: Option<TaskRef>,
}

fn expiry(now: u64, ttl: u64) -> Result<u64, Fault> {
    if !(1..=86_400).contains(&ttl) || now == 0 {
        return Err(Fault::invalid_params());
    }
    now.checked_add(ttl).ok_or_else(Fault::invalid_params)
}

impl Projection {
    pub(super) fn validate_envelopes(&self) -> Result<()> {
        let queued: BTreeSet<_> = self.model.queued_routes().map(|(id, _, _)| id).collect();
        for (&mid, m) in &self.messages {
            if m.state == DeliveryState::Unknown {
                ensure!(
                    m.correlation.is_none()
                        && m.expires_at.is_none()
                        && m.task.is_none()
                        && m.attempts == 0,
                    "invalid legacy delivery"
                );
                continue;
            }
            let lease = self.model.lease(mid);
            ensure!(
                !queued.contains(&mid) || self.model.queued_expiry(mid) == m.expires_at,
                "changed queued message deadline"
            );
            ensure!(
                queued.contains(&mid)
                    == matches!(m.state, DeliveryState::Queued | DeliveryState::Leased)
                    && lease.is_some() == (m.state == DeliveryState::Leased)
                    && lease.is_none_or(|t| self
                        .tasks
                        .get(&t)
                        .is_some_and(|a| Some(a.public) == m.task))
                    && m.task.is_some() == (m.attempts > 0)
                    && m.task.is_none_or(|task| self
                        .task(task)
                        .ok()
                        .is_some_and(|id| self.sessions[&self.tasks[&id].owner] == m.to))
                    && m.expires_at.is_some() == m.correlation.is_some(),
                "invalid delivery checkpoint"
            );
        }
        Ok(())
    }

    pub(crate) fn delivery(&self, id: MessageRef) -> Result<Reply, Fault> {
        let (&mid, m) = self
            .messages
            .iter()
            .find(|(_, m)| m.public == id)
            .ok_or_else(|| Fault::new(-32002, "Unknown message"))?;
        Ok(Reply::Delivery {
            delivery: Delivery {
                message: id,
                from: m.from,
                to: m.to,
                sequence: mid.into(),
                correlation: m.correlation,
                expires_at: m.expires_at,
                state: m.state,
                task: m.task,
                attempts: m.attempts,
            },
        })
    }

    pub(crate) fn grants(&self) -> Reply {
        Reply::Grants {
            grants: self
                .model
                .grants()
                .iter()
                .map(|g| Grant {
                    from: self.sessions[&g.from],
                    to: self.sessions[&g.to],
                    cross_profile: g.cross_profile,
                    expires_at: g.expires_at,
                })
                .collect(),
        }
    }

    pub(super) fn grant(
        &mut self,
        from: SessionRef,
        to: SessionRef,
        cross_profile: bool,
        now: u64,
        ttl: u64,
    ) -> Result<Reply, Fault> {
        self.require_regular(from)?;
        self.require_regular(to)?;
        let expires_at = expiry(now, ttl)?;
        self.model
            .grant(
                self.session(from)?,
                self.session(to)?,
                cross_profile,
                now,
                expires_at,
            )
            .map_err(domain)?;
        self.metadata.push(Change::RouteChanged {
            from,
            to,
            expires_at: Some(expires_at),
        });
        Ok(Reply::Granted {
            from,
            to,
            expires_at,
        })
    }

    pub(super) fn revoke(
        &mut self,
        from: SessionRef,
        to: SessionRef,
        now: u64,
    ) -> Result<Reply, Fault> {
        self.model
            .revoke(self.session(from)?, self.session(to)?, now)
            .map_err(domain)?;
        self.metadata.push(Change::RouteChanged {
            from,
            to,
            expires_at: None,
        });
        Ok(Reply::Revoked { from, to })
    }

    pub(super) fn expire_routes(&mut self, now: u64) -> bool {
        if self.model.next_expiry().is_none_or(|at| at > now) {
            return false;
        }
        for grant in self.model.grants().iter().filter(|g| g.expires_at <= now) {
            self.metadata.push(Change::RouteChanged {
                from: self.sessions[&grant.from],
                to: self.sessions[&grant.to],
                expires_at: None,
            });
        }
        self.model.expire(now);
        true
    }

    pub(super) fn broadcast(
        &mut self,
        key: RequestKey,
        from: SessionRef,
        to: &[SessionRef],
        body: Text,
        now: u64,
        ttl: u64,
    ) -> Result<Vec<MessageRef>, Fault> {
        self.require_regular(from)?;
        for id in to {
            self.require_regular(*id)?;
        }
        if sensitive(body.as_str()) {
            return Err(Fault::new(-32005, "Sensitive message blocked"));
        }
        let expires_at = expiry(now, ttl)?;
        let targets = to
            .iter()
            .map(|id| self.session(*id))
            .collect::<Result<Vec<_>, _>>()?;
        let ids = self
            .model
            .broadcast(self.session(from)?, &targets, body, now, expires_at)
            .map_err(domain)?;
        Ok(ids
            .into_iter()
            .zip(to)
            .map(|(id, &to)| {
                let public = MessageRef::generate();
                self.messages.insert(
                    id,
                    Envelope {
                        public,
                        from,
                        to,
                        correlation: Some(key),
                        expires_at: Some(expires_at),
                        state: DeliveryState::Queued,
                        attempts: 0,
                        task: None,
                    },
                );
                public
            })
            .collect())
    }

    pub(super) fn lease(&mut self, turn: &Turn, task: TaskRef) -> Result<(), Fault> {
        for offered in &turn.inbox {
            let m = self
                .messages
                .get_mut(&offered.id)
                .ok_or_else(Fault::internal)?;
            m.state = DeliveryState::Leased;
            m.task = Some(task);
            m.attempts = m.attempts.checked_add(1).ok_or_else(Fault::internal)?;
        }
        Ok(())
    }

    pub(super) fn mark(&mut self, id: MessageId, state: DeliveryState) -> Result<Envelope> {
        let m = self
            .messages
            .get_mut(&id)
            .ok_or_else(|| anyhow::anyhow!("missing envelope"))?;
        m.state = state;
        Ok(*m)
    }

    pub(super) fn release_unacknowledged(&mut self) {
        // A partial fake receipt or a failed preflight can return the unprocessed
        // suffix to the inbox. A disconnected provider has no such proof.
        let queued: BTreeSet<_> = self.model.queued_routes().map(|(id, _, _)| id).collect();
        for (&id, m) in &mut self.messages {
            if m.state == DeliveryState::Leased && self.model.lease(id).is_none() {
                m.state = if queued.contains(&id) {
                    DeliveryState::Queued
                } else {
                    DeliveryState::Unconfirmed
                };
            }
        }
    }
}
