//! Rebuild each post fingerprint from its text, profiles and original
//! recipients. Queue authority is deliberately absent from a checkpoint.
use super::*;
use anyhow::Context;

impl Projection {
    pub(in crate::projection) fn chat_entry(
        &self,
        lead: SessionRef,
        offset: u16,
    ) -> Result<&ChatPost> {
        self.chats
            .rooms
            .get(&lead)
            .and_then(|posts| posts.get(usize::from(offset)))
            .context("missing chat entry")
    }

    pub(in crate::projection) fn chat_request(
        &self,
        key: RequestKey,
        lead: SessionRef,
        post: &ChatPost,
    ) -> Result<Call> {
        let targets = post
            .deliveries
            .iter()
            .map(|d| {
                Ok(if d.spawned {
                    let profile = self.profile(self.session(d.session)?)?;
                    if post.text.is_some() && d.state == ChatState::Added {
                        ChatTarget::Join { profile }
                    } else {
                        ChatTarget::Spawn { profile }
                    }
                } else {
                    ChatTarget::Member { session: d.session }
                })
            })
            .collect::<Result<_>>()?;
        Ok(Call::ChatPost {
            step: post.step.clone(),
            key,
            lead: (post.offset != 0).then_some(lead),
            targets,
            text: post.text.clone(),
            title: post.title.clone(),
            scope: self
                .chats
                .scopes
                .get(&lead)
                .copied()
                .filter(|_| post.offset == 0),
        })
    }
}

#[derive(Default)]
pub(in crate::projection) struct Replay {
    offsets: BTreeMap<SessionRef, u16>,
    tasks: BTreeMap<SessionRef, VecDeque<(SessionRef, u16, TaskRef)>>,
    dispatch: Option<(SessionRef, TaskRef)>,
    withdrawals: BTreeSet<(SessionRef, u16, SessionRef)>,
}

impl Replay {
    pub(in crate::projection) fn posted(
        &mut self,
        lead: SessionRef,
        post: &ChatPost,
    ) -> Result<()> {
        let next = self.offsets.entry(lead).or_default();
        ensure!(post.offset == *next, "out-of-order chat entry");
        *next += 1;
        for delivery in &post.deliveries {
            match delivery.state {
                ChatState::Dispatched { task } => self
                    .tasks
                    .entry(delivery.session)
                    .or_default()
                    .push_back((lead, post.offset, task)),
                ChatState::Withdrawn => {
                    self.withdrawals
                        .insert((lead, post.offset, delivery.session));
                }
                _ => (),
            }
        }
        Ok(())
    }

    pub(in crate::projection) fn withdraw(
        &mut self,
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
    ) -> Result<()> {
        ensure!(
            self.withdrawals.remove(&(lead, offset, session)),
            "unknown chat withdrawal"
        );
        Ok(())
    }

    // The owner writes the dispatch before the matching assignment in one
    // commit. Bind even a single task among several otherwise unsent posts.
    pub(in crate::projection) fn dispatched(
        &mut self,
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
        task: TaskRef,
    ) -> Result<()> {
        ensure!(
            self.dispatch.is_none()
                && self.tasks.get_mut(&session).and_then(VecDeque::pop_front)
                    == Some((lead, offset, task)),
            "unexpected chat dispatch"
        );
        self.dispatch = Some((session, task));
        Ok(())
    }

    pub(in crate::projection) fn assigned(
        &mut self,
        session: SessionRef,
        task: TaskRef,
    ) -> Result<()> {
        ensure!(
            self.dispatch.take() == Some((session, task)),
            "missing chat dispatch"
        );
        Ok(())
    }

    pub(in crate::projection) fn check(&self, state: &Projection) -> Result<()> {
        ensure!(
            self.withdrawals.is_empty()
                && self.dispatch.is_none()
                && self.tasks.values().all(VecDeque::is_empty)
                && state.chats.rooms.iter().all(
                    |(lead, posts)| self.offsets.get(lead).copied() == Some(posts.len() as u16)
                ),
            "incomplete chat history"
        );
        Ok(())
    }
}
