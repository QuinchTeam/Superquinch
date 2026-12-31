use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::worker::WORKERS;
use crate::{Error, LineProcess, clean_command};

mod claude;
pub use claude::{ClaudeAction, ClaudeSettings, claude_terminal_available};

const MAX_BINARY_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_ARGUMENT_BYTES: usize = 64 * 1024;
const PROFILE_PATHS: &[&str] = &[
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
];

/// Only the supported bare Claude invocation can receive an operator key.
/// The caller must validate file ownership, identity and scope before launch.
pub enum Authentication {
    /// No ambient credentials.
    None,
    /// Allow local graphical session hints for explicit, sandboxed ACP sign-in only.
    BrowserSignIn,
    /// Read the foreground operator's API environment.
    ClaudeEnvironment,
    /// A user-selected, pinned handle. Never fall back to the environment.
    ClaudeFile(File),
}

impl Authentication {
    fn key(self) -> Result<Option<std::ffi::OsString>, Error> {
        match self {
            Self::None | Self::BrowserSignIn => Ok(None),
            Self::ClaudeEnvironment => std::env::var_os("ANTHROPIC_API_KEY")
                .filter(|value| !value.is_empty())
                .map(Some)
                .ok_or(Error::Environment),
            Self::ClaudeFile(file) => {
                // Read one bounded line only at actual launch, never on probe.
                let mut raw = String::new();
                file.take(1025)
                    .read_to_string(&mut raw)
                    .map_err(|_| Error::Environment)?;
                let value = raw
                    .strip_suffix("\r\n")
                    .or_else(|| raw.strip_suffix('\n'))
                    .unwrap_or(&raw);
                if raw.len() > 1024
                    || !value.starts_with("sk-ant-")
                    || value.len() <= 7
                    || !value.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err(Error::Environment);
                }
                Ok(Some(value.into()))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Tool,
    Harness,
}

/// A checked executable and workspace. The caller must authorize both and
/// compare the digest with trusted policy before probing or running the file.
/// The resolved path and hash do not authenticate libraries or package contents.
#[derive(Clone, PartialEq, Eq)]
pub struct Program {
    purpose: Purpose,
    configured: PathBuf,
    binary: PathBuf,
    interpreter: Option<PathBuf>,
    workspace: PathBuf,
    boundary: PathBuf,
    excluded: Vec<PathBuf>,
    #[cfg(unix)]
    directory_id: (u64, u64),
    sha256: [u8; 32],
}

impl Program {
    /// Resolve absolute paths and hash the executable without starting it.
    /// This performs blocking file I/O. Call outside the async owner loop.
    pub fn check(binary: &Path, workspace: &Path) -> Result<Self, Error> {
        Self::check_excluding(binary, workspace, &[])
    }

    /// Additionally forbid the executable and interpreter in any configured
    /// project, profile, or data root, including directories without Git metadata.
    pub fn check_excluding(
        binary: &Path,
        workspace: &Path,
        blocked: &[PathBuf],
    ) -> Result<Self, Error> {
        Self::inspect(binary, workspace, blocked, Purpose::Tool)
    }

    /// Check an installed provider. Only native Linux harnesses may use
    /// group-writable directories below a verified private ancestor.
    pub fn check_harness(
        binary: &Path,
        workspace: &Path,
        blocked: &[PathBuf],
    ) -> Result<Self, Error> {
        Self::inspect(binary, workspace, blocked, Purpose::Harness)
    }

    fn inspect(
        binary: &Path,
        workspace: &Path,
        blocked: &[PathBuf],
        purpose: Purpose,
    ) -> Result<Self, Error> {
        let workspace = canonical(workspace)?;
        if !workspace.is_dir() || workspace.parent().is_none() {
            return Err(Error::UntrustedPath);
        }
        let boundary = repository_boundary(&workspace)?;
        let excluded = blocked
            .iter()
            .map(|path| canonical(path))
            .collect::<Result<Vec<_>, _>>()?;
        let Installation { path, native_only } =
            trusted_executable(binary, &boundary, &excluded, purpose)?;
        let (mut sha256, header) = hash_file(&path)?;
        let mut interpreter = None;
        if header.starts_with(b"#!") && !native_only {
            // Never let env, a shell search path or a workspace choose the interpreter.
            let first = header.split(|byte| *byte == b'\n').next();
            let candidate = match first {
                Some(b"#!/bin/sh") => PathBuf::from("/bin/sh"),
                Some(b"#!/usr/bin/python3") => PathBuf::from("/usr/bin/python3"),
                Some(b"#!/usr/bin/env node") => binary.with_file_name("node"),
                _ => return Err(Error::UntrustedPath),
            };
            let host = trusted_executable(&candidate, &boundary, &excluded, Purpose::Tool)?.path;
            let (digest, header) = hash_file(&host)?;
            if !native(&header) {
                return Err(Error::UntrustedPath);
            }
            sha256 = Sha256::new()
                .chain_update(b"superquinch-script-v1\0")
                .chain_update(sha256)
                .chain_update(digest)
                .finalize()
                .into();
            interpreter = Some(host);
        } else if !native(&header) {
            // Some Unix exec implementations retry an unrecognized text file
            // through /bin/sh. Require an explicit interpreter or native image.
            return Err(Error::UntrustedPath);
        }
        #[cfg(unix)]
        let directory_id = {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::metadata(&workspace).map_err(launch)?;
            (meta.dev(), meta.ino())
        };
        Ok(Self {
            purpose,
            configured: binary.to_owned(),
            binary: path,
            interpreter,
            workspace,
            boundary,
            excluded,
            #[cfg(unix)]
            directory_id,
            sha256,
        })
    }

    /// Canonical executable or script path. Retain the configured path as well
    /// when a launcher symlink selects an adjacent interpreter.
    pub fn binary(&self) -> &Path {
        &self.binary
    }

    /// Canonical authorized working directory.
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// SHA-256 of a native file, or the bound script and interpreter digest
    /// described in docs/architecture/supervision.md.
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    /// Run exactly --version with a disposable working directory and home.
    /// This executes trusted code. It does not sandbox a misbehaving program.
    pub async fn probe(&self) -> Result<String, Error> {
        let permit = WORKERS.try_acquire().map_err(|_| Error::Busy)?;
        let home = scratch().map_err(launch)?;
        let mut command = self.command().await?;
        let cwd = external_path(home.path(), &self.boundary)?;
        command.current_dir(&cwd).arg("--version");
        for &name in PROFILE_PATHS.iter().chain(&["TMPDIR", "TEMP", "TMP"]) {
            command.env(name, &cwd);
        }
        command.env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        let mut process = LineProcess::spawn(command, Duration::from_secs(8), permit, Some(home))?;
        process.close_input();
        let result = version(&mut process).await;
        if result.is_err() {
            process.terminate().await?;
        } else {
            process.finish().await?;
        }
        result
    }

    /// Start one approved command without shell interpolation or implicit retries.
    /// Arguments are trusted adapter choices. Send untrusted text over stdin.
    /// Environment entries must be absolute, existing profile directories outside
    /// the workspace repository. A foreground operator can opt into passing only
    /// ANTHROPIC_API_KEY for a bare, non-interactive Claude invocation.
    pub async fn launch(
        &self,
        args: &[String],
        env: &[(&str, &Path)],
        authentication: Authentication,
        timeout: Duration,
    ) -> Result<LineProcess, Error> {
        if timeout.is_zero()
            || timeout > Duration::from_secs(3600)
            || args.len() > 256
            || args.iter().any(|s| s.contains('\0'))
            || args.iter().map(String::len).sum::<usize>() > MAX_ARGUMENT_BYTES
        {
            return Err(Error::InvalidRequest);
        }
        let options = args.split(|s| s == "--").next().unwrap_or_default();
        let browser = matches!(authentication, Authentication::BrowserSignIn);
        if (browser
            && args
                != [
                    "acp",
                    "--process-per-session",
                    "--sandbox",
                    "--disable-telemetry",
                ])
            || (matches!(
                authentication,
                Authentication::ClaudeEnvironment | Authentication::ClaudeFile(_)
            ) && (!options.iter().any(|s| s == "--bare")
                || !options
                    .iter()
                    .any(|s| matches!(s.as_str(), "--print" | "-p"))))
            || env.iter().enumerate().any(|(index, &(name, _))| {
                !PROFILE_PATHS.contains(&name) || env[..index].iter().any(|e| e.0 == name)
            })
        {
            return Err(Error::Environment);
        }
        let permit = WORKERS.try_acquire().map_err(|_| Error::Busy)?;
        let mut command = self.command().await?;
        command.current_dir(&self.workspace).args(args);
        for &(name, directory) in env {
            let path = external_path(directory, &self.boundary)?;
            if !path.is_dir() {
                return Err(Error::Environment);
            }
            command.env(name, path);
        }
        #[cfg(target_os = "linux")]
        if browser {
            login_display(&mut command, |key| std::env::var(key).ok());
        }
        if let Some(key) = authentication.key()? {
            command
                .env("ANTHROPIC_API_KEY", key)
                .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        }
        LineProcess::spawn(command, timeout, permit, None)
    }

    pub(super) fn scratch_home(&self) -> Result<(tempfile::TempDir, PathBuf), Error> {
        let home = scratch().map_err(launch)?;
        let path = external_path(home.path(), &self.boundary)?;
        if self.excluded.iter().any(|root| inside(&path, root)) {
            return Err(Error::UntrustedPath);
        }
        for parent in path.ancestors() {
            if repository_marker(parent)? {
                return Err(Error::UntrustedPath);
            }
        }
        Ok((home, path))
    }

    pub(super) async fn command(&self) -> Result<Command, Error> {
        let checked = self.clone();
        tokio::task::spawn_blocking(move || {
            if Self::inspect(
                &checked.configured,
                &checked.workspace,
                &checked.excluded,
                checked.purpose,
            )? != checked
            {
                return Err(Error::UntrustedPath);
            }
            Ok(())
        })
        .await
        .map_err(|_| Error::UntrustedPath)??;
        let mut command = if let Some(interpreter) = &self.interpreter {
            let mut command = clean_command(interpreter)?;
            command.arg(&self.binary);
            command
        } else {
            clean_command(&self.binary)?
        };
        command.env("NO_COLOR", "1").env("DO_NOT_TRACK", "1");
        #[cfg(unix)]
        command.env("PATH", "/usr/bin:/bin");
        #[cfg(windows)]
        {
            let root = std::env::var_os("SystemRoot").ok_or(Error::Environment)?;
            let root = external_path(Path::new(&root), &self.boundary)?;
            let path = std::env::join_paths([root.join("System32"), root])
                .map_err(|_| Error::Environment)?;
            command
                .env("PATH", path)
                .env("NoDefaultCurrentDirectoryInExePath", "1");
        }
        Ok(command)
    }
}

// Browser sign-in and interactive terminals use only a local display
// and the standard runtime directory. Never copy BROWSER commands, auth
// cookies, D-Bus addresses or remote X displays into a provider process.
#[cfg(target_os = "linux")]
fn login_display(command: &mut Command, get: impl Fn(&str) -> Option<String>) -> bool {
    let mut available = false;
    let local = |value: &str| {
        !value.is_empty() && value.len() <= 6 && value.bytes().all(|b| b.is_ascii_digit())
    };
    if let Some(display) = get("DISPLAY")
        && let Some(id) = display.strip_prefix(':')
        && id.split_once('.').map_or_else(
            || local(id),
            |(screen, monitor)| local(screen) && local(monitor),
        )
    {
        command.env("DISPLAY", display);
        available = true;
    }
    let standard = format!("/run/user/{}", rustix::process::geteuid().as_raw());
    if get("XDG_RUNTIME_DIR").as_deref() == Some(standard.as_str()) {
        command.env("XDG_RUNTIME_DIR", standard);
        if let Some(wayland) = get("WAYLAND_DISPLAY")
            && wayland.strip_prefix("wayland-").is_some_and(local)
        {
            command.env("WAYLAND_DISPLAY", wayland);
            available = true;
        }
    }
    available
}

pub(super) fn scratch() -> io::Result<tempfile::TempDir> {
    let mut scratch = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        scratch.permissions(fs::Permissions::from_mode(0o700));
    }
    scratch.prefix("superquinch-probe-").tempdir()
}

#[cfg(test)]
pub(super) fn fixture_binary(directory: &Path) -> io::Result<PathBuf> {
    // Build outputs belong to a Git checkout. Test the same executable using
    // an independent copy in a private installation directory.
    let destination = directory.join("fixture.exe");
    fs::copy(std::env::current_exe()?, &destination)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&destination, fs::Permissions::from_mode(0o700))?;
    }
    Ok(destination)
}

