//! One authenticated connection per command. A timeout never retries a mutation.

#![forbid(unsafe_code)]

pub mod inventory;

use std::{io::ErrorKind, time::Duration};

use serde::Serialize;
use std::path::PathBuf;
use superquinch_ipc::{DataDir, connect};
use superquinch_protocol::{
    Call, Fault, Outcome, Reply, Request, RequestKey, Response, RpcId, read_frame, write_frame,
};
#[cfg(unix)]
use tokio::io::AsyncBufReadExt;
use tokio::{
    io::{AsyncRead, AsyncWrite, BufReader},
    time::timeout,
};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

const REPLY_TIMEOUT: Duration = Duration::from_secs(20);
const UNAVAILABLE: i32 = -32090;
const TIMEOUT: i32 = -32091;
const BAD_RESPONSE: i32 = -32092;

#[derive(Serialize)]
pub struct Failure {
    #[serde(flatten)]
    pub fault: Fault,
    /// Allow an explicit, safe retry if a durable mutation lost its response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_key: Option<RequestKey>,
}

impl From<Fault> for Failure {
    fn from(fault: Fault) -> Self {
        Self {
            fault,
            request_key: None,
        }
    }
}

pub fn connection_error(kind: ErrorKind) -> Fault {
    match kind {
        ErrorKind::ConnectionRefused | ErrorKind::NotFound => Fault::new(
            UNAVAILABLE,
            "Daemon unavailable. Run superquinch daemon start",
        ),
        ErrorKind::PermissionDenied => {
            Fault::new(UNAVAILABLE, "Daemon endpoint authentication failed")
        }
        _ => Fault::new(UNAVAILABLE, "Cannot connect to the local daemon"),
    }
}

pub async fn request(data: &DataDir, call: Call) -> Result<Reply, Failure> {
    let stream = timeout(CONNECT_TIMEOUT, connect(data))
        .await
        .map_err(|_| Fault::new(TIMEOUT, "Daemon connection timed out"))?
        .map_err(|e| connection_error(e.kind()))?;
    let deadline = match call {
        Call::Check { .. } => Duration::from_secs(650),
        Call::Repo { .. }
        | Call::WorkspaceReserve { .. }
        | Call::WorkspaceCreate { .. }
        | Call::WorkspaceReconcile { .. }
        | Call::WorkspaceInspect { .. }
        | Call::WorkspaceDiff { .. }
        | Call::WorkspaceRetire { .. }
        | Call::Integration { .. }
        | Call::Feedback { .. } => Duration::from_secs(120),
        Call::EditorRun { .. } | Call::Execute { .. } | Call::Steer { .. } => {
            Duration::from_secs(360)
        }
        Call::Register { .. }
        | Call::NativeList { .. }
        | Call::Watch { .. }
        | Call::Stop { .. }
        | Call::Discover { .. } => Duration::from_secs(65),
        _ => REPLY_TIMEOUT,
    };
    submit(stream, call, deadline).await
}

async fn submit(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    call: Call,
    deadline: Duration,
) -> Result<Reply, Failure> {
    let request_key = call.key();
    let outcome = timeout(deadline, exchange(stream, call))
        .await
        .unwrap_or_else(|_| Err(Fault::new(TIMEOUT, "Daemon response timed out")))
        .map_err(|fault| Failure { fault, request_key })?;
    match outcome {
        Outcome::Result(reply) => Ok(reply),
        // An internal failure may have occurred after reserving or committing
        // work. Reuse the same key to consult the receipt before attempting it.
        Outcome::Error(fault) if fault.code == Fault::internal().code => {
            Err(Failure { fault, request_key })
        }
        Outcome::Error(fault) => Err(fault.into()),
    }
}

