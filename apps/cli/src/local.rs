//! CLI vocabulary for the durable runtime. Domain operations stay in the daemon.

mod memory;
mod workspace;

use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use anyhow::Result;
use clap::Subcommand;
use superquinch_core::{InputError, ProfileId, Text};
use superquinch_ipc::DataDir;
use superquinch_protocol::{
    Call, Fault, MAX_FRAME, MessageRef, PAGE_LIMIT, PlanRef, PlanSpec, Reply, Request, RequestKey,
    RpcId, SessionRef, TaskRef, TaskState,
};

use crate::client::{self, Failure};
use superquinch_client::default_directory;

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
    /// Submit and follow a graph of dependent tasks.
    #[command(subcommand)]
    Plan(Plan),
    /// Store, retrieve and attach scoped knowledge.
    #[command(subcommand)]
    Memory(memory::Memory),
    /// Reserve, inspect and verify a task's isolated Git worktree on Unix.
    #[command(subcommand)]
    Workspace(workspace::Workspace),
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
    /// Authorize one direction of communication between two sessions.
    Grant {
        from: SessionRef,
        to: SessionRef,
        /// Explicitly allow delivery between different provider profiles.
        #[arg(long)]
        cross_profile: bool,
        #[command(flatten)]
        lifetime: Lifetime,
    },
    /// Withdraw a directional grant.
    Revoke { from: SessionRef, to: SessionRef },
    /// Inspect grants and their expiration times.
    Grants,
    /// Queue the same text for each selected recipient. Repeat --to for each one.
    Broadcast {
        from: SessionRef,
        #[arg(long, required = true, value_name = "SESSION")]
        to: Vec<SessionRef>,
        #[command(flatten)]
        lifetime: Lifetime,
        body: String,
    },
    /// Inspect delivery evidence for a single message.
    Status { message: MessageRef },
}

#[derive(clap::Args)]
pub(super) struct Lifetime {
    /// Time to live, in seconds (1–86400).
    #[arg(long, value_name = "SECONDS", default_value_t = 3600, value_parser = clap::value_parser!(u64).range(1..=86400))]
    ttl: u64,
}