async fn version(process: &mut LineProcess) -> Result<String, Error> {
    let line = process.recv().await?.ok_or(Error::InvalidResponse)?;
    if line.is_empty()
        || line.len() > 256
        || line.iter().any(u8::is_ascii_control)
        || process.recv().await?.is_some()
    {
        return Err(Error::InvalidResponse);
    }
    let line = std::str::from_utf8(&line)
        .map_err(|_| Error::InvalidResponse)?
        .trim();
    if line.is_empty() || line.chars().any(char::is_control) {
        return Err(Error::InvalidResponse);
    }
    Ok(line.to_owned())
}

fn launch(error: io::Error) -> Error {
    Error::Launch(error.kind())
}

fn canonical(path: &Path) -> Result<PathBuf, Error> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(Error::UntrustedPath);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if
            matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            || path.components().any(|c| {
                matches!(c, Component::Normal(s) if
                s.to_string_lossy().contains(':') || s.to_string_lossy().ends_with([' ', '.']))
            })
        {
            return Err(Error::UntrustedPath);
        }
        // Inspect each component before resolving the next. A junction can
        // redirect an otherwise local drive path to a share or device.
        for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let meta = fs::symlink_metadata(ancestor).map_err(launch)?;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(Error::UntrustedPath);
            }
        }
    }
    fs::canonicalize(path).map_err(launch)
}

