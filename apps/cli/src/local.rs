//! CLI vocabulary for the durable runtime. Domain operations stay in the daemon.

use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use anyhow::Result;
use clap::Subcommand;
use superquinch_core::{InputError, ProfileId, Text};
use superquinch_ipc::DataDir;
use superquinch_protocol::{Call, Fault, PAGE_LIMIT, Reply, RequestKey, SessionRef, TaskRef};

use crate::client::{self, Failure};

#[derive(Subcommand)]
pub(super) enum Command {
    /// Manage this user's persistent local service.
    #[command(subcommand)]
    Daemon(Daemon),
    /// Register or list local provider profiles.
    #[command(subcommand)]
    Profile(Profile),
    /// Create, inspect or cancel durable sessions.
    #[command(subcommand)]
    Session(Session),
    /// Listen for or answer a single attempt-bound permission request.
    #[command(subcommand)]
    Approval(Approval),
    /// Exchange messages between authorized sessions.
    #[command(subcommand)]
    Message(Message),
    /// Assign work, execute an assignment or retrieve its result.
    #[command(subcommand)]
    Task(Task),
}

#[derive(Subcommand)]
pub(super) enum Daemon {
    /// Start an independent daemon and confirm its identity and readiness.
    Start,
    /// Show the responding process ID, counts and latest event cursor.
    Status,
    /// Run in the foreground until stopped or interrupted.
    Run,
    /// Drain admitted work and close the daemon.
    Stop,
}

#[derive(Subcommand)]
pub(super) enum Profile {
    /// Register a provider under a unique local label.
    Register {
        name: String,
        #[arg(long, default_value = "fake")]
        provider: String,
    },
    /// Probe a trusted binary from private providers.json and report its version and pin.
    Discover { name: String },
    /// List native sessions reported for this exact provider workspace.
    Sessions { name: String },
    /// List registered labels and their provider.
    List,
}

#[derive(Subcommand)]
pub(super) enum Session {
    /// Create a root or a child in the named provider profile.
    Create {
        profile: String,
        #[arg(long)]
        parent: Option<SessionRef>,
    },
    /// Inspect live evidence or the last durable native observation.
    Inspect { session: SessionRef },
    /// Request provider interruption. Read the task result for confirmation.
    Interrupt { session: SessionRef, task: TaskRef },
    /// Steer an active provider turn where supported. Do not retry on transport loss.
    Steer {
        session: SessionRef,
        task: TaskRef,
        text: String,
    },
    /// List sessions, parents, assignments and queued message counts.
    List,
    /// Cancel a session and its descendants.
    Cancel { session: SessionRef },
    /// Read one page of events, optionally filtered to a session.
    History {
        session: Option<SessionRef>,
        /// Exclusive event cursor from a previous page.
        #[arg(long, default_value_t = 0)]
        after: u64,
        /// Maximum events in this page (1–128).
        #[arg(long, default_value_t = PAGE_LIMIT)]
        limit: u32,
    },
}

#[derive(Subcommand)]
pub(super) enum Approval {
    /// Wait up to 30 seconds for one request. Run before task execution.
    Watch { session: SessionRef },
    /// Approve this exact action once. It may execute outside the provider sandbox.
    Allow {
        session: SessionRef,
        id: RequestKey,
        digest: String,
    },
    /// Refuse this exact action.
    Deny {
        session: SessionRef,
        id: RequestKey,
        digest: String,
    },
}

#[derive(Subcommand)]
pub(super) enum Message {
    /// Queue text for the recipient's next turn. Avoid secrets in command arguments.
    Send {
        from: SessionRef,
        to: SessionRef,
        body: String,
    },
}

#[derive(Subcommand)]
pub(super) enum Task {
    /// Assign one instruction to an idle session.
    Assign {
        session: SessionRef,
        instruction: String,
    },
    /// Execute the assignment owned by this session.
    Execute { session: SessionRef, task: TaskRef },
    /// Read a completed task without repeating it.
    Result { task: TaskRef },
}

enum Action {
    Start,
    Run,
    Rpc(Call),
}

