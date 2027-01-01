//! Explicit per-turn choices. Requested preferences never imply reported usage.
use super::{Deserialize, Serialize, valid_setting};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    Standard,
    Fast,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subagents {
    #[default]
    Auto,
    Off,
    /// Minimum completed native subagents for each assigned Codex worker turn.
    Require(u8),
}

impl Subagents {
    pub fn required(self) -> Option<u8> {
        match self {
            Self::Require(count) => Some(count),
            Self::Auto | Self::Off => None,
        }
    }

    pub fn valid(self) -> bool {
        matches!(self, Self::Auto | Self::Off | Self::Require(1..=6))
    }
}

#[derive(Clone, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    pub subagents: Subagents,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_effort: Option<String>,
}

impl Preferences {
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        [
            &self.model,
            &self.effort,
            &self.subagent_model,
            &self.subagent_effort,
        ]
        .into_iter()
        .filter_map(|v| v.as_deref())
    }

    pub fn valid(&self) -> bool {
        self.subagents.valid()
            && self.labels().all(valid_setting)
            && (self.subagents != Subagents::Off
                || (self.subagent_model.is_none() && self.subagent_effort.is_none()))
    }
}

/// The daemon assigns opaque aliases. A provider never supplies a profile,
/// session ID, project path, executable or permission decision.
#[derive(Clone, Debug, Serialize)]
pub struct Recipient {
    pub alias: String,
    pub provider: String,
    pub account: String,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagents: Option<Subagents>,
}

#[derive(Clone, Debug)]
pub enum Role {
    Worker,
    /// Invitations for an operator-controlled Claude session require handoff.
    Lead {
        source: u16,
        roster: Vec<Recipient>,
        limit: usize,
        vacancies: usize,
        /// Threads created before tool registration cannot gain dynamic tools on resume.
        structured: bool,
    },
    /// No further delegation in the turn that reviews worker reports.
    Review {
        source: u16,
        /// A user-supplied report is scoped to one manual assignment and account.
        handoff: Option<(u16, String)>,
    },
    /// A broadcast update or an explicitly requested draft. No tool calls.
    Guide,
}

#[derive(Clone, Debug)]
pub struct TeamTurn {
    pub role: Role,
    pub preferences: Preferences,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub target: String,
    pub task: String,
}

/// A schema-constrained alternative for a lead without tool registration.
/// Decode the original response directly so repeated JSON keys are rejected.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamDecision {
    pub jobs: Vec<Assignment>,
    pub message: String,
}

impl std::fmt::Debug for Assignment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Assignment")
            .field("bytes", &self.task.len())
            .finish_non_exhaustive()
    }
}

impl Role {
    /// Validate against the exact roster that the user authorized for this turn.
    /// Only new-account aliases can be reused to create distinct workers.
    pub fn accepts(&self, jobs: &[Assignment]) -> bool {
        let Self::Lead {
            roster,
            limit,
            vacancies,
            ..
        } = self
        else {
            return false;
        };
        if jobs.is_empty() || jobs.len() > (*limit).min(7) {
            return false;
        }
        let mut spawn = 0;
        for (index, job) in jobs.iter().enumerate() {
            if job.task.trim().is_empty()
                || job.task.len() > 4096
                || !roster.iter().any(|r| r.available && r.alias == job.target)
            {
                return false;
            }
            if job.target.starts_with("new-") {
                spawn += 1;
            } else if jobs[..index].iter().any(|other| other.target == job.target) {
                return false;
            }
        }
        spawn <= *vacancies
    }
}
