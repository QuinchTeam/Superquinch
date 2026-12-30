use serde::{Deserialize, Serialize};

use crate::{Limits, Owner};

/// Per-attempt or aggregate usage. Missing measurements remain unknown.
/// A default-constructed meter has no evidence. An empty sum is exactly zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meter {
    pub tokens: Option<u64>,
    pub cost_micros: Option<u64>,
}

impl Meter {
    pub const ZERO: Self = Self {
        tokens: Some(0),
        cost_micros: Some(0),
    };

    pub fn from_counters(
        input: Option<u64>,
        output: Option<u64>,
        cost_micros: Option<u64>,
    ) -> Self {
        Self {
            tokens: input.zip(output).and_then(|(a, b)| a.checked_add(b)),
            cost_micros,
        }
    }

    /// Subtract cumulative counters independently, before summing input and output.
    /// A reset in either direction or a missing starting point makes tokens unknown.
    pub fn cumulative_delta(
        input: Option<u64>,
        output: Option<u64>,
        previous_input: Option<u64>,
        previous_output: Option<u64>,
        measured_cost_micros: Option<u64>,
    ) -> Self {
        Self::from_counters(
            delta(input, previous_input),
            delta(output, previous_output),
            measured_cost_micros,
        )
    }

    /// Use only for a source whose counters are themselves single cumulative totals.
    pub fn delta_since(self, previous: Self) -> Self {
        Self {
            tokens: delta(self.tokens, previous.tokens),
            cost_micros: delta(self.cost_micros, previous.cost_micros),
        }
    }

    pub(super) fn plus(self, other: Self) -> Self {
        Self {
            tokens: self
                .tokens
                .zip(other.tokens)
                .and_then(|(a, b)| a.checked_add(b)),
            cost_micros: self
                .cost_micros
                .zip(other.cost_micros)
                .and_then(|(a, b)| a.checked_add(b)),
        }
    }

    pub(super) fn conservative(self, upper: Self) -> Self {
        Self {
            tokens: self.tokens.or(upper.tokens),
            cost_micros: self.cost_micros.or(upper.cost_micros),
        }
    }

    pub(super) fn fits(self, limits: Limits) -> bool {
        limits
            .tokens
            .is_none_or(|max| self.tokens.is_some_and(|v| v <= max))
            && limits
                .cost_micros
                .is_none_or(|max| self.cost_micros.is_some_and(|v| v <= max))
    }

    pub(super) fn exceeds(self, upper: Self) -> bool {
        self.tokens
            .zip(upper.tokens)
            .is_some_and(|(v, max)| v > max)
            || self
                .cost_micros
                .zip(upper.cost_micros)
                .is_some_and(|(v, max)| v > max)
    }
}

fn delta(current: Option<u64>, prior: Option<u64>) -> Option<u64> {
    current?.checked_sub(prior?)
}

impl Owner {
    pub(super) fn ceiling(&self) -> Meter {
        Meter {
            tokens: self.max_tokens,
            cost_micros: self.max_cost_micros,
        }
    }
}