fn invalid(error: InputError) -> Fault {
    Fault {
        code: -32602,
        message: error.to_string(),
    }
}

impl Command {
    fn action(self, supplied: Option<RequestKey>) -> Result<Action, Fault> {
        let key = || supplied.unwrap_or_else(RequestKey::generate);
        let action = match self {
            Self::Daemon(Daemon::Start) => Action::Start,
            Self::Daemon(Daemon::Run) => Action::Run,
            Self::Daemon(Daemon::Status) => Action::Rpc(Call::Status {}),
            Self::Daemon(Daemon::Stop) => Action::Rpc(Call::Stop {}),
            Self::Profile(Profile::Discover { name }) => Action::Rpc(Call::Discover {
                profile: ProfileId::new(name).map_err(invalid)?,
            }),
            Self::Profile(Profile::Sessions { name }) => Action::Rpc(Call::NativeList {
                profile: ProfileId::new(name).map_err(invalid)?,
            }),
            Self::Session(Session::Inspect { session }) => Action::Rpc(Call::Inspect { session }),
            Self::Session(Session::Interrupt { session, task }) => {
                Action::Rpc(Call::Interrupt { session, task })
            }
            Self::Session(Session::Steer {
                session,
                task,
                text,
            }) => Action::Rpc(Call::Steer {
                session,
                task,
                text: Text::new(text).map_err(invalid)?,
            }),
            Self::Approval(Approval::Watch { session }) => Action::Rpc(Call::Watch { session }),
            Self::Approval(Approval::Allow {
                session,
                id,
                digest,
            }) => Action::Rpc(Call::Decide {
                session,
                id,
                digest,
                allow: true,
            }),
            Self::Approval(Approval::Deny {
                session,
                id,
                digest,
            }) => Action::Rpc(Call::Decide {
                session,
                id,
                digest,
                allow: false,
            }),
            Self::Profile(Profile::List) => Action::Rpc(Call::Profiles {}),
            Self::Profile(Profile::Register { name, provider }) => {
                let profile = ProfileId::new(name).map_err(invalid)?;
                ProfileId::new(provider.clone())
                    .map_err(|_| Fault::new(-32602, "Invalid provider name"))?;
                Action::Rpc(Call::Register {
                    key: key(),
                    profile,
                    provider,
                })
            }
            Self::Session(Session::Create { profile, parent }) => Action::Rpc(Call::Create {
                key: key(),
                profile: ProfileId::new(profile).map_err(invalid)?,
                parent,
            }),
            Self::Session(Session::List) => Action::Rpc(Call::Sessions {}),
            Self::Session(Session::Cancel { session }) => Action::Rpc(Call::Cancel {
                key: key(),
                session,
            }),
            Self::Session(Session::History {
                session,
                after,
                limit,
            }) => {
                if !(1..=PAGE_LIMIT).contains(&limit) {
                    return Err(Fault::new(
                        -32602,
                        "History limit must be between 1 and 128",
                    ));
                }
                Action::Rpc(Call::History {
                    session,
                    after,
                    limit,
                })
            }
            Self::Message(Message::Send { from, to, body }) => Action::Rpc(Call::Send {
                key: key(),
                from,
                to,
                body: Text::new(body).map_err(invalid)?,
            }),
            Self::Task(Task::Assign {
                session,
                instruction,
            }) => Action::Rpc(Call::Assign {
                key: key(),
                session,
                instruction: Text::new(instruction).map_err(invalid)?,
            }),
            Self::Task(Task::Execute { session, task }) => Action::Rpc(Call::Execute {
                key: key(),
                session,
                task,
            }),
            Self::Task(Task::Result { task }) => Action::Rpc(Call::Result { task }),
        };
        if supplied.is_some() && !matches!(&action, Action::Rpc(call) if call.key().is_some()) {
            return Err(Fault::new(
                -32602,
                "--key is only valid for durable mutations",
            ));
        }
        Ok(action)
    }
}

fn default_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let root = std::env::home_dir().map(|home| home.join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let root = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/state")));
    root.filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("superquinch"))
}