#[derive(Subcommand)]
pub(super) enum Plan {
    /// Submit a JSON plan from a regular file or - for stdin (64 KiB maximum).
    Submit {
        file: PathBuf,
        /// Reserve sessions without launching work. The plan deadline starts immediately.
        #[arg(long)]
        paused: bool,
    },
    /// Block new attempts across the plan. Running work and deadlines continue.
    Pause {
        plan: PlanRef,
        /// Use view.control.revision from plan show.
        #[arg(long)]
        revision: u16,
    },
    /// Allow new attempts again. Eligible work may start immediately.
    Resume {
        plan: PlanRef,
        /// Use view.control.revision from plan show.
        #[arg(long)]
        revision: u16,
    },
    /// List submitted plans.
    List,
    /// Show dependencies, current task states and attempt IDs.
    Show { plan: PlanRef },
    /// Poll until the plan ends. Nonzero exit for incomplete work or timeout.
    Wait {
        plan: PlanRef,
        /// Stop waiting after this many seconds without cancelling any work.
        #[arg(long, value_name = "SECONDS", default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..=3600))]
        timeout: u64,
    },
    /// Request cancellation of the plan or one named task.
    Cancel {
        plan: PlanRef,
        #[arg(long)]
        label: Option<String>,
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
    Wait { plan: PlanRef, timeout: Duration },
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
            Self::Approval(Approval::Watch { session }) => Action::Rpc(Call::Watch {
                session,
                listener: None,
            }),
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
            Self::Message(message) => Action::Rpc(message.call(key)?),
            Self::Plan(plan) => plan.action(key)?,
            Self::Memory(memory) => Action::Rpc(memory.call(key)?),
            Self::Workspace(workspace) => Action::Rpc(bounded_rpc(workspace.call(key)?)?),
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

impl Message {
    fn call(self, key: impl FnOnce() -> RequestKey) -> Result<Call, Fault> {
        Ok(match self {
            Self::Send { from, to, body } => Call::Send {
                key: key(),
                from,
                to,
                body: Text::new(body).map_err(invalid)?,
            },
            Self::Grant {
                from,
                to,
                cross_profile,
                lifetime,
            } => Call::Grant {
                key: key(),
                from,
                to,
                cross_profile,
                ttl_secs: lifetime.ttl,
            },
            Self::Revoke { from, to } => Call::Revoke {
                key: key(),
                from,
                to,
            },
            Self::Grants => Call::Grants {},
            Self::Broadcast {
                from,
                to,
                lifetime,
                body,
            } => Call::Broadcast {
                key: key(),
                from,
                recipients: to,
                body: Text::new(body).map_err(invalid)?,
                ttl_secs: lifetime.ttl,
            },
            Self::Status { message } => Call::MessageStatus { message },
        })
    }
}

impl Plan {
    fn action(self, key: impl FnOnce() -> RequestKey) -> Result<Action, Fault> {
        Ok(match self {
            Self::Submit { file, paused } => Action::Rpc(submit(key(), &file, paused)?),
            Self::Pause { plan, revision } | Self::Resume { plan, revision } => {
                Action::Rpc(Call::ControlPlan {
                    key: key(),
                    plan,
                    revision,
                    paused: matches!(self, Self::Pause { .. }),
                    guard: None,
                })
            }
            Self::List => Action::Rpc(Call::Plans {}),
            Self::Show { plan } => Action::Rpc(Call::Plan { plan }),
            Self::Wait { plan, timeout } => Action::Wait {
                plan,
                timeout: Duration::from_secs(timeout),
            },
            Self::Cancel { plan, label } => Action::Rpc(Call::CancelPlan {
                key: key(),
                plan,
                label,
            }),
        })
    }
}

fn submit(key: RequestKey, file: &Path, paused: bool) -> Result<Call, Fault> {
    let spec = if file == Path::new("-") {
        read_plan(io::stdin().lock())?
    } else {
        let file = open_plan(file).map_err(|_| unreadable_plan())?;
        if !file.metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(unreadable_plan());
        }
        read_plan(file)?
    };
    bounded_rpc(if paused {
        Call::PreparePlan { key, spec }
    } else {
        Call::Submit { key, spec }
    })
}

// Defaulted plan fields or repeated workspace claims can overflow the wire
// limit. Size the real envelope with a UUID matching the client's ID width.
fn bounded_rpc(call: Call) -> Result<Call, Fault> {
    let id = call.key().unwrap_or_else(RequestKey::generate);
    let request = Request::new(RpcId::String(id.to_string()), call);
    if serde_json::to_vec(&request)
        .map_err(|_| Fault::internal())?
        .len()
        > MAX_FRAME
    {
        return Err(Fault::new(
            -32602,
            "Encoded request exceeds the 64 KiB RPC limit",
        ));
    }
    Ok(request.call)
}

fn unreadable_plan() -> Fault {
    Fault::new(
        -32602,
        "Cannot read plan. Use a regular file without symbolic links or - for stdin",
    )
}

fn read_plan(source: impl Read) -> Result<Box<PlanSpec>, Fault> {
    let mut bytes = Vec::new();
    source
        .take(MAX_FRAME as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable_plan())?;
    if bytes.len() > MAX_FRAME {
        return Err(Fault::new(-32602, "Plan input exceeds 64 KiB"));
    }
    // Deserialize into the strict wire types directly. A generic JSON object
    // would silently collapse repeated keys. Never echo input in diagnostics.
    let spec = serde_json::from_slice(&bytes).map_err(|error| Fault {
        code: -32602,
        message: format!(
            "Invalid plan JSON at line {}, column {}",
            error.line(),
            error.column()
        ),
    })?;
    // Serde also accepts positional arrays for named structs. Check the
    // bounded input's shape separately so only named JSON objects pass.
    let shape: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| Fault::invalid_params())?;
    if !superquinch_protocol::named_plan(&shape) {
        return Err(Fault::new(
            -32602,
            "Plan, tasks and limits must use named JSON fields",
        ));
    }
    Ok(spec)
}