fn repository_boundary(workspace: &Path) -> Result<PathBuf, Error> {
    let mut boundary = workspace;
    for directory in workspace.ancestors() {
        // A marker can be a directory, regular file, or dangling symlink.
        // Never follow it or interpret repository-controlled configuration.
        if repository_marker(directory)? {
            boundary = directory;
        }
    }
    Ok(boundary.to_owned())
}

fn repository_marker(directory: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(directory.join(".git")) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(launch(error)),
    }
}

fn inside(path: &Path, root: &Path) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    return Path::new(&path.to_string_lossy().to_lowercase())
        .starts_with(root.to_string_lossy().to_lowercase());
    #[cfg(not(any(windows, target_os = "macos")))]
    path.starts_with(root)
}

fn external_path(path: &Path, root: &Path) -> Result<PathBuf, Error> {
    let resolved = canonical(path)?;
    if inside(path, root) || inside(&resolved, root) {
        return Err(Error::UntrustedPath);
    }
    #[cfg(unix)]
    for parent in path.ancestors().skip(1) {
        if inside(&canonical(parent)?, root) {
            return Err(Error::UntrustedPath);
        }
    }
    Ok(resolved)
}

struct Installation {
    path: PathBuf,
    // A single private group-writable directory anywhere in the resolution
    // chain rules out scripts, even if the final target is a system file.
    native_only: bool,
}

