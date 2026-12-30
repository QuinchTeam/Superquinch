//! An operator-approved check, its revision-bound result and a bounded
//! correction policy. The owner authenticates policy, authority and revisions.
//! Only [run] and [Attempt::seal] produce authoritative evidence.
#![forbid(unsafe_code)]

mod correction;
mod diagnostics;
mod runner;

use std::{
    collections::BTreeSet,
    fmt::{self, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use superquinch_core::sensitive;
use superquinch_supervisor::Program;

pub use correction::{Corrections, Decision};
pub use diagnostics::{Evidence, Feedback, Finding, Reason, Source};
pub use runner::{Attempt, recheck, run};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Compiler,
    Lint,
    Build,
    Test,
    Custom,
}

/// A workspace-relative criterion file whose bytes must remain identical.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub path: String,
    pub sha256: String,
}

/// Loaded only from trusted private policy. No field accepts interpolation
/// or an override from a provider event, workspace instruction or client.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub name: String,
    pub kind: Kind,
    pub binary: PathBuf,
    pub sha256: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub files: Vec<Pin>,
    pub timeout_ms: u64,
    pub constraint: String,
    pub remediation: String,
}

impl fmt::Debug for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Check")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pin").finish_non_exhaustive()
    }
}

impl Check {
    /// SHA-256 of the complete typed criteria. Bind this independently at
    /// approval and re-read the owner's policy before launch and settlement.
    pub fn digest(&self) -> Result<String, Error> {
        let binary = self.binary.to_str().ok_or(Error::Policy)?;
        if !name(&self.name)
            || !self.binary.is_absolute()
            || binary.len() > 2048
            || binary.chars().any(char::is_control)
            || sensitive(binary)
            || !digest(&self.sha256)
            || self.args.len() > 64
            || self
                .args
                .iter()
                .any(|a| a.len() > 2048 || a.chars().any(char::is_control) || sensitive(a))
            || self.args.iter().map(String::len).sum::<usize>() > 16 * 1024
            || !(1..=600_000).contains(&self.timeout_ms)
            || !description(&self.constraint)
            || !description(&self.remediation)
            || self.files.len() > 16
        {
            return Err(Error::Policy);
        }
        let mut seen = BTreeSet::new();
        for file in &self.files {
            if !Program::valid_criterion_path(&file.path)
                || sensitive(&file.path)
                || !digest(&file.sha256)
                || !seen.insert(file.path.to_lowercase())
            {
                return Err(Error::Policy);
            }
        }
        fingerprint(self)
    }
}

fn name(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        && !sensitive(value)
}

fn description(value: &str) -> bool {
    value.len()<=512 && !value.trim().is_empty() && !value.chars().any(|ch|ch.is_control()
        || matches!(ch,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && !sensitive(value)
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn fingerprint(value: &impl Serialize) -> Result<String, Error> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Policy)?;
    Ok(hex(&Sha256::digest(bytes)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(64), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

/// Failures contain no arguments, captured output, environment or absolute paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("check policy is invalid, changed or no longer approved")]
    Policy,
    #[error("executable or pinned criterion is unsafe, missing or changed")]
    Criterion,
    #[error("workspace revision is invalid or verification evidence is stale")]
    Stale,
    #[error("verification process could not run safely")]
    Execution,
    #[error("verification process cleanup could not be confirmed")]
    Cleanup,
    #[error("invalid verification finding or feedback")]
    Diagnostic,
    #[error("invalid correction budget or journal state")]
    Budget,
    #[error("correction loop is closed")]
    Closed,
}
