//! Direct, user-operated Claude Code sessions. Only the separate, explicit
//! status command has pipes. Interactive credentials stay in Claude Code.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;

use super::{Error, Program, WORKERS, external_path, inside, launch, repository_marker};
use crate::check::bounded_output;

/// A native terminal action. No caller-provided prompts, command lines or session IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaudeAction {
    /// Let the user complete Claude Code's own interactive login.
    SignIn,
    /// Start an empty interactive session in the approved workspace.
    New,
    /// Show Claude Code's interactive session picker in the approved workspace.
    Resume,
}

/// Optional, per-launch choices. Only validated aliases can reach the native
/// argument list and environment. An empty request leaves Claude Code in control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClaudeSettings {
    model: Option<&'static str>,
    effort: Option<&'static str>,
    disable_subagents: bool,
    subagent_model: Option<&'static str>,
    subagent_effort: Option<&'static str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RequestedSettings {
    model: Option<String>,
    effort: Option<String>,
    subagents: Option<String>,
    subagent_model: Option<String>,
    subagent_effort: Option<String>,
}

// Only references to fixed aliases survive validation. Borrowing text from
// the request would tie the asynchronous launch to the webview message.
impl<'de> Deserialize<'de> for ClaudeSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let requested = RequestedSettings::deserialize(deserializer)?;
        Self::try_from(requested).map_err(serde::de::Error::custom)
    }
}

impl TryFrom<RequestedSettings> for ClaudeSettings {
    type Error = &'static str;

    fn try_from(input: RequestedSettings) -> Result<Self, Self::Error> {
        const MODELS: &[&str] = &["sonnet", "opus", "haiku", "fable"];
        const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
        let choice = |value: Option<String>, allowed: &[&'static str]| {
            value
                .map(|v| {
                    allowed
                        .iter()
                        .copied()
                        .find(|s| *s == v)
                        .ok_or("Unsupported Claude Code setting")
                })
                .transpose()
        };
        let disable_subagents = match input.subagents.as_deref() {
            None | Some("auto") => false,
            Some("off") => true,
            _ => return Err("Unsupported Claude Code subagent setting"),
        };
        if disable_subagents && (input.subagent_model.is_some() || input.subagent_effort.is_some())
        {
            return Err("Remove the subagent defaults when subagents are off");
        }
        Ok(Self {
            model: choice(input.model, MODELS)?,
            effort: choice(input.effort, EFFORTS)?,
            disable_subagents,
            subagent_model: choice(input.subagent_model, MODELS)?,
            subagent_effort: choice(input.subagent_effort, EFFORTS)?,
        })
    }
}

impl ClaudeSettings {
    /// Requested main model alias, if any.
    pub fn model(self) -> Option<&'static str> {
        self.model
    }

    /// Requested main effort level, if any.
    pub fn effort(self) -> Option<&'static str> {
        self.effort
    }

    /// Whether this launch denies Agent and disables dynamic workflows.
    pub fn subagents_disabled(self) -> bool {
        self.disable_subagents
    }

    /// Default for subagents that don't have a more specific model.
    pub fn subagent_model(self) -> Option<&'static str> {
        self.subagent_model
    }

    /// Default for subagents that don't have a more specific effort level.
    pub fn subagent_effort(self) -> Option<&'static str> {
        self.subagent_effort
    }

    fn apply(self, command: &mut Command) {
        if let Some(model) = self.model {
            command.args(["--model", model]);
        }
        if let Some(effort) = self.effort {
            command.args(["--effort", effort]);
        }
        if self.disable_subagents {
            command.args(["--disallowedTools", "Agent"]);
            command.env("CLAUDE_CODE_DISABLE_WORKFLOWS", "1");
        }
        if let Some(model) = self.subagent_model {
            command.env("CLAUDE_CODE_SUBAGENT_MODEL", model);
        }
        if let Some(effort) = self.subagent_effort {
            command.env("CLAUDE_CODE_SUBAGENT_EFFORT", effort);
        }
    }
}

/// Whether a supported terminal launcher is present. This does not start it.
pub fn claude_terminal_available() -> bool {
    #[cfg(target_os = "linux")]
    return linux::terminal().is_ok();
    #[cfg(not(target_os = "linux"))]
    cfg!(windows)
}

