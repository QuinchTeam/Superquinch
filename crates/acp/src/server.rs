use std::{
    collections::{BTreeSet, HashMap},
    io,
    sync::Arc,
    time::Duration,
};

use serde::Deserialize;
use serde_json::{Value, json};
use superquinch_protocol::{MAX_FRAME, RequestKey, SessionRef, read_frame, write_frame};
use tokio::{
    io::{AsyncBufRead, AsyncWrite},
    sync::{mpsc, oneshot, watch},
    task::{self, JoinError, JoinSet},
};

use crate::{
    Backend, Error, Mode, Updates,
    request::{self, Capabilities, Id, Job, Request},
    updates::Output,
};

const MAX_ACTIVE: usize = 16;
const MAX_SESSIONS: usize = 256;
const MAX_REQUESTS: usize = 16_384;

/// Serve one newline-delimited JSON-RPC connection. Only the writer in this
/// function emits ACP frames. Transport errors, including oversized or partial
/// frames, end the connection and drop all local work.
pub async fn serve<R, W, B>(mut read: R, mut write: W, brand: &str, backend: B) -> io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
    B: Backend,
{
    let (output, mut events) = mpsc::channel(MAX_ACTIVE);
    let mut client = Client {
        backend: Arc::new(backend),
        brand,
        output,
        jobs: JoinSet::new(),
        caps: None,
        sessions: BTreeSet::new(),
        seen: BTreeSet::new(),
        active: HashMap::new(),
    };
    let result = client.run(&mut read, &mut write, &mut events).await;
    client.jobs.shutdown().await;
    result
}

struct Client<'a, B> {
    backend: Arc<B>,
    brand: &'a str,
    output: mpsc::Sender<Output>,
    jobs: JoinSet<Result<Reply, Error>>,
    caps: Option<Capabilities>,
    sessions: BTreeSet<SessionRef>,
    seen: BTreeSet<Id>,
    active: HashMap<task::Id, Active>,
}

struct Active {
    id: Id,
    owner: RequestKey,
    session: Option<SessionRef>,
    cancel: Option<watch::Sender<bool>>,
    permission: Option<(String, oneshot::Sender<bool>)>,
}

enum Reply {
    Session(SessionRef),
    Data(Value),
}