async fn dispatch(
    command: Command,
    directory: Option<PathBuf>,
    key: Option<RequestKey>,
) -> Result<Option<Reply>, Failure> {
    // Validate all arguments before creating directories or contacting the daemon.
    let action = command.action(key)?;
    let path = directory
        .or_else(default_directory)
        .ok_or_else(|| Fault::new(-32093, "Cannot locate private state. Specify --data-dir"))?;
    let data = DataDir::open(&path).map_err(|_| Fault::new(
        -32093,
        "Cannot open private state. Use an absolute, owner-only --data-dir with trusted ancestors",
    ))?;
    match action {
        Action::Start => Ok(Some(client::start(&data).await?)),
        Action::Rpc(call) => Ok(Some(client::request(&data, call).await?)),
        Action::Run => {
            superquinch_daemon::run(&data).await.map_err(|_| {
                Fault::new(
                    -32094,
                    "Daemon failed. Check for another instance and verify private storage",
                )
            })?;
            Ok(None)
        }
    }
}

pub(super) async fn run(
    command: Command,
    dir: Option<PathBuf>,
    key: Option<RequestKey>,
    json: bool,
) -> Result<ExitCode> {
    match dispatch(command, dir, key).await {
        Ok(Some(reply)) => {
            let mut out = io::stdout().lock();
            if json {
                serde_json::to_writer(&mut out, &reply)?;
                writeln!(out)?;
            } else {
                render(&mut out, reply)?;
            }
            out.flush()?;
        }
        Ok(None) => {}
        Err(error) => return failure(json, error),
    }
    Ok(ExitCode::SUCCESS)
}

pub(super) fn failure(json: bool, error: impl Into<Failure>) -> Result<ExitCode> {
    let mut err = io::stderr().lock();
    let error = error.into();
    if json {
        serde_json::to_writer(&mut err, &error)?;
        writeln!(err)?;
    } else {
        writeln!(err, "{}", error.fault)?;
        if let Some(key) = error.request_key {
            writeln!(
                err,
                "Outcome unknown. Retry the same command with --key {key}"
            )?;
        }
    }
    Ok(ExitCode::FAILURE)
}

