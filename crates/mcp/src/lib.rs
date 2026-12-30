//! A single authorized MCP operation over supervised stdio.
//!
//! The caller authenticates the operator, resolves the authorized checkout and
//! persists the operation key before calling [invoke]. Never replay an invocation
//! on a lost reply. Server output carries no authority.
#![forbid(unsafe_code)]

mod client;
mod schema;
mod wire;

use std::{
    fmt::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use superquinch_core::{ProfileId, sensitive};
use superquinch_supervisor::Program;

pub use schema::schema_digest;

/// Common failures contain no untrusted strings, arguments or absolute paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("MCP policy missing, changed or out of scope")]
    Policy,
    #[error("MCP arguments are invalid, sensitive or outside the approved schema")]
    Arguments,
    #[error("MCP executable or checkout is untrusted or changed")]
    Program,
    #[error("MCP process failed or timed out before tool dispatch")]
    Transport,
    #[error("MCP server returned an invalid or unsupported response")]
    Protocol,
    #[error("no compatible MCP revision or tools capability")]
    Version,
    #[error("approved MCP tool or input schema is missing, changed or unsupported")]
    Schema,
    #[error("MCP tool outcome is uncertain. Reconcile effects before any new submission")]
    Uncertain,
}

impl Error {
    /// True if the server may already have received tools/call.
    pub fn uncertain(&self) -> bool {
        *self == Self::Uncertain
    }
}

/// One entry from private policy. No discovery from repositories or editor
/// settings. The two names are operator labels, independent of protocol metadata.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub principal: String,
    pub workspace: String,
    pub server: String,
    pub binary: PathBuf,
    pub sha256: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub tool: String,
    pub schema_sha256: String,
    pub timeout_ms: u64,
}

impl fmt::Debug for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tool").finish_non_exhaustive()
    }
}

/// Values resolved from authenticated daemon state. The workspace label
/// identifies a repository. Its checkout is a canonical primary or linked Git root.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub principal: &'a str,
    pub workspace: &'a str,
    pub checkout: &'a Path,
    pub excluded: &'a [PathBuf],
}

/// Text is untrusted. is_error reflects the server's own tool status only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub revision: String,
    pub text: String,
    pub is_error: bool,
}

impl fmt::Debug for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Output")
            .field("is_error", &self.is_error)
            .finish_non_exhaustive()
    }
}

impl Tool {
    /// SHA-256 of the entire validated, serialized entry. A policy digest
    /// detects changes. It is never an authentication credential.
    pub fn digest(&self) -> Result<String, Error> {
        let binary = self.binary.to_str().ok_or(Error::Policy)?;
        if !valid_label(&self.name)
            || !valid_label(&self.principal)
            || !valid_label(&self.workspace)
            || !server_name(&self.server)
            || !self.binary.is_absolute()
            || binary.len() > 2048
            || forbidden(binary)
            || !digest(&self.sha256)
            || self.args.len() > 64
            || self.args.iter().any(|v| v.len() > 2048 || forbidden(v))
            || self.args.iter().map(String::len).sum::<usize>() > 16 * 1024
            || !server_name(&self.tool)
            || !digest(&self.schema_sha256)
            || !(1..=60_000).contains(&self.timeout_ms)
        {
            return Err(Error::Policy);
        }
        hash(self)
    }

    /// Compare an editor's proposed stdio launcher literally. The caller must
    /// reject a non-stdio transport and any nonempty environment. No launch,
    /// grant or installation is implied by a successful match.
    pub fn matches_server(
        &self,
        principal: &str,
        workspace: &str,
        name: &str,
        command: &str,
        args: &[String],
        env_empty: bool,
    ) -> bool {
        env_empty
            && self.server == name
            && self.principal == principal
            && self.workspace == workspace
            && self.binary.to_str() == Some(command)
            && self.args == args
            && self.digest().is_ok()
    }

