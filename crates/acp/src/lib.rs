//! An ACP v1 connection carries no daemon authority by itself. A backend binds
//! each session to an authorized workspace and owns all persistent operations.
//! Closing the transport drops local futures, never implicitly cancels a turn.
#![forbid(unsafe_code)]

mod request;
mod server;
#[cfg(test)]
mod tests;
mod updates;

use std::future::Future;

use serde::Serialize;
use superquinch_core::Text;
use superquinch_protocol::SessionRef;
use thiserror::Error;
use tokio::sync::watch;

pub use server::serve;
pub use updates::Updates;

/// A selector, not launch authority. The backend must match all three fields
/// against a trusted local definition. The wire rejects nonempty environments.
#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    New,
    Load(SessionRef),
    Resume(SessionRef),
}

#[derive(Serialize)]
pub struct Session {
    #[serde(rename = "sessionId")]
    pub id: SessionRef,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Serialize)]
pub struct Page {
    pub sessions: Vec<Session>,
    #[serde(rename = "nextCursor", skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
}

/// Stable public diagnostics. Never return internal errors, raw arguments,
/// paths or prompt text in an error response.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("Invalid params")]
    Invalid,
    #[error("Denied by local policy")]
    Denied,
    #[error("Resource not found")]
    NotFound,
    #[error("Session or connection is busy")]
    Busy,
    #[error("Local capacity reached. Check the thread and shared store limits")]
    Capacity,
    #[error("Agent unavailable")]
    Unavailable,
    #[error("Internal error")]
    Internal,
}

/// Adapter to the daemon. Methods may run concurrently for distinct sessions.
/// Implementations must be safe to drop on disconnect. Only an explicit
/// cancellation (a real 'true' value) signals a request to abort remote work.
pub trait Backend: Send + Sync + 'static {
    /// Validate the workspace and the complete server set before any replay.
    /// Replay history only on Load. Return the requested ID for Load/Resume.
    fn open(
        &self,
        cwd: String,
        servers: Vec<Server>,
        mode: Mode,
        updates: Updates,
    ) -> impl Future<Output = Result<SessionRef, Error>> + Send;

    /// Return one authorized, bounded page. Listing confers no prompt authority.
    fn list(
        &self,
        cwd: Option<String>,
        cursor: Option<String>,
    ) -> impl Future<Output = Result<Page, Error>> + Send;

    /// Complete cancellation in the daemon before returning Stop::Cancelled.
    /// Do not detach the update sink or retain it after returning.
    fn prompt(
        &self,
        session: SessionRef,
        text: Text,
        updates: Updates,
        cancel: watch::Receiver<bool>,
    ) -> impl Future<Output = Result<Stop, Error>> + Send;
}
