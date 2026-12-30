//! Short-lived, single-use challenges. Authority comes from authenticated local IPC.
//! Provider events cannot subscribe, grant access, choose credentials or modify policy.
use std::{collections::BTreeMap, time::Duration};

use serde_json::Value;
use sha2::{Digest, Sha256};
use superquinch_protocol::{Challenge, Fault, Outcome, Reply, RequestKey, SessionRef, TaskRef};
use tokio::{sync::oneshot, time::Instant};

use crate::{
    policy::{self, Profile},
    turns::{ReplyTx, Target},
};

pub(super) const TTL: Duration = Duration::from_secs(30);

pub(super) struct Review {
    pub(super) challenge: Challenge,
    pub(super) answer: oneshot::Sender<bool>,
    expires: Instant,
    binding: Option<policy::Binding>,
}

impl Review {
    pub(super) fn tool(challenge: Challenge, answer: oneshot::Sender<bool>) -> Self {
        Self {
            challenge,
            answer,
            expires: Instant::now() + TTL,
            binding: None,
        }
    }

    pub(super) fn new(
        session: SessionRef,
        task: TaskRef,
        attempt: RequestKey,
        profile: &Profile,
        tool: String,
        arguments: Value,
        answer: oneshot::Sender<bool>,
    ) -> Result<Self, Fault> {
        let id = RequestKey::generate();
        let workspace = profile
            .workspace
            .to_str()
            .ok_or_else(policy::denied)?
            .to_owned();
        // Serde's ordered JSON maps yield a canonical object order. The digest is
        // a scope check. The private endpoint authenticates the OS principal.
        let binding = profile.binding()?;
        let scope = serde_json::to_vec(&(
            id,
            attempt,
            session,
            task,
            &profile.name,
            &workspace,
            &binding,
            &tool,
            &arguments,
        ))
        .map_err(|_| policy::denied())?;
        if scope.len() > 8192
            || superquinch_core::sensitive(&String::from_utf8_lossy(&scope))
            || tool.is_empty()
            || tool.len() > 128
            || tool.chars().any(char::is_control)
        {
            return Err(policy::denied());
        }
        let digest = policy::hex(&Sha256::digest(scope));
        Ok(Self {
            challenge: Challenge {
                id,
                session,
                task,
                profile: profile.name.clone(),
                workspace,
                tool,
                arguments,
                digest,
            },
            answer,
            expires: Instant::now() + TTL,
            binding: Some(binding),
        })
    }
}

#[derive(Default)]
pub(super) struct Desk {
    listeners: BTreeMap<SessionRef, (Option<RequestKey>, ReplyTx)>,
    reviews: BTreeMap<SessionRef, Review>,
}

impl Desk {
    pub(super) fn idle(&self) -> bool {
        self.listeners.keys().all(|&id| !self.listening(id))
            && self.reviews.keys().all(|&id| !self.pending(id))
    }

    pub(super) fn listening(&self, session: SessionRef) -> bool {
        self.listeners
            .get(&session)
            .is_some_and(|(_, l)| !l.is_closed())
    }
    pub(super) fn registration(&self, session: SessionRef) -> Option<RequestKey> {
        self.listeners
            .get(&session)
            .and_then(|(id, listener)| id.filter(|_| !listener.is_closed()))
    }
    pub(super) fn pending(&self, session: SessionRef) -> bool {
        self.remaining_ms(session).is_some()
    }
    pub(super) fn remaining_ms(&self, session: SessionRef) -> Option<u32> {
        let review = self.reviews.get(&session)?;
        let remaining = review.expires.saturating_duration_since(Instant::now());
        (!review.answer.is_closed() && !remaining.is_zero())
            .then(|| remaining.as_millis().max(1) as u32)
    }
    pub(super) fn listen(
        &mut self,
        session: SessionRef,
        registration: Option<RequestKey>,
        reply: ReplyTx,
    ) {
        self.listeners
            .retain(|_, (_, listener)| !listener.is_closed());
        if self.listeners.len() >= 8 || self.listeners.contains_key(&session) {
            let _ = reply.send(Outcome::Error(Fault::new(
                -32009,
                "Approval listener already present or listener limit reached",
            )));
        } else {
            self.listeners.insert(session, (registration, reply));
        }
    }

    pub(super) fn request(&mut self, review: Review) {
        let session = review.challenge.session;
        if Instant::now() < review.expires
            && !review.answer.is_closed()
            && let Some((_, listener)) = self.listeners.remove(&session)
            && listener
                .send(Outcome::Result(Reply::Approval {
                    challenge: Box::new(review.challenge.clone()),
                }))
                .is_ok()
        {
            self.reviews.insert(session, review);
        } else {
            let _ = review.answer.send(false);
        }
    }