#[cfg(unix)]
fn open_plan(path: &Path) -> io::Result<File> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
    let invalid = io::ErrorKind::InvalidInput;
    let name = path.file_name().ok_or(invalid)?;
    let mut directory = File::open(if path.is_absolute() { "/" } else { "." })?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    for component in path.parent().ok_or(invalid)?.components() {
        if matches!(component, Component::RootDir | Component::CurDir) {
            continue;
        }
        directory = File::from(openat(
            &directory,
            component.as_os_str(),
            flags | OFlags::DIRECTORY,
            Mode::empty(),
        )?);
    }
    let info = statat(&directory, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(info.st_mode) != FileType::RegularFile {
        return Err(invalid.into());
    }
    Ok(File::from(openat(
        &directory,
        name,
        flags | OFlags::NOCTTY,
        Mode::empty(),
    )?))
}

#[cfg(windows)]
fn open_plan(path: &Path) -> io::Result<File> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Prefix;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    let path = std::env::current_dir()?.join(path);
    let invalid = io::ErrorKind::InvalidInput;
    if !path.is_absolute()
        || !matches!(path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return Err(invalid.into());
    }
    for component in path.components() {
        if let Component::Normal(name) = component {
            let name = name.to_string_lossy();
            let stem = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            let serial = stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"));
            if name.contains(':')
                || name.ends_with(['.', ' '])
                || matches!(
                    stem.as_str(),
                    "CON" | "CONIN$" | "CONOUT$" | "PRN" | "AUX" | "NUL"
                )
                || serial.is_some_and(|s| s.chars().count() == 1 && s.chars().all(char::is_numeric))
            {
                return Err(invalid.into());
            }
        }
    }
    // Deny rename and deletion while opening each subsequent component.
    let mut pinned = Vec::new();
    for dir in path
        .parent()
        .ok_or(invalid)?
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let handle = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)?;
        let meta = handle.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid.into());
        }
        pinned.push(handle);
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid.into());
    }
    Ok(file)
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
        Action::Wait { plan, timeout } => Ok(Some(wait_plan(&data, plan, timeout).await?)),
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

async fn wait_plan(data: &DataDir, plan: PlanRef, timeout: Duration) -> Result<Reply, Failure> {
    // Poll only the view. A timeout or disconnect can never resubmit a plan.
    tokio::time::timeout(timeout, async {
        let mut delay = Duration::from_millis(50);
        loop {
            let reply = client::request(data, Call::Plan { plan }).await?;
            if matches!(&reply, Reply::Plan { view, .. } if view.done) {
                return Ok(reply);
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(1));
        }
    })
    .await
    .unwrap_or_else(|_| {
        Err(Fault::new(
            -32091,
            "Plan wait timed out. No cancellation requested. Run plan show to inspect progress",
        )
        .into())
    })
}