fn trusted_executable(
    path: &Path,
    root: &Path,
    excluded: &[PathBuf],
    purpose: Purpose,
) -> Result<Installation, Error> {
    let resolved = external_path(path, root)?;
    let forbidden =
        |path: &Path| inside(path, root) || excluded.iter().any(|dir| inside(path, dir));
    if forbidden(&resolved) {
        return Err(Error::UntrustedPath);
    }
    #[cfg(windows)]
    {
        let _ = purpose;
        for directory in resolved.ancestors().skip(1) {
            if repository_marker(directory)? {
                return Err(Error::UntrustedPath);
            }
        }
        Ok(Installation {
            path: resolved,
            native_only: false,
        })
    }
    #[cfg(unix)]
    {
        let installation = walk_executable(path, forbidden, purpose)?;
        if installation.path != resolved {
            return Err(Error::UntrustedPath);
        }
        Ok(installation)
    }
}

#[cfg(unix)]
fn walk_executable(
    path: &Path,
    forbidden: impl Fn(&Path) -> bool,
    purpose: Purpose,
) -> Result<Installation, Error> {
    use std::os::unix::fs::MetadataExt;
    let mut native_only = false;
    let uid = rustix::process::geteuid().as_raw();
    // Validate the entire resolution chain, including the directories where
    // symlinks live. An alias inside an unrelated checkout could redirect a
    // trusted path even when the final target is a system executable.
    let mut pending = path.to_owned();
    'follow: for _ in 0..=40 {
        let mut current = PathBuf::from("/");
        let mut parts = pending.components();
        while let Some(component) = parts.next() {
            match component {
                Component::RootDir | Component::CurDir => (),
                Component::ParentDir => {
                    current.pop();
                    continue;
                }
                Component::Normal(name) => current.push(name),
                Component::Prefix(_) => return Err(Error::UntrustedPath),
            }
            if forbidden(&current) {
                return Err(Error::UntrustedPath);
            }
            let meta = fs::symlink_metadata(&current).map_err(launch)?;
            if meta.uid() != 0 && meta.uid() != uid {
                return Err(Error::UntrustedPath);
            }
            if meta.is_symlink() {
                let target = fs::read_link(&current).map_err(launch)?;
                current.pop();
                pending = current.join(target).join(parts.as_path());
                continue 'follow;
            }
            if meta.is_dir() {
                if repository_marker(&current)? {
                    return Err(Error::UntrustedPath);
                }
                if meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0 {
                    if purpose != Purpose::Harness {
                        return Err(Error::UntrustedPath);
                    }
                    if !private_group_directory(&current, &meta) {
                        return Err(Error::SharedInstallation);
                    }
                    native_only = true;
                }
            }
        }
        return Ok(Installation {
            path: current,
            native_only,
        });
    }
    Err(Error::UntrustedPath)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn private_group_directory(_: &Path, _: &fs::Metadata) -> bool {
    false
}