async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    call: Call,
) -> Result<Outcome, Fault> {
    let request = Request::new(RpcId::String(RequestKey::generate().to_string()), call);
    write_frame(&mut stream, &request)
        .await
        .map_err(|_| Fault::new(UNAVAILABLE, "Interrupted daemon request"))?;
    let invalid = || Fault::new(BAD_RESPONSE, "Invalid or incomplete daemon response");
    let mut reader = BufReader::new(stream);
    let frame = read_frame(&mut reader)
        .await
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    let response: Response = serde_json::from_slice(&frame).map_err(|_| invalid())?;
    if response.id.as_ref() != Some(&request.id) {
        return Err(invalid());
    }
    // The Windows server keeps its pipe alive until the client closes so the
    // reactor can finish an outstanding write. Waiting for EOF here would
    // deadlock that handshake. Reject trailing bytes already in this read.
    #[cfg(windows)]
    let trailing = !reader.buffer().is_empty();
    #[cfg(unix)]
    let trailing = !reader.fill_buf().await.map_err(|_| invalid())?.is_empty();
    if trailing {
        return Err(invalid());
    }
    match &response.outcome {
        Outcome::Result(reply) if !reply.matches_call(&request.call) => Err(invalid()),
        // The daemon emits short, fixed fault messages. Suppress arbitrary
        // diagnostics from a malformed peer even when the RPC ID matched.
        Outcome::Error(fault)
            if fault.message.len() > 256
                || !fault
                    .message
                    .chars()
                    .all(|c| c == ' ' || c.is_ascii_graphic()) =>
        {
            Ok(Outcome::Error(Fault::new(
                fault.code,
                "Daemon rejected the request",
            )))
        }
        _ => Ok(response.outcome),
    }
}

