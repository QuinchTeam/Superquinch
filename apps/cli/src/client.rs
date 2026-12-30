//! One authenticated connection per command. A timeout never retries a mutation.

use std::{io::ErrorKind, time::Duration};

use serde::Serialize;
use superquinch_ipc::{DataDir, connect};
use superquinch_protocol::{
    Call, Fault, Outcome, Reply, Request, RequestKey, Response, RpcId, read_frame, write_frame,
};
use superquinch_supervisor::{Daemon, start_daemon};
#[cfg(unix)]
use tokio::io::AsyncBufReadExt;
use tokio::{
    io::{AsyncRead, AsyncWrite, BufReader},
    time::{sleep, timeout},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const START_TIMEOUT: Duration = Duration::from_secs(10);
const REPLY_TIMEOUT: Duration = Duration::from_secs(20);
const UNAVAILABLE: i32 = -32090;
const TIMEOUT: i32 = -32091;
const BAD_RESPONSE: i32 = -32092;
const START_FAILED: i32 = -32094;

#[derive(Serialize)]
pub(super) struct Failure {
    #[serde(flatten)]
    pub(super) fault: Fault,
    /// Allow an explicit, safe retry if a durable mutation lost its response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) request_key: Option<RequestKey>,
}

impl From<Fault> for Failure {
    fn from(fault: Fault) -> Self {
        Self {
            fault,
            request_key: None,
        }
    }
}

fn connection_error(kind: ErrorKind) -> Fault {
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

pub(super) async fn request(data: &DataDir, call: Call) -> Result<Reply, Failure> {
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

pub(super) async fn start(data: &DataDir) -> Result<Reply, Fault> {
    // An inaccessible, busy or unresponsive endpoint is never evidence of absence.
    match timeout(CONNECT_TIMEOUT, connect(data)).await {
        Ok(Err(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
        // If a previous daemon died between bind and chmod, only the daemon's
        // locked, identity-checked bind can safely reclaim its stale socket.
        #[cfg(unix)]
        Ok(Err(e)) if e.kind() == ErrorKind::PermissionDenied => {
            return Err(Fault::new(
                UNAVAILABLE,
                "Daemon endpoint authentication failed. For stale sockets try superquinch daemon run",
            ));
        }
        Ok(Err(e)) => return Err(connection_error(e.kind())),
        Ok(Ok(_)) => {
            return Err(Fault::new(
                START_FAILED,
                "Daemon already running or endpoint in use",
            ));
        }
        Err(_) => return Err(Fault::new(TIMEOUT, "Daemon endpoint check timed out")),
    }
    let mut child = start_daemon(data.path())
        .map_err(|_| Fault::new(START_FAILED, "Could not launch the daemon"))?;
    let ready = timeout(START_TIMEOUT, wait_for_status(data, &mut child))
        .await
        .unwrap_or_else(|_| Err(Fault::new(TIMEOUT, "Daemon startup timed out")));
    // Only this attempt's retained child handle can be signalled. A racing
    // starter may own the endpoint, so never stop it through IPC or by PID.
    if ready.is_err() && !matches!(timeout(CONNECT_TIMEOUT, child.kill()).await, Ok(Ok(()))) {
        return Err(Fault::new(
            START_FAILED,
            "Could not confirm cleanup after failed startup",
        ));
    }
    ready
}

async fn wait_for_status(data: &DataDir, child: &mut Daemon) -> Result<Reply, Fault> {
    let exited = || {
        Fault::new(
            START_FAILED,
            "Daemon exited during startup. Check the data directory or run daemon run",
        )
    };
    let expected = child.id().ok_or_else(exited)?;
    let mut delay = Duration::from_millis(10);
    loop {
        if child.try_wait().map_err(|_| exited())?.is_some() {
            return Err(exited());
        }
        match connect(data).await {
            Ok(stream) => {
                return match exchange(stream, Call::Status {}).await? {
                    Outcome::Result(reply @ Reply::Status { pid, .. }) if pid == expected => {
                        if child.try_wait().map_err(|_| exited())?.is_some() {
                            return Err(exited());
                        }
                        Ok(reply)
                    }
                    Outcome::Error(error) => Err(error),
                    _ => Err(Fault::new(
                        START_FAILED,
                        "Another process owns the daemon endpoint",
                    )),
                };
            }
            // A new Unix socket may exist briefly before its final chmod.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::NotFound
                        | ErrorKind::ConnectionRefused
                        | ErrorKind::PermissionDenied
                ) =>
            {
                sleep(delay).await;
                delay = (delay * 2).min(Duration::from_millis(200));
            }
            Err(e) => return Err(connection_error(e.kind())),
        }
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