impl Program {
    /// Ask the approved CLI about this specific profile. This can refresh a
    /// login. Require explicit user action. A positive report proves neither
    /// billing, organization membership nor the identity of a later session.
    pub async fn claude_signed_in(&self, home: &Path) -> Result<bool, Error> {
        let _permit = WORKERS.try_acquire().map_err(|_| Error::Busy)?;
        let (mut command, home) = self.claude_command(home).await?;
        command.args(["auth", "status"]);
        let output = bounded_output(command, Duration::from_secs(15)).await?;
        signed_in(&output.stdout, output.exit, &home)
    }

    /// Open one user-owned terminal without reading its input or output.
    /// The caller authorizes the executable, workspace, private home and
    /// action, and checks sign-in separately before New or Resume. Success
    /// reports launcher startup only. Closing this app leaves the terminal open.
    pub async fn open_claude(&self, home: &Path, action: ClaudeAction) -> Result<(), Error> {
        self.open_claude_with_settings(home, action, ClaudeSettings::default())
            .await
    }

    /// Open an approved terminal action with validated, session-only options.
    /// Sign-in never accepts session settings.
    pub async fn open_claude_with_settings(
        &self,
        home: &Path,
        action: ClaudeAction,
        settings: ClaudeSettings,
    ) -> Result<(), Error> {
        let _permit = WORKERS.try_acquire().map_err(|_| Error::Busy)?;
        open_terminal(self.interactive_command(home, action, settings).await?).await
    }

    async fn interactive_command(
        &self,
        home: &Path,
        action: ClaudeAction,
        settings: ClaudeSettings,
    ) -> Result<Command, Error> {
        if action == ClaudeAction::SignIn && settings != ClaudeSettings::default() {
            return Err(Error::InvalidRequest);
        }
        let (mut command, _) = self.claude_command(home).await?;
        match action {
            ClaudeAction::SignIn => {
                command.args(["auth", "login"]);
            }
            ClaudeAction::New | ClaudeAction::Resume => {
                command.current_dir(self.workspace());
                settings.apply(&mut command);
                if action == ClaudeAction::Resume {
                    command.arg("--resume");
                }
            }
        };
        Ok(command)
    }

    async fn claude_command(&self, home: &Path) -> Result<(Command, PathBuf), Error> {
        let mut command = self.command().await?;
        let home = external_path(home, &self.boundary)?;
        if !home.is_dir()
            || inside(&self.workspace, &home)
            || inside(&self.binary, &home)
            || self
                .interpreter
                .as_ref()
                .is_some_and(|path| inside(path, &home))
        {
            return Err(Error::UntrustedPath);
        }
        for dir in home.ancestors() {
            if repository_marker(dir)? {
                return Err(Error::UntrustedPath);
            }
        }
        // Never inspect, copy or rewrite auth files. Console profiles use
        // their own directory independent of the claude.ai configuration.
        command
            .current_dir(&home)
            .env("HOME", &home)
            .env("CLAUDE_CONFIG_DIR", &home)
            .env("ANTHROPIC_CONFIG_DIR", home.join(".config/anthropic"));
        #[cfg(windows)]
        for key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
            command.env(key, &home);
        }
        Ok((command, home))
    }
}

// Deserialize only these fields. In particular, do not return the account,
// organization or untrusted diagnostics to the application or to logs.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    logged_in: bool,
    auth_method: String,
    config_directory: PathBuf,
    api_provider: Option<String>,
    api_key_source: Option<String>,
}

fn signed_in(stdout: &[u8], exit: Option<i32>, home: &Path) -> Result<bool, Error> {
    if !matches!(exit, Some(0 | 1)) {
        return Err(Error::Exited(exit));
    }
    let status: Status = serde_json::from_slice(stdout).map_err(|_| Error::InvalidResponse)?;
    if status.config_directory.as_os_str() != home.as_os_str()
        || status.logged_in != (exit == Some(0))
    {
        return Err(Error::InvalidResponse);
    }
    Ok(status.logged_in
        && status.auth_method == "claude.ai"
        && matches!(status.api_provider.as_deref(), None | Some("firstParty"))
        && matches!(status.api_key_source.as_deref(), None | Some("none")))
}

