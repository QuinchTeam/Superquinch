use serde::{Deserialize, Serialize};

use crate::{Error, Evidence, Feedback, digest};

/// Only a fresh, passing check can return Passed. Correct authorizes at most
/// one further proposal. The owner must still enforce task and spend policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Correct,
    Passed,
    Repeated,
    Exhausted,
    Expired,
}

/// Per-check, per-owner correction state. Reuse across successive revisions.
/// Recheck authority, repository ownership and the approval at every call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Corrections {
    policy: String,
    max_corrections: u8,
    deadline_ms: u64,
    seen: Vec<String>,
    closed: bool,
}

impl Corrections {
    /// The deadline is absolute. Zero corrections allows verification alone.
    pub fn new(policy: &str, max_corrections: u8, deadline_ms: u64) -> Result<Self, Error> {
        let state = Self {
            policy: policy.into(),
            max_corrections,
            deadline_ms,
            seen: Vec::new(),
            closed: false,
        };
        state.validate()?;
        Ok(state)
    }

    /// Validate persisted bounds and fingerprints before processing new work.
    pub fn validate(&self) -> Result<(), Error> {
        if !digest(&self.policy) {
            return Err(Error::Policy);
        }
        if self.max_corrections > 8
            || self.deadline_ms == 0
            || self.seen.len() > usize::from(self.max_corrections)
            || self
                .seen
                .iter()
                .enumerate()
                .any(|(i, key)| !digest(key) || self.seen[..i].contains(key))
        {
            return Err(Error::Budget);
        }
        Ok(())
    }

    pub fn remaining(&self) -> u8 {
        if self.closed || self.validate().is_err() {
            return 0;
        }
        self.max_corrections.saturating_sub(self.seen.len() as u8)
    }

    /// Apply evidence produced by the host. Never deserialize it from a client.
    pub fn review(
        &mut self,
        evidence: &Evidence,
        current_policy: &str,
        current_revision: &str,
        now_ms: u64,
    ) -> Result<Decision, Error> {
        self.authorize(current_policy)?;
        evidence.validate(current_policy, current_revision)?;
        Ok(self.decide(
            evidence.finding.as_ref().map(|f| f.fingerprint.as_str()),
            now_ms,
        ))
    }

    /// The owner checks the observer's scope and revision. Even a review that
    /// says "passed" can only request a bounded correction or escalation.
    pub fn feedback(
        &mut self,
        feedback: &Feedback,
        current_policy: &str,
        now_ms: u64,
    ) -> Result<Decision, Error> {
        self.authorize(current_policy)?;
        Ok(self.decide(Some(&feedback.finding()?.fingerprint), now_ms))
    }

    fn authorize(&self, current_policy: &str) -> Result<(), Error> {
        self.validate()?;
        if self.closed {
            return Err(Error::Closed);
        }
        if self.policy != current_policy {
            return Err(Error::Policy);
        }
        Ok(())
    }

    fn decide(&mut self, fingerprint: Option<&str>, now_ms: u64) -> Decision {
        let decision = match fingerprint {
            _ if now_ms >= self.deadline_ms => Decision::Expired,
            None => Decision::Passed,
            Some(key) if self.seen.iter().any(|prior| prior == key) => Decision::Repeated,
            Some(_) if self.remaining() == 0 => Decision::Exhausted,
            Some(key) => {
                self.seen.push(key.to_owned());
                Decision::Correct
            }
        };
        self.closed = decision != Decision::Correct;
        decision
    }
}