pub(super) async fn run(
    command: Command,
    dir: Option<PathBuf>,
    key: Option<RequestKey>,
    json: bool,
) -> Result<ExitCode> {
    let waiting = matches!(&command, Command::Plan(Plan::Wait { .. }));
    let checking = matches!(&command, Command::Workspace(workspace::Workspace::Check(_)));
    match dispatch(command, dir, key).await {
        Ok(Some(reply)) => {
            let incomplete = (waiting
                && matches!(&reply, Reply::Plan {view, ..}
                if view.tasks.iter().any(|task| task.state != TaskState::Completed)))
                || (checking && matches!(&reply, Reply::Checked {evidence,..} if !evidence.passed));
            let mut out = io::stdout().lock();
            if json {
                write_json_line(&mut out, &serde_json::to_string(&reply)?)?;
            } else {
                render(&mut out, reply)?;
            }
            out.flush()?;
            if incomplete {
                return Ok(ExitCode::FAILURE);
            }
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

// JSON escapes ASCII controls but preserves C1 terminal controls and Unicode
// direction overrides. Escape them as JSON so replies still round-trip.
fn write_json_line(out: &mut impl Write, raw: &str) -> io::Result<()> {
    let mut start = 0;
    for (i, c) in raw.char_indices() {
        if (c != '\n' && c.is_control())
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            out.write_all(&raw.as_bytes()[start..i])?;
            write!(out, "\\u{:04x}", u32::from(c))?;
            start = i + c.len_utf8();
        }
    }
    out.write_all(&raw.as_bytes()[start..])?;
    writeln!(out)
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
        Reply::ProviderCompleted {
            task,
            output,
            subagents,
        } => {
            if let Some(report) = subagents
                && let Some(required) = report.required
                && report.completed < required
            {
                writeln!(
                    out,
                    "Task {task} · subagents incomplete ({} of {required} completed)",
                    report.completed
                )?;
            } else {
                writeln!(out, "Completed task {task}")?;
            }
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
        | Reply::ChatAccepted { .. }
        | Reply::ChatWithdrawn { .. }
        | Reply::Chats { .. }
        | Reply::ChatPage { .. }
        | Reply::Monitor { .. }
        | Reply::EditorActivity { .. }
        | Reply::EditorReady { .. }
        | Reply::EditorPage { .. }
        | Reply::EditorEntry { .. }
        | Reply::EditorObjective { .. }
        | Reply::Repository { .. }
        | Reply::Workspace { .. }
        | Reply::Workspaces { .. }
        | Reply::WorkspaceReport { .. }
        | Reply::WorkspaceDiff { .. }
        | Reply::Integration { .. }
        | Reply::Checked { .. }
        | Reply::Evidence { .. }
        | Reply::MemoryBound { .. }
        | Reply::Remembered { .. }
        | Reply::Recalled { .. }
        | Reply::Compacted { .. }
        | Reply::MemoryGranted { .. }
        | Reply::MemoryRevoked { .. }
        | Reply::Forgotten { .. }
        | Reply::Attached { .. }
        | Reply::Reindexed { .. }
        | Reply::Memories { .. }
        | Reply::Submitted { .. }
        | Reply::Plans { .. }
        | Reply::Plan { .. }
        | Reply::PlanControlled { .. }
        | Reply::PlanCancelled { .. }
        | Reply::Granted { .. }
        | Reply::Revoked { .. }
        | Reply::Grants { .. }
        | Reply::Broadcast { .. }
        | Reply::Delivery { .. }
        | Reply::NativeSessions { .. }
        | Reply::Inspection { .. }
        | Reply::Steered { .. }
        | Reply::InterruptRequested { .. }
        | Reply::Decided { .. }) => write_json_line(out, &serde_json::to_string_pretty(&reply)?)?,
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
                write!(out, "{}  ", event.cursor)?;
                write_json_line(out, &serde_json::to_string(&event.change)?)?;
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
            ["message", "grants"],
            ["plan", "list"],
        ] {
            assert!(matches!(
                action(&["--key", &key.to_string(), group, command]),
                Err(Fault { code: -32602, .. })
            ));
        }
    }

    #[test]
    fn plan_input_is_bounded_and_strict_before_any_ipc() {
        let mut exact = br#"{"tasks":[]}"#.to_vec();
        exact.resize(MAX_FRAME, b' ');
        assert!(read_plan(exact.as_slice()).unwrap().tasks.is_empty());
        exact.push(b' ');
        assert_eq!(read_plan(exact.as_slice()).unwrap_err().code, -32602);
        for invalid in [
            r#"{"tasks":[],"tasks":[]}"#,
            r#"[[]]"#,
            r#"{"tasks":[],"limits":[]}"#,
            r#"{"tasks":[["x","s","count"]]}"#,
            r#"{"tasks":[],"private-input":1}"#,
            r#"{"tasks":[],"limits":{"private-input":1}}"#,
            r#"{"tasks":[{"label":"x","session":"s","instruction":"count","private-input":true}]}"#,
            r#"{"tasks":[]} {"tasks":[]}"#,
            "private-input",
        ] {
            let error = read_plan(invalid.as_bytes()).unwrap_err();
            assert_eq!(error.code, -32602);
            assert!(!error.message.contains("private-input"));
        }
    }

    #[test]
    fn bounded_plan_input_can_still_overflow_the_expanded_rpc() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().canonicalize().unwrap().join("large.json");
        let owner = SessionRef::generate().to_string();
        let tasks: Vec<_> = (0..32)
            .map(|i| {
                serde_json::json!({
                    "label": format!("t{i}"), "session": owner, "instruction": "word ".repeat(380)
                })
            })
            .collect();
        let data = serde_json::to_vec(&serde_json::json!({"tasks": tasks})).unwrap();
        assert!(data.len() < MAX_FRAME);
        std::fs::write(&file, data).unwrap();
        let error = submit(RequestKey::generate(), &file, false).unwrap_err();
        assert_eq!(error.code, -32602);
        assert!(error.message.contains("RPC"));
    }

    #[test]
    fn directional_grants_and_broadcasts_are_explicit_and_bounded() {
        let source = SessionRef::generate();
        let first = SessionRef::generate();
        let second = SessionRef::generate();
        let a = source.to_string();
        let b = first.to_string();
        let c = second.to_string();
        assert!(matches!(
            action(&["message","grant",&a,&b]),
            Ok(Action::Rpc(Call::Grant { from,to,cross_profile:false,ttl_secs:3600,.. }))
            if (from,to)==(source,first)
        ));
        assert!(matches!(
            action(&["message","broadcast",&a,"--to",&b,"--ttl","86400","--to",&c,"hello"]),
            Ok(Action::Rpc(Call::Broadcast { from,recipients,ttl_secs:86400,.. }))
            if from==source && recipients==[first,second]
        ));
        for invalid in ["0", "86401", "-1"] {
            assert!(
                crate::Cli::try_parse_from([
                    "superquinch",
                    "message",
                    "grant",
                    &a,
                    &b,
                    "--ttl",
                    invalid
                ])
                .is_err()
            );
        }
        assert!(
            crate::Cli::try_parse_from(["superquinch", "message", "broadcast", &a, "no recipient"])
                .is_err()
        );
    }

    #[test]
    fn plan_controls_only_key_mutations() {
        let plan = PlanRef::generate();
        let id = plan.to_string();
        let key = RequestKey::generate();
        let key_text = key.to_string();
        assert!(matches!(
            action(&["--key",&key_text,"plan","cancel",&id,"--label","worker"]),
            Ok(Action::Rpc(Call::CancelPlan { key:k,plan:p,label:Some(label) }))
            if key==k && plan==p && label=="worker"
        ));
        for command in ["show", "wait"] {
            assert!(matches!(
                action(&["--key", &key_text, "plan", command, &id]),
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

        let mut buffer = Vec::new();
        let reply = Reply::NativeSessions {
            profile: ProfileId::new("demo").unwrap(),
            ids: vec!["id\u{9b}31m\u{2028}\u{202e}".into()],
        };
        render(&mut buffer, reply.clone()).unwrap();
        let rendered = String::from_utf8(buffer).unwrap();
        assert_eq!(serde_json::from_str::<Reply>(&rendered).unwrap(), reply);
        assert!(
            !rendered
                .chars()
                .any(|c| (c != '\n' && c.is_control()) || matches!(c, '\u{2028}' | '\u{202e}'))
        );
    }
}