// Inspect this exact directory and walk back through open handles. A 0700
// ancestor prevents group traversal. A symlink target needs its own proof.
#[cfg(target_os = "linux")]
fn private_group_directory(path: &Path, expected: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    fn check(path: &Path, expected: &fs::Metadata) -> io::Result<bool> {
        use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let resolve = ResolveFlags::NO_SYMLINKS;
        let mut dir = File::from(openat2(CWD, path, flags, Mode::empty(), resolve)?);
        let opened = dir.metadata()?;
        if (opened.dev(), opened.ino()) != (expected.dev(), expected.ino())
            || opened.uid() != rustix::process::geteuid().as_raw()
            || opened.gid() != rustix::process::getegid().as_raw()
            || opened.mode() & 0o002 != 0
        {
            return Ok(false);
        }
        for _ in path.ancestors().skip(1) {
            dir = File::from(openat2(
                &dir,
                "..",
                flags,
                Mode::empty(),
                resolve | ResolveFlags::NO_XDEV,
            )?);
            let parent = dir.metadata()?;
            if parent.uid() != opened.uid() {
                return Ok(false);
            }
            if parent.mode() & 0o777 == 0o700 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // Missing kernel support and inaccessible parents fail closed.
    check(path, expected).unwrap_or(false)
}

fn native(header: &[u8]) -> bool {
    #[cfg(windows)]
    return header.starts_with(b"MZ");
    #[cfg(target_os = "macos")]
    return matches!(
        header.get(..4),
        Some(b"\xcf\xfa\xed\xfe" | b"\xfe\xed\xfa\xcf" | b"\xca\xfe\xba\xbe" | b"\xca\xfe\xba\xbf")
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    header.starts_with(b"\x7fELF")
}

fn hash_file(path: &Path) -> Result<([u8; 32], Vec<u8>), Error> {
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        // CreateProcess can implicitly dispatch batch files through cmd.exe.
        return Err(Error::UntrustedPath);
    }
    let meta = fs::metadata(path).map_err(launch)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BINARY_BYTES {
        return Err(Error::UntrustedPath);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = rustix::process::geteuid().as_raw();
        if (meta.uid() != 0 && meta.uid() != uid)
            || meta.mode() & 0o111 == 0
            || meta.mode() & 0o6022 != 0
            || (meta.uid() != 0 && meta.nlink() != 1)
        {
            return Err(Error::UntrustedPath);
        }
    }
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        use std::os::unix::fs::MetadataExt;
        // Even if another writer replaces the file with a FIFO after the
        // metadata check, a hash worker must never block opening it.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = File::from(open(path, flags, Mode::empty()).map_err(|e| launch(e.into()))?);
        let opened = file.metadata().map_err(launch)?;
        if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
            return Err(Error::UntrustedPath);
        }
        file
    };
    #[cfg(not(unix))]
    let file = File::open(path).map_err(launch)?;
    let mut file = file.take(meta.len() + 1);
    let mut content = Sha256::new();
    let mut header = Vec::new();
    let mut block = [0u8; 32768];
    loop {
        let count = file.read(&mut block).map_err(launch)?;
        if count == 0 {
            break;
        }
        header.extend_from_slice(&block[..count.min(64 - header.len())]);
        content.update(&block[..count]);
    }
    if file.limit() != 1 {
        return Err(Error::UntrustedPath);
    }
    Ok((content.finalize().into(), header))
}

#[cfg(test)]
mod tests;
