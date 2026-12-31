//! Launch the same supervised daemon as the CLI and keep launch authority
//! separate from the desktop webview.
#![forbid(unsafe_code)]

mod appearance;
mod connect;
mod models;
mod projects;
mod service;
pub use connect::{Configured, Connected, LoginPrompt, Preview, Proposal};
pub use models::ModelChoice;
pub use projects::{Choice, ClaudeIntent, Launch};
pub use superquinch_protocol::{ChatScope, Harness};
pub use superquinch_supervisor::ClaudeSettings;

/// Handle only the fixed daemon and worker modes in the same executable.
pub fn headless(args: &[std::ffi::OsString]) -> Option<std::process::ExitCode> {
    service::headless(args)
}

/// All GUI operations share the native argument's data directory.
pub struct Host {
    path: Option<std::path::PathBuf>,
    setup: connect::Setup,
    selection: std::sync::Mutex<Option<Choice>>,
}

impl Host {
    pub fn new(path: Option<std::path::PathBuf>) -> Self {
        Self {
            path: path.or_else(superquinch_client::default_directory),
            setup: Default::default(),
            selection: Default::default(),
        }
    }

    fn path(&self) -> Result<&std::path::Path, String> {
        self.path
            .as_deref()
            .ok_or_else(|| "Cannot locate a private data directory.".into())
    }

    /// Request replacement only for the explicitly confirmed, idle legacy PID.
    pub async fn upgrade(&self, pid: u32) -> Result<u32, String> {
        service::upgrade(self.path()?, pid).await
    }

    /// Only the reviewed daemon may decide whether all work is idle.
    pub async fn stop_idle(&self, pid: u32, cursor: u64) -> Result<(), String> {
        service::stop_idle(self.path()?, pid, cursor).await
    }

    pub async fn start(&self) -> Result<u32, String> {
        service::start(self.path()?).await
    }
}

pub use superquinch_client::inventory::{Inventory, scan_path};