pub fn default_directory() -> Option<PathBuf> {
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

/// Validate a newly launched daemon over an already authenticated stream.
pub async fn status_on(stream: superquinch_ipc::Stream) -> Result<Reply, Fault> {
    match exchange(stream, Call::Status {}).await? {
        Outcome::Result(reply) => Ok(reply),
        Outcome::Error(error) => Err(error),
    }
}

/// Stop only the reviewed process on this already authenticated connection.
/// The caller owns the deadline. A lost reply must never trigger another stop.
pub async fn stop_on(
    stream: superquinch_ipc::Stream,
    expected_pid: u32,
    idle_cursor: Option<u64>,
) -> Result<(), Fault> {
    if superquinch_ipc::peer_pid(&stream).ok() != Some(expected_pid) {
        return Err(Fault::new(UNAVAILABLE, "Daemon process changed"));
    }
    let command = match idle_cursor {
        Some(cursor) => Call::StopIdle {
            pid: expected_pid,
            cursor,
        },
        None => Call::Stop {},
    };
    match exchange(stream, command).await? {
        Outcome::Result(Reply::Stopping {}) => Ok(()),
        Outcome::Result(_) => Err(Fault::new(BAD_RESPONSE, "Invalid daemon stop response")),
        Outcome::Error(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use superquinch_protocol::SessionRef;
    use tokio::io::{AsyncWriteExt, duplex};

    use super::*;

    async fn status_with(respond: impl FnOnce(RpcId) -> Vec<u8>) -> Result<Outcome, Fault> {
        let (client, server) = duplex(4096);
        let peer = async move {
            let mut reader = BufReader::new(server);
            let frame = read_frame(&mut reader).await.unwrap().unwrap();
            let request: Request = serde_json::from_slice(&frame).unwrap();
            assert_eq!(request.call, Call::Status {});
            let bytes = respond(request.id);
            reader.get_mut().write_all(&bytes).await.unwrap();
        };
        let (answer, ()) = tokio::join!(exchange(client, Call::Status {}), peer);
        answer
    }

    fn status() -> Outcome {
        Outcome::Result(Reply::Status {
            pid: 42,
            cursor: 12,
            sessions: 2,
            profiles: 1,
        })
    }

    fn frame(response: Response) -> Vec<u8> {
        let mut line = serde_json::to_vec(&response).unwrap();
        line.push(b'\n');
        line
    }

    #[tokio::test]
    async fn only_the_requested_reply_with_the_matching_id_can_succeed() {
        let result = status_with(|id| frame(Response::new(id, status()))).await;
        assert_eq!(result, Ok(status()));
        for result in [
            status_with(|_| frame(Response::new(RpcId::Number(42), status()))).await,
            status_with(|id| frame(Response::new(id, Outcome::Result(Reply::Stopping {})))).await,
            status_with(|_| b"non-JSON\n".to_vec()).await,
            status_with(|id| {
                let line = frame(Response::new(id, status()));
                [line.as_slice(), line.as_slice()].concat()
            })
            .await,
            status_with(|id| {
                let mut line = frame(Response::new(id, status()));
                line.pop();
                line
            })
            .await,
        ] {
            assert_eq!(result.unwrap_err().code, BAD_RESPONSE);
        }
    }

    #[tokio::test]
    async fn preserve_domain_feedback_but_never_relay_terminal_commands() {
        let known = Fault::new(-32003, "Profile already registered");
        let result = status_with(|id| frame(Response::error(Some(id), known.clone()))).await;
        assert_eq!(result, Ok(Outcome::Error(known)));
        let result = status_with(|id| {
            frame(Response::error(
                Some(id),
                Fault::new(-32003, "private\x1b[2J"),
            ))
        })
        .await;
        assert_eq!(
            result,
            Ok(Outcome::Error(Fault::new(
                -32003,
                "Daemon rejected the request"
            )))
        );
    }

    #[test]
    fn completed_result_must_belong_to_requested_task() {
        use superquinch_core::Text;
        use superquinch_protocol::TaskRef;
        let task = TaskRef::generate();
        let reply = Reply::Completed {
            task,
            output: Text::new("done").unwrap(),
            acknowledged_through: None,
        };
        assert!(reply.matches_call(&Call::Result { task }));
        assert!(!reply.matches_call(&Call::Result {
            task: TaskRef::generate()
        }));
    }

    #[tokio::test]
    async fn uncertain_commit_returns_the_mutation_key_but_final_rejection_does_not() {
        for fault in [Fault::internal(), Fault::invalid_params()] {
            let key = RequestKey::generate();
            let call = Call::Cancel {
                key,
                session: SessionRef::generate(),
            };
            let (client, server) = duplex(4096);
            let peer = async {
                let mut reader = BufReader::new(server);
                let frame = read_frame(&mut reader).await.unwrap().unwrap();
                let request: Request = serde_json::from_slice(&frame).unwrap();
                assert_eq!(request.call.key(), Some(key));
                let response = Response::error(Some(request.id), fault.clone());
                write_frame(reader.get_mut(), &response).await.unwrap();
            };
            let (result, ()) = tokio::join!(submit(client, call, REPLY_TIMEOUT), peer);
            let failure = result.unwrap_err();
            assert_eq!(failure.fault, fault);
            assert_eq!(
                failure.request_key,
                (fault == Fault::internal()).then_some(key)
            );
        }
    }

    #[tokio::test]
    async fn timeout_never_resubmits_the_mutation() {
        let key = RequestKey::generate();
        let call = Call::Cancel {
            key,
            session: SessionRef::generate(),
        };
        let (client, server) = duplex(4096);
        // The first poll fits the entire frame in the buffer. No server read
        // or response is possible until after the deadline expires.
        let failure = submit(client, call.clone(), Duration::ZERO)
            .await
            .unwrap_err();
        assert_eq!(failure.fault.code, TIMEOUT);
        assert_eq!(failure.request_key, Some(key));
        let mut reader = BufReader::new(server);
        let frame = read_frame(&mut reader).await.unwrap().unwrap();
        let request: Request = serde_json::from_slice(&frame).unwrap();
        assert_eq!(request.call, call);
        assert!(read_frame(&mut reader).await.unwrap().is_none());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn pipe_client_closes_before_server_drains() {
        let (client, server) = duplex(4096);
        let server = async move {
            let mut reader = BufReader::new(server);
            let frame = read_frame(&mut reader).await.unwrap().unwrap();
            let request: Request = serde_json::from_slice(&frame).unwrap();
            let response = Response::new(request.id, status());
            write_frame(reader.get_mut(), &response).await.unwrap();
            assert!(read_frame(&mut reader).await.unwrap().is_none());
        };
        let client = timeout(CONNECT_TIMEOUT, exchange(client, Call::Status {}));
        let (answer, ()) = tokio::join!(client, server);
        assert_eq!(answer.unwrap(), Ok(status()));
    }
}