    pub(super) fn decide(
        &mut self,
        target: Option<&Target>,
        session: SessionRef,
        task: TaskRef,
        id: RequestKey,
        digest: &str,
        allow: bool,
    ) -> Result<Reply, Fault> {
        let review = self.reviews.get(&session).ok_or_else(stale)?;
        let scope = &review.challenge;
        if scope.id != id
            || scope.digest != digest
            || scope.task != task
            || scope.session != session
            || target.is_some() != review.binding.is_some()
            || target.is_some_and(|t| scope.profile != t.profile)
            || Instant::now() >= review.expires
            || review.answer.is_closed()
        {
            return Err(stale());
        }
        if allow && let Some(target) = target {
            target.authorize_input(
                std::path::Path::new(&scope.workspace),
                review.binding.as_ref().ok_or_else(stale)?,
            )?;
        }
        let review = self.reviews.remove(&session).ok_or_else(stale)?;
        if Instant::now() >= review.expires {
            return Err(stale());
        }
        review.answer.send(allow).map_err(|_| stale())?;
        Ok(Reply::Decided { session, id, allow })
    }

    pub(super) fn clear(&mut self, session: SessionRef) {
        if let Some((_, listener)) = self.listeners.remove(&session) {
            let _ = listener.send(Outcome::Error(stale()));
        }
        if let Some(review) = self.reviews.remove(&session) {
            let _ = review.answer.send(false);
        }
    }
}

fn stale() -> Fault {
    Fault::new(
        -32015,
        "Approval expired, cancelled, already used or outside this scope",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn stale_session_policy_or_expiry_cannot_authorize_a_command() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let profile: Profile = serde_json::from_value(json!({
            "name":"isolated","provider":"codex","workspace":work.path().canonicalize().unwrap(),"binary":"program",
            "home":home.path().canonicalize().unwrap(),"trusted":true,"approvals":true,"sha256":"a".repeat(64)
        }))
        .unwrap();
        let session = SessionRef::generate();
        let task = TaskRef::generate();
        let target = Target {
            profile: profile.name.clone(),
            data: std::path::PathBuf::new(),
            binding: profile.binding().unwrap(),
            resume: None,
            checkout: None,
            chat: None,
            editor: None,
        };
        let mut desk = Desk::default();
        let (answer, mut rx) = oneshot::channel();
        let review = Review::new(
            session,
            task,
            RequestKey::generate(),
            &profile,
            "run".into(),
            json!({"command":"example"}),
            answer,
        )
        .unwrap();
        let Challenge { id, digest, .. } = review.challenge.clone();
        desk.reviews.insert(session, review);
        assert!(
            desk.decide(
                Some(&target),
                SessionRef::generate(),
                task,
                id,
                &digest,
                true
            )
            .is_err()
        );
        assert!(
            desk.decide(
                Some(&target),
                session,
                TaskRef::generate(),
                id,
                &digest,
                true
            )
            .is_err()
        );
        let mut other = target.clone();
        other.profile = superquinch_core::ProfileId::new("other").unwrap();
        assert!(
            desk.decide(Some(&other), session, task, id, &digest, true)
                .is_err()
        );
        assert!(
            desk.decide(Some(&target), session, task, id, &digest, true)
                .is_err()
        );
        desk.reviews.get_mut(&session).unwrap().expires = Instant::now();
        assert_eq!(
            desk.decide(Some(&target), session, task, id, &digest, true)
                .unwrap_err()
                .code,
            -32015
        );
        assert!(rx.try_recv().is_err());
        desk.clear(session);
        assert!(!rx.await.unwrap());
    }
}

#[cfg(test)]
mod capacity {
    use super::*;
    #[test]
    fn listeners_leave_capacity_for_work_and_release_closed_slots() {
        let mut desk = Desk::default();
        let mut waiting = Vec::new();
        for _ in 0..8 {
            let (tx, rx) = oneshot::channel();
            desk.listen(SessionRef::generate(), None, tx);
            waiting.push(rx);
        }
        let (tx, mut rx) = oneshot::channel();
        let session = SessionRef::generate();
        desk.listen(session, None, tx);
        assert!(matches!(
            rx.try_recv(),
            Ok(Outcome::Error(Fault { code: -32009, .. }))
        ));
        waiting.pop();
        let (tx, _rx) = oneshot::channel();
        desk.listen(session, None, tx);
        assert!(desk.listening(session));
    }
}