impl<B: Backend> Client<'_, B> {
    async fn run(
        &mut self,
        read: &mut (impl AsyncBufRead + Unpin),
        write: &mut (impl AsyncWrite + Unpin),
        events: &mut mpsc::Receiver<Output>,
    ) -> io::Result<()> {
        loop {
            // read_frame owns a partially received line. Keep polling that
            // same future while writing updates or completing other sessions.
            let next = read_frame(read);
            tokio::pin!(next);
            let frame = loop {
                tokio::select! {
                    line = &mut next => break line?,
                    Some(out) = events.recv() => self.emit(out, write).await?,
                    Some(result) = self.jobs.join_next_with_id(), if !self.jobs.is_empty() => {
                        send(write, &self.complete(result)).await?;
                    }
                }
            };
            let Some(bytes) = frame else { return Ok(()) };
            if let Some(response) = self.receive(&bytes) {
                send(write, &response).await?;
            }
        }
    }

    async fn emit(&mut self, out: Output, write: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
        let Some(slot) = self.active.values_mut().find(|s| s.owner == out.owner) else {
            return Ok(());
        };
        if out.ack.is_closed() {
            return Ok(());
        }
        if let Some(id) = out.permission {
            if slot.cancel.as_ref().is_none_or(|tx| *tx.borrow())
                || slot
                    .permission
                    .as_ref()
                    .is_some_and(|(_, tx)| !tx.is_closed())
            {
                return Ok(());
            }
            send(write, &out.frame).await?;
            slot.permission = Some((id, out.ack));
        } else {
            send(write, &out.frame).await?;
            let _ = out.ack.send(true);
        }
        Ok(())
    }

    fn receive(&mut self, bytes: &[u8]) -> Option<Value> {
        // Serde structs also accept positional arrays. ACP requires objects.
        // Locate the correlation ID even when the reply contains duplicates.
        // A malformed permission reply consumes and denies the pending decision.
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            return Some(fault(None, -32700, "Parse error"));
        };
        if !value.is_object() {
            return Some(invalid(None));
        }
        if value.get("result").is_some() || value.get("error").is_some() {
            self.answer(&value, bytes);
            return None;
        }
        let Ok(request) =
            superquinch_protocol::strict_json(bytes).and_then(serde_json::from_value::<Request>)
        else {
            return Some(invalid(None));
        };
        if request.jsonrpc != "2.0" {
            return Some(invalid(None));
        }
        let Request {
            method, params, id, ..
        } = request;
        let params = params.unwrap_or_else(|| json!({}));
        let Some(id) = id else {
            if method == "session/cancel"
                && let Ok(session) = request::session_id(&params)
                && let Some(slot) = self
                    .active
                    .values_mut()
                    .find(|s| s.session == Some(session))
                && let Some(cancel) = &slot.cancel
            {
                cancel.send_replace(true);
                slot.permission = None;
            }
            return None;
        };
        // Never send a second terminal frame under an existing correlation ID.
        if !id.valid() || self.seen.contains(&id) {
            return Some(invalid(None));
        }
        if self.seen.len() >= MAX_REQUESTS {
            return Some(error(id, Error::Busy, None));
        }
        self.seen.insert(id.clone());
        if value.get("params").is_some_and(|p| !p.is_object()) {
            return Some(error(id, Error::Invalid, None));
        }
        if method == "initialize" {
            return Some(self.initialize(id, &params));
        }
        let Some(caps) = self.caps else {
            return Some(invalid(Some(id)));
        };
        let job = match method.as_str() {
            "session/new" | "session/load" | "session/resume" => request::open(&method, params),
            "session/list" => request::list(params),
            "session/prompt" => request::prompt(params),
            _ => return Some(fault(Some(id), -32601, "Method not found")),
        };
        let job = match job {
            Ok(job) => job,
            Err(err) => return Some(error(id, err, None)),
        };
        let session = job.session();
        self.launch(id.clone(), job, caps)
            .err()
            .map(|err| error(id, err, session))
    }

    fn initialize(&mut self, id: Id, params: &Value) -> Value {
        if self.caps.is_some() {
            return invalid(Some(id));
        }
        let Ok(caps) = request::initialize(params) else {
            return error(id, Error::Invalid, None);
        };
        self.caps = Some(caps);
        success(
            id,
            json!({
                "protocolVersion":1,
                "agentInfo":{"name":self.brand,"version":env!("CARGO_PKG_VERSION")},
                "agentCapabilities":{
                    "loadSession":true, "sessionCapabilities":{"list":{},"resume":{}},
                    "promptCapabilities":{}, "mcpCapabilities":{}
                },
                "authMethods":[]
            }),
        )
    }

    fn launch(&mut self, id: Id, job: Job, caps: Capabilities) -> Result<(), Error> {
        let session = job.session();
        if let Job::Prompt { session, .. } = &job
            && !self.sessions.contains(session)
        {
            return Err(Error::NotFound);
        }
        if self.active.len() >= MAX_ACTIVE
            || (session.is_some() && self.active.values().any(|s| s.session == session))
            || (matches!(job, Job::Open { .. })
                && self.sessions.len() + self.active.len() >= MAX_SESSIONS)
        {
            return Err(Error::Busy);
        }
        let backend = self.backend.clone();
        let owner = RequestKey::generate();
        let (cancel, rx) = watch::channel(false);
        let prompt = matches!(job, Job::Prompt { .. });
        let updates = Updates {
            session: match job {
                Job::Open {
                    mode: Mode::Load(_),
                    ..
                }
                | Job::Prompt { .. } => session,
                _ => None,
            },
            owner,
            cancel: prompt.then(|| rx.clone()),
            output: self.output.clone(),
            caps,
        };
        let task = self.jobs.spawn(async move {
            match job {
                Job::Open { cwd, servers, mode } => backend
                    .open(cwd, servers, mode, updates)
                    .await
                    .map(Reply::Session),
                Job::List { cwd, cursor } => {
                    let page = backend.list(cwd, cursor).await?;
                    Ok(Reply::Data(json!(page)))
                }
                Job::Prompt { session, text } => {
                    let stop = backend.prompt(session, text, updates, rx).await?;
                    Ok(Reply::Data(json!({"stopReason":stop})))
                }
            }
        });
        self.active.insert(
            task.id(),
            Active {
                id,
                owner,
                session,
                cancel: prompt.then_some(cancel),
                permission: None,
            },
        );
        Ok(())
    }

    fn complete(&mut self, result: Result<(task::Id, Result<Reply, Error>), JoinError>) -> Value {
        let (task, result) = result.unwrap_or_else(|e| (e.id(), Err(Error::Internal)));
        let Some(active) = self.active.remove(&task) else {
            return invalid(None);
        };
        let id = active.id;
        match result {
            Err(err) => error(id, err, active.session),
            Ok(Reply::Data(data)) => {
                let response = success(id.clone(), data);
                if response.to_string().len() > MAX_FRAME {
                    return error(id, Error::Internal, None);
                }
                response
            }
            Ok(Reply::Session(session)) => {
                let new = active.session.is_none();
                if active.session.is_some_and(|s| s != session)
                    || (new && self.sessions.contains(&session))
                {
                    return error(id, Error::Internal, None);
                }
                self.sessions.insert(session);
                success(
                    id,
                    if new {
                        json!({"sessionId":session})
                    } else {
                        json!({})
                    },
                )
            }
        }
    }

    fn answer(&mut self, value: &Value, bytes: &[u8]) {
        let Some(id) = value["id"].as_str() else {
            return;
        };
        for slot in self.active.values_mut() {
            if slot.permission.as_ref().is_some_and(|(key, _)| key == id)
                && let Some((_, tx)) = slot.permission.take()
            {
                let _ = tx.send(value["result"]["outcome"].is_object() && selected(bytes, id));
                break;
            }
        }
    }
}