    /// Bind the active scope, complete tool policy and bounded arguments.
    /// The owner must obtain separate authorization for this exact operation.
    pub fn authorize(
        &self,
        principal: &str,
        workspace: &str,
        arguments: &Value,
    ) -> Result<String, Error> {
        if self.principal != principal || self.workspace != workspace {
            return Err(Error::Policy);
        }
        let policy = self.digest()?;
        schema::arguments(arguments)?;
        let mut canonical = arguments.clone();
        canonical.sort_all_objects();
        hash(&(policy, canonical))
    }
}

fn valid_label(s: &str) -> bool {
    ProfileId::new(s).is_ok() && !sensitive(s)
}

fn server_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !sensitive(s)
}

// The core screen handles common credential formats. Also deny standalone
// credential options whose values can occupy a separate argv element.
fn private_text(s: &str) -> bool {
    sensitive(s)
        || s.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
            .filter(|word| !word.is_empty())
            .any(|word| {
                matches!(
                    word.replace(['_', '-', '.'], "")
                        .to_ascii_lowercase()
                        .as_str(),
                    "authorization"
                        | "password"
                        | "token"
                        | "secret"
                        | "apikey"
                        | "accesstoken"
                        | "refreshtoken"
                        | "cookie"
                        | "privatekey"
                        | "bearer"
                        | "clientsecret"
                )
            })
}

fn forbidden(s: &str) -> bool {
    private_text(s) || s.chars().any(|c| c.is_control() || directional(c))
}

fn directional(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn hash(value: &impl Serialize) -> Result<String, Error> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Policy)?;
    Ok(hex(&Sha256::digest(bytes)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Launch one pinned command, negotiate, verify a tool and call it once.
/// The owner verifies the checkout's Git identity, obtains explicit approval
/// for [Tool::authorize]'s fingerprint and reserves the operation durably.
/// A lost reply, timeout after dispatch or dropped future must never cause replay.
pub async fn invoke(
    tool: &Tool,
    approved: &str,
    scope: Scope<'_>,
    arguments: &Value,
) -> Result<Output, Error> {
    if tool.authorize(scope.principal, scope.workspace, arguments)? != approved {
        return Err(Error::Policy);
    }
    let binary = tool.binary.clone();
    let checkout = scope.checkout.to_owned();
    let excluded = scope.excluded.to_owned();
    let program = tokio::task::spawn_blocking(move || {
        let program =
            Program::check_excluding(&binary, &checkout, &excluded).map_err(|_| Error::Program)?;
        // A primary root has a .git directory, a linked checkout a regular
        // pointer. The host verifies the Git relationship and caller rights.
        if program.workspace().as_os_str() != checkout.as_os_str()
            || !program
                .workspace()
                .join(".git")
                .symlink_metadata()
                .is_ok_and(git_marker)
        {
            return Err(Error::Program);
        }
        Ok(program)
    })
    .await
    .map_err(|_| Error::Program)??;
    if hex(&program.sha256()) != tool.sha256 {
        return Err(Error::Program);
    }
    let home = scratch()?;
    let dirs = ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"].map(|name| (name, home.path()));
    let mut process = program
        .launch(
            &tool.args,
            &dirs,
            superquinch_supervisor::Authentication::None,
            Duration::from_millis(tool.timeout_ms),
        )
        .await
        .map_err(|_| Error::Transport)?;

    let result = client::exchange(&mut process, tool, arguments).await;
    let dispatched = matches!(result, Ok(_) | Err(Error::Uncertain));
    let clean = if result.is_ok() {
        process.close_input();
        if matches!(process.recv().await, Ok(None)) {
            process.finish().await.is_ok()
        } else {
            let _ = process.terminate().await;
            false
        }
    } else {
        process.terminate().await.is_ok()
    };
    let removed = tokio::task::spawn_blocking(move || home.close())
        .await
        .is_ok_and(|res| res.is_ok());
    if !clean || !removed {
        return Err(if dispatched {
            Error::Uncertain
        } else {
            Error::Transport
        });
    }
    result
}

fn scratch() -> Result<tempfile::TempDir, Error> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder
        .prefix("superquinch-mcp-")
        .tempdir()
        .map_err(|_| Error::Transport)
}

fn git_marker(meta: std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT includes directory junctions, which
        // are not necessarily reported by Metadata::is_symlink.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink() && (meta.is_file() || meta.is_dir())
}
