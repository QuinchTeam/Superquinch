use std::fmt;

use serde::{Deserialize, Serialize};
use superquinch_core::sensitive;
use superquinch_supervisor::Program;

use crate::{Check, Error, Kind, description, digest, fingerprint, name};

/// Supplemental observations never carry a result or supply check policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Human,
    Runtime,
    Log,
    Browser,
    Review,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Exit,
    Signal,
    Timeout,
    OutputLimit,
    DiagnosticsLimit,
    External(Source),
}

/// Untrusted text submitted through a separate, authenticated owner action.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    pub source: Source,
    pub location: Option<String>,
    pub constraint: String,
    pub remediation: String,
}

impl fmt::Debug for Feedback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Feedback")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl Feedback {
    /// Validate and fingerprint an observation without granting pass authority.
    pub fn finding(&self) -> Result<Finding, Error> {
        let location = self
            .location
            .as_deref()
            .map(|location| {
                parse_location(location)
                    .filter(|canonical| canonical == location)
                    .ok_or(Error::Diagnostic)
            })
            .transpose()?;
        Finding::new(
            Reason::External(self.source),
            location,
            &self.constraint,
            &self.remediation,
        )
    }
}

/// No stdout or stderr is serialized. The constraint and suggested fix come
/// from private policy for executed checks, and from the observer for feedback.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub reason: Reason,
    pub location: Option<String>,
    pub constraint: String,
    pub remediation: String,
    pub fingerprint: String,
}

impl fmt::Debug for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Finding")
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

impl Finding {
    fn new(
        reason: Reason,
        location: Option<String>,
        constraint: &str,
        remediation: &str,
    ) -> Result<Self, Error> {
        if !description(constraint) || !description(remediation) {
            return Err(Error::Diagnostic);
        }
        // Wording of a suggested fix and the revision can change without a new failure.
        let fingerprint = fingerprint(&(reason, &location, constraint))?;
        Ok(Self {
            reason,
            location,
            constraint: constraint.into(),
            remediation: remediation.into(),
            fingerprint,
        })
    }

    pub(super) fn from_check(
        check: &Check,
        reason: Reason,
        location: Option<String>,
    ) -> Result<Self, Error> {
        Self::new(reason, location, &check.constraint, &check.remediation)
    }

    pub(super) fn valid(&self) -> bool {
        self.location
            .as_ref()
            .is_none_or(|p| parse_location(p).as_ref() == Some(p))
            && Self::new(
                self.reason,
                self.location.clone(),
                &self.constraint,
                &self.remediation,
            )
            .as_ref()
                == Ok(self)
    }
}

/// A durable result from the trusted host. Never accept serialized evidence
/// as a client command. Structural checks cannot authenticate its origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub check: String,
    pub kind: Kind,
    pub policy: String,
    pub revision: String,
    pub passed: bool,
    pub exit: Option<i32>,
    pub finding: Option<Finding>,
}

impl Evidence {
    /// Check binding of previously committed owner evidence against fresh authority.
    pub fn certifies(&self, policy: &str, revision: &str) -> bool {
        self.validate(policy, revision).is_ok() && self.passed
    }

    pub fn validate(&self, policy: &str, revision: &str) -> Result<(), Error> {
        if !name(&self.check) || !digest(policy) || self.policy != policy {
            return Err(Error::Policy);
        }
        if !digest(revision) || self.revision != revision {
            return Err(Error::Stale);
        }
        match (self.passed, self.exit, &self.finding) {
            (true, Some(0), None) => Ok(()),
            (false, Some(code), Some(f)) if code != 0 && f.reason == Reason::Exit && f.valid() => {
                Ok(())
            }
            (false, None, Some(f))
                if matches!(
                    f.reason,
                    Reason::Timeout
                        | Reason::Signal
                        | Reason::OutputLimit
                        | Reason::DiagnosticsLimit
                ) && f.valid() =>
            {
                Ok(())
            }
            _ => Err(Error::Diagnostic),
        }
    }
}

// Extract one bounded relative file and positive numeric offsets. Drop the
// raw message, absolute paths, terminal controls and undecodable lines.
pub(super) fn location(output: &[u8]) -> Option<String> {
    output.split(|&b| b == b'\n').find_map(|line| {
        if line.len() > 2048 {
            return None;
        }
        let line = std::str::from_utf8(line).ok()?.trim();
        if sensitive(line) {
            return None;
        }
        let line = line.strip_prefix("-->").unwrap_or(line).trim_start();
        let first = line.split_whitespace().next()?.trim_end_matches(':');
        let (path, _) = first.split_once(':')?;
        if !path.contains(['.', '/']) {
            return None;
        }
        parse_location(first)
    })
}

fn parse_location(value: &str) -> Option<String> {
    if value.len() > 256 || sensitive(value) {
        return None;
    }
    let mut parts = value.split(':');
    let path = parts.next()?;
    if !Program::valid_criterion_path(path)
        || !path
            .chars()
            .all(|ch| ch.is_alphanumeric() || "/_.-".contains(ch))
    {
        return None;
    }
    let mut result = path.to_owned();
    for (index, part) in parts.enumerate() {
        if index >= 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let number = part.parse::<u32>().ok()?;
        if number == 0 {
            return None;
        }
        result.push(':');
        result.push_str(&number.to_string());
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::location;

    #[test]
    fn partial_diagnostics_never_echo_arbitrary_text() {
        for raw in [
            "private error text",
            "/usr/private/file.rs:4:2",
            "../outside.rs:7",
            "src/main.rs:0:1",
            "src/main.rs:3:1:2",
            "src/main.rs:2:\u{001b}31m",
            "diag.rs:9:1",
        ] {
            let line = if raw == "diag.rs:9:1" {
                format!("{raw} {}=private", "password")
            } else {
                raw.to_owned()
            };
            assert_eq!(location(line.as_bytes()), None);
        }
        assert_eq!(
            location(b"error: omitted\n\xff\n   --> src/lib.rs:14:3").as_deref(),
            Some("src/lib.rs:14:3")
        );
        assert_eq!(
            location(b"src/lib.rs:19: error: do not echo").as_deref(),
            Some("src/lib.rs:19")
        );
    }
}
