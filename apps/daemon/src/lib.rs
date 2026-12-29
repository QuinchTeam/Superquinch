//! Application boundary for the per-user service and its stateless fake worker.
//! Both are entry points of the installed Superquinch binary.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod owner;
mod projection;
mod server;
mod worker;

pub use server::run;
pub use worker::worker;
