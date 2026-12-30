use super::{Event, FactRef, MemoryChange, Projection, Scope};

impl Projection {
    pub(super) fn erase(&mut self, id: FactRef, action: Event) {
        if let Some(r) = self.memory.facts.remove(&id) {
            self.note(r.info.owner, r.info.task, Some(id), action);
            self.memory_changes
                .push(MemoryChange::Delete { id: id.to_string() });
        }
    }

    /// Called by the deadline driver and at every commit. The same journal
    /// transaction that removes a reference erases the body and its FTS row.
    pub(crate) fn expire_memory(&mut self, now: u64) -> bool {
        let mut revoked = Vec::new();
        for (&id, r) in &mut self.memory.facts {
            let old = r.grants.len();
            r.grants.retain(|_, at| *at > now);
            if old != r.grants.len() {
                revoked.push((r.info.owner, id));
            }
        }
        let mut changed = !revoked.is_empty();
        for (owner, id) in revoked {
            self.note(owner, None, Some(id), Event::Revoked);
        }
        let expired: Vec<_> = self
            .memory
            .facts
            .iter()
            .filter_map(|(&id, r)| {
                let f = &r.info;
                (f.expires_at <= now
                    || (f.scope == Scope::Temporary
                        && !f
                            .task
                            .is_some_and(|task| self.pending_assignment(f.owner, task))))
                .then_some(id)
            })
            .collect();
        changed |= !expired.is_empty();
        for id in expired {
            self.erase(id, Event::Expired);
        }
        // Summaries are one level deep. Losing even one source, including
        // through an expiring grant, invalidates the entire derivative.
        let invalid: Vec<_> = self
            .memory
            .facts
            .iter()
            .filter_map(|(&id, r)| {
                let f = &r.info;
                (!self.memory.sources_visible(f, f.owner, f.task, now)).then_some(id)
            })
            .collect();
        changed |= !invalid.is_empty();
        for id in invalid {
            self.erase(id, Event::Invalidated);
        }
        // Keep a stale reference on a pending assignment so dispatch fails
        // closed. Only an explicit replacement or cancellation clears it.
        let cancelled: Vec<_> = self
            .memory
            .attachments
            .iter()
            .filter(|(task, a)| !self.pending_assignment(a.session, **task))
            .map(|(task, _)| *task)
            .collect();
        changed |= !cancelled.is_empty();
        for task in cancelled {
            self.memory.attachments.remove(&task);
        }
        changed
    }
}
