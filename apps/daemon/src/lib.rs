//! Application boundary for the per-user service and its stateless fake worker.
//! Both are entry points of the installed Superquinch binary.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod approvals;
mod owner;
mod policy;
mod projection;
mod providers;
pub mod recovery;
mod server;
pub mod setup;
mod turns;
mod worker;

pub use server::run;
pub use worker::worker;
