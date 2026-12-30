//! Selection and extractive compaction over an already authorized candidate set.
//! The owner must check source and destination authority before passing any records.
#![forbid(unsafe_code)]

mod selection;
mod words;

use std::fmt;

use serde::{Deserialize, Serialize};
use superquinch_core::Text;

pub use selection::{compact, pack};
pub use words::terms;

const MAX_BYTES: usize = 4096;

/// Record category is metadata. Even a contract carries no execution authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Preference,
    Decision,
    Plan,
    Progress,
    Contract,
    Bug,
    FailedApproach,
    Verification,
    Summary,
    Knowledge,
    Question,
}

/// Private fact and provenance. The reference is descriptive, never a path to open.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub id: String,
    pub kind: Kind,
    pub source: String,
    pub created_at: u64,
    pub body: Text,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Explicit reservations in the caller's context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Budget {
    pub window: u32,
    pub policy: u32,
    pub objective: u32,
    pub tools: u32,
    pub response: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            window: 4096,
            policy: 512,
            objective: 512,
            tools: 512,
            response: 1024,
        }
    }
}

impl Budget {
    fn available(self) -> Result<usize, Error> {
        if self.window == 0 {
            return Err(Error::Budget);
        }
        let remaining = [self.policy, self.objective, self.tools, self.response]
            .into_iter()
            .try_fold(self.window, u32::checked_sub)
            .ok_or(Error::Budget)?;
        Ok((remaining as usize).min(MAX_BYTES))
    }
}

/// Send only the text field as context data. Other fields are local evidence.
/// The estimate counts one unit per decorated UTF-8 byte, never actual usage.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packet {
    pub ids: Vec<String>,
    pub text: String,
    pub estimated_tokens: u32,
    pub omitted: usize,
    pub duplicates: usize,
    pub over_budget: usize,
}

impl fmt::Debug for Packet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Packet")
            .field("selected", &self.ids.len())
            .field("estimated_tokens", &self.estimated_tokens)
            .field("omitted", &self.omitted)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("use one to eight bounded search words without control characters")]
    Query,
    #[error("context window or reservations are invalid")]
    Budget,
    #[error("candidate count exceeds context limits or compaction input is empty")]
    Count,
    #[error("missing, conflicting or invalid source identity")]
    Source,
    #[error("possible credential detected in context data")]
    Sensitive,
    #[error("context data could not be encoded")]
    Encoding,
}
