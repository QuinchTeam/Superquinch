//! Provider-neutral values and ports. No I/O or executor dependency.
#![deny(missing_docs)]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod provider;
mod state;
mod values;

pub use provider::{
    Capabilities, Message, MessageDelivery, Provider, ProviderError, ProviderSession, Task,
    TurnResult,
};
pub use state::{InvalidTransition, SessionState};
pub use values::{InputError, MessageId, ProfileId, SessionId, TaskId, Text};