#[cfg(any(target_os = "linux", windows))]
async fn open_terminal(command: Command) -> Result<(), Error> {
    use process_wrap::tokio::CommandWrap;

    #[cfg(target_os = "linux")]
    let mut launcher = {
        let mut launcher = CommandWrap::from(linux::wrap(command, linux::terminal()?)?);
        launcher.wrap(process_wrap::tokio::ProcessSession);
        launcher
    };
    #[cfg(windows)]
    let mut launcher = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;
        let mut command = command;
        command
            .as_std_mut()
            .inherit_handles(false)
            .creation_flags(CREATE_NEW_CONSOLE);
        CommandWrap::from(command)
    };

    let mut child = launcher.spawn().map_err(launch)?;
    // Report an immediate launcher failure, then leave the session to the
    // user. Never tie its lifetime to a supervisor kill-on-drop guard.
    match tokio::time::timeout(Duration::from_millis(250), child.wait()).await {
        Ok(result) => {
            let status = result.map_err(launch)?;
            if !status.success() {
                return Err(Error::Exited(status.code()));
            }
        }
        Err(_) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", windows)))]
async fn open_terminal(_: Command) -> Result<(), Error> {
    Err(launch(std::io::ErrorKind::Unsupported.into()))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::os::unix::fs::MetadataExt;
    use std::process::Stdio;

    use super::{Command, Error, Path};
    use crate::clean_command;
    use crate::program::login_display;

    const ENV: &str = "/usr/bin/env";

    fn system_binary(path: &str) -> bool {
        // Distributions may link /usr/bin/env into their coreutils package.
        let Ok(resolved) = std::fs::canonicalize(path) else {
            return false;
        };
        resolved.starts_with("/usr")
            && resolved.ancestors().all(|dir| {
                std::fs::symlink_metadata(dir).is_ok_and(|meta| {
                    meta.uid() == 0
                        && meta.mode() & 0o022 == 0
                        && (dir != resolved
                            || meta.is_file()
                                && meta.mode() & 0o6000 == 0
                                && meta.mode() & 0o111 != 0)
                })
            })
    }

    pub(super) fn terminal() -> Result<Command, Error> {
        if !system_binary(ENV) {
            return Err(Error::Environment);
        }
        select(
            |key| std::env::var(key).ok(),
            system_binary,
            Path::new("/run/systemd/system").is_dir() && system_binary("/usr/bin/systemd-run"),
        )
    }

    pub(super) fn select(
        get: impl Fn(&str) -> Option<String>,
        installed: impl Fn(&str) -> bool,
        needs_user_bus: bool,
    ) -> Result<Command, Error> {
        for (path, flags) in [
            ("/usr/bin/ptyxis", &["--standalone", "--"][..]),
            ("/usr/bin/gnome-terminal", &["--window", "--"]),
            ("/usr/bin/xterm", &["-e"]),
        ] {
            if !installed(path) {
                continue;
            }
            let mut terminal = clean_command(path)?;
            if !login_display(&mut terminal, &get) {
                return Err(Error::Environment);
            }
            let has = |name: &str| {
                terminal
                    .as_std()
                    .get_envs()
                    .any(|(key, value)| key == name && value.is_some())
            };
            // Ptyxis can start a window yet fail its systemd scope without a
            // user runtime. Do not report that empty window as a handoff.
            if path == "/usr/bin/ptyxis" && needs_user_bus && !has("XDG_RUNTIME_DIR")
                || path == "/usr/bin/xterm" && !has("DISPLAY")
            {
                continue;
            }
            if !has("WAYLAND_DISPLAY") {
                terminal.env("GDK_BACKEND", "x11");
            }
            terminal.args(flags);
            return Ok(terminal);
        }
        Err(Error::Environment)
    }

    pub(super) fn wrap(mut command: Command, mut terminal: Command) -> Result<Command, Error> {
        // A terminal server may have an independent environment and cwd.
        // Reset both again inside the terminal using argv, never shell text.
        login_display(&mut command, |key| std::env::var(key).ok());
        command.env("TERM", "xterm-256color").env("LANG", "C.UTF-8");
        let inner = command.as_std();
        let cwd = inner.get_current_dir().ok_or(Error::UntrustedPath)?;
        let home = inner
            .get_envs()
            .find_map(|(k, v)| if k == "HOME" { v } else { None })
            .ok_or(Error::Environment)?;
        if !Path::new(inner.get_program()).is_absolute()
            || inner.get_program().as_encoded_bytes().contains(&b'=')
        {
            return Err(Error::UntrustedPath);
        }
        terminal
            .current_dir(home)
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .env("GSETTINGS_BACKEND", "memory")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([ENV, "-i", "-C"])
            .arg(cwd)
            .arg("--");
        for (key, value) in inner.get_envs() {
            if let Some(value) = value {
                let mut pair = key.to_owned();
                pair.push("=");
                pair.push(value);
                terminal.arg(pair);
            }
        }
        terminal.arg(inner.get_program()).args(inner.get_args());
        Ok(terminal)
    }
}

#[cfg(test)]
mod tests;