fn render(out: &mut impl Write, reply: Reply) -> Result<()> {
    match reply {
        Reply::Status {
            pid,
            cursor,
            sessions,
            profiles,
        } => writeln!(
            out,
            "Daemon running (PID {pid}) · {profiles} profiles · {sessions} sessions · cursor {cursor}"
        )?,
        Reply::Stopping {} => writeln!(out, "Daemon stopped")?,
        Reply::Profiles { adapters, .. } => {
            for (name, provider) in adapters {
                writeln!(out, "{name}  {}", provider.escape_default())?;
            }
        }
        Reply::ProviderCompleted { task, output } => {
            writeln!(out, "Completed task {task}")?;
            writeln!(out, "{}", output.escape_default())?;
        }
        Reply::Approval { challenge } => {
            writeln!(
                out,
                "Review the exact action. Allowing it may execute outside the provider sandbox."
            )?;
            writeln!(
                out,
                "{}",
                serde_json::to_string(&challenge)?.escape_default()
            )?;
            writeln!(
                out,
                "One use only. Run superquinch approval <allow|deny> {} {} {}",
                challenge.session, challenge.id, challenge.digest
            )?;
        }
        reply @ (Reply::Discovered { .. }
        | Reply::NativeSessions { .. }
        | Reply::Inspection { .. }
        | Reply::Steered { .. }
        | Reply::InterruptRequested { .. }
        | Reply::Decided { .. }) => {
            writeln!(out, "{}", serde_json::to_string_pretty(&reply)?)?;
        }
        Reply::Registered { profile, provider } => writeln!(
            out,
            "Registered {profile} with {}",
            provider.escape_default()
        )?,
        Reply::Sessions { sessions } => {
            writeln!(out, "{} sessions", sessions.len())?;
            for session in sessions {
                write!(
                    out,
                    "{}  {}  {:?}  queued={}",
                    session.id, session.profile, session.state, session.queued
                )?;
                if let Some(parent) = session.parent {
                    write!(out, "  parent={parent}")?;
                }
                if let Some(task) = session.task {
                    write!(out, "  task={task}")?;
                }
                writeln!(out)?;
            }
        }
        Reply::Created { session } => writeln!(out, "Created session {session}")?,
        Reply::Cancelled { session } => writeln!(out, "Cancelled session {session}")?,
        Reply::History { events, next, head } => {
            for event in events {
                writeln!(
                    out,
                    "{}  {}",
                    event.cursor,
                    serde_json::to_string(&event.change)?
                )?;
            }
            writeln!(out, "Next cursor {next} · head {head}")?;
        }
        Reply::Sent { message } => writeln!(out, "Queued message {message}")?,
        Reply::Assigned { task } => writeln!(out, "Assigned task {task}")?,
        Reply::Completed {
            task,
            output,
            acknowledged_through,
        } => {
            writeln!(out, "Completed task {task}")?;
            if let Some(message) = acknowledged_through {
                writeln!(out, "Acknowledged through message {message}")?;
            }
            writeln!(out, "{}", output.as_str().escape_default())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;

    fn action(args: &[&str]) -> Result<Action, Fault> {
        let cli =
            crate::Cli::try_parse_from(std::iter::once("superquinch").chain(args.iter().copied()))
                .unwrap();
        let crate::Command::Local(command) = cli.command else {
            panic!("expected local command");
        };
        command.action(cli.key)
    }

    #[test]
    fn explicit_keys_are_for_mutations_only_and_defaults_are_fresh() {
        let key = RequestKey::generate();
        let Action::Rpc(explicit) = action(&[
            "--json",
            "profile",
            "register",
            "work",
            "--key",
            &key.to_string(),
        ])
        .unwrap() else {
            panic!("expected mutation")
        };
        assert_eq!(explicit.key(), Some(key));
        let automatic = || {
            let Action::Rpc(call) = action(&["profile", "register", "work"]).unwrap() else {
                panic!("expected mutation");
            };
            call.key().unwrap()
        };
        assert_ne!(automatic(), automatic());
        for [group, command] in [
            ["daemon", "start"],
            ["daemon", "run"],
            ["daemon", "stop"],
            ["daemon", "status"],
            ["session", "list"],
            ["profile", "list"],
        ] {
            assert!(matches!(
                action(&["--key", &key.to_string(), group, command]),
                Err(Fault { code: -32602, .. })
            ));
        }
    }

    #[test]
    fn history_has_validated_pagination_and_optional_filter() {
        let session = SessionRef::generate();
        let page = action(&[
            "session",
            "history",
            &session.to_string(),
            "--after",
            "12",
            "--limit",
            "4",
        ]);
        assert!(matches!(page, Ok(Action::Rpc(Call::History {
            session: Some(id), after: 12, limit: 4,
        })) if id == session));
        assert!(matches!(
            action(&["session", "history"]),
            Ok(Action::Rpc(Call::History {
                session: None,
                after: 0,
                limit: PAGE_LIMIT,
            }))
        ));
        for invalid in ["0", "129"] {
            assert!(matches!(
                action(&["session", "history", "--limit", invalid]),
                Err(Fault { code: -32602, .. })
            ));
        }
    }

    #[test]
    fn the_process_worker_is_hidden_and_takes_no_payload_argument() {
        let mut cli = crate::Cli::command();
        cli.clone().debug_assert();
        assert!(!cli.render_long_help().to_string().contains("__worker"));
        assert!(crate::Cli::try_parse_from(["superquinch", "__worker", "payload"]).is_err());
    }

    #[test]
    fn human_output_cannot_replay_task_control_sequences() {
        let output = Text::new("hello\x1b[2J\nfake line\r\u{009b}m").unwrap();
        let mut buffer = Vec::new();
        render(
            &mut buffer,
            Reply::Completed {
                task: TaskRef::generate(),
                output,
                acknowledged_through: None,
            },
        )
        .unwrap();
        let rendered = String::from_utf8(buffer).unwrap();
        assert_eq!(rendered.lines().count(), 2);
        assert!(!rendered.chars().any(|c| c != '\n' && c.is_control()));
    }
}