// Validate the original bytes again with a strict shape. Ambiguous duplicate
// fields, an error alongside a result, and unknown answers all consume and deny.
fn selected(bytes: &[u8], expected: &str) -> bool {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Answer {
        jsonrpc: String,
        id: String,
        result: Selection,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Selection {
        outcome: Outcome,
        #[serde(rename = "_meta")]
        _meta: Option<serde::de::IgnoredAny>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Outcome {
        outcome: String,
        option_id: String,
    }
    superquinch_protocol::strict_json(bytes)
        .and_then(serde_json::from_value::<Answer>)
        .is_ok_and(|a| {
            a.jsonrpc == "2.0"
                && a.id == expected
                && a.result.outcome.outcome == "selected"
                && a.result.outcome.option_id == "allow-once"
        })
}

async fn send(write: &mut (impl AsyncWrite + Unpin), frame: &Value) -> io::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), write_frame(write, frame))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

fn success(id: Id, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn invalid(id: Option<Id>) -> Value {
    fault(id, -32600, "Invalid request")
}

fn fault(id: Option<Id>, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn error(id: Id, err: Error, session: Option<SessionRef>) -> Value {
    let code = match err {
        Error::Invalid => -32602,
        Error::Denied => -31001,
        Error::NotFound => -32002,
        Error::Busy => -31002,
        Error::Unavailable => -31003,
        Error::Capacity => -31004,
        Error::Internal => -32603,
    };
    let mut frame = fault(Some(id), code, &err.to_string());
    if err == Error::NotFound
        && let Some(session) = session
    {
        frame["error"]["data"] = json!({"sessionId":session});
    }
    frame
}
