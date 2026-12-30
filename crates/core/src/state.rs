use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The observed lifecycle of a local provider session.
///
/// Completing a task returns the session to idle. Closing the session is terminal.
///
/// ```
/// use superquinch_core::SessionState;
/// let mut state = SessionState::Starting;
/// state.transition(SessionState::Idle)?;
/// assert!(state.transition(SessionState::Running).is_err());
/// assert_eq!(state, SessionState::Idle);
/// # Ok::<(), superquinch_core::InvalidTransition>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// The adapter is opening its session.
    Starting,
    /// Open and ready to accept an assignment.
    Idle,
    /// A task is owned by this session and has not started yet.
    Assigned,
    /// The adapter is processing a turn.
    Running,
    /// A graceful close succeeded with no outstanding assignment.
    Completed,
    /// An adapter operation failed.
    Failed,
    /// The owner cancelled this session.
    Cancelled,
    /// The owner lost the outcome of an in-flight attempt. Never retry implicitly.
    Disconnected,
}

impl SessionState {
    /// Terminal sessions cannot be reopened.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Disconnected
        )
    }

    /// Apply only a valid edge. Rejection leaves the original state unchanged.
    pub fn transition(&mut self, next: Self) -> Result<(), InvalidTransition> {
        use SessionState::*;
        match (*self, next) {
            (Starting, Idle | Failed)
            | (Idle, Assigned | Completed | Cancelled | Failed)
            | (Assigned, Running | Cancelled | Failed)
            | (Running, Idle | Failed | Disconnected) => {
                *self = next;
                Ok(())
            }
            (from, to) => Err(InvalidTransition { from, to }),
        }
    }
}

/// Terminal assignment outcome shared by observations and the durable wire contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOutcome {
    /// Provider returned a valid result.
    Completed,
    /// Provider failed or returned an invalid receipt.
    Failed,
    /// Cancelled before execution or interrupted with a provider receipt.
    Cancelled,
    /// The execution lease survived its owner without a confirmed result.
    Disconnected,
}

/// Rejected state-machine edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid session transition from {from:?} to {to:?}")]
pub struct InvalidTransition {
    /// Original state.
    pub from: SessionState,
    /// Requested state.
    pub to: SessionState,
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionState::*;
    use proptest::prelude::*;

    const STATES: [SessionState; 8] = [
        Starting,
        Idle,
        Assigned,
        Running,
        Completed,
        Failed,
        Cancelled,
        Disconnected,
    ];

    #[test]
    fn all_edges_match_the_lifecycle() {
        // Indexed by STATES. This is the acceptance table, independent of transition code.
        let allowed: [&[SessionState]; 8] = [
            &[Idle, Failed],
            &[Assigned, Completed, Cancelled, Failed],
            &[Running, Cancelled, Failed],
            &[Idle, Failed, Disconnected],
            &[],
            &[],
            &[],
            &[],
        ];
        for (from, targets) in STATES.into_iter().zip(allowed) {
            assert_eq!(from.is_terminal(), targets.is_empty(), "{from:?}");
            for to in STATES {
                let mut state = from;
                assert_eq!(
                    state.transition(to).is_ok(),
                    targets.contains(&to),
                    "{from:?} to {to:?}"
                );
                assert_eq!(state, if targets.contains(&to) { to } else { from });
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x51554e43),
            ..ProptestConfig::default()
        })]

        #[test]
        fn rejected_edges_are_atomic_and_terminal_states_are_absorbing(
            requests in prop::collection::vec(0..STATES.len(), 1..100)
        ) {
            let mut state = Starting;
            for index in requests {
                let before = state;
                let result = state.transition(STATES[index]);
                if before.is_terminal() {
                    prop_assert!(result.is_err());
                }
                if let Err(error) = result {
                    prop_assert_eq!(state, before);
                    prop_assert_eq!(error.from, before);
                    prop_assert_eq!(error.to, STATES[index]);
                }
            }
        }
    }
}
