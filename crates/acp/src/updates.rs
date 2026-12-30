use std::time::Duration;

use serde_json::{Value, json};
use superquinch_core::sensitive;
use superquinch_protocol::{Activity, Challenge, RequestKey, SessionRef};
use tokio::sync::{mpsc, oneshot, watch};

use crate::{Error, request::Capabilities};

pub(super) struct Output {
    pub owner: RequestKey,
    pub frame: Value,
    pub permission: Option<String>,
    pub ack: oneshot::Sender<bool>,
}

/// Bounded, turn-scoped emitter. Each update is acknowledged by the writer
/// before the producer continues, including during historical replay.
pub struct Updates {
    pub(super) owner: RequestKey,
    pub(super) session: Option<SessionRef>,
    pub(super) cancel: Option<watch::Receiver<bool>>,
    pub(super) caps: Capabilities,
    pub(super) output: mpsc::Sender<Output>,
}

impl Updates {
    async fn send(&self, frame: Value, permission: Option<String>) -> Result<bool, Error> {
        let (ack, sent) = oneshot::channel();
        let output = Output {
            owner: self.owner,
            frame,
            permission,
            ack,
        };
        self.output
            .send(output)
            .await
            .map_err(|_| Error::Unavailable)?;
        sent.await.map_err(|_| Error::Unavailable)
    }

    async fn update(&self, update: Value) -> Result<(), Error> {
        let session = self.session.ok_or(Error::Invalid)?;
        let frame = json!({
            "jsonrpc":"2.0", "method":"session/update",
            "params": {"sessionId":session, "update":update}
        });
        if self.send(frame, None).await? {
            Ok(())
        } else {
            Err(Error::Unavailable)
        }
    }

    async fn message(&self, kind: &str, mut text: &str) -> Result<(), Error> {
        if sensitive(text) {
            return Err(Error::Denied);
        }
        // Even worst-case JSON escaping of a chunk fits a transport frame.
        while !text.is_empty() {
            let (part, rest) = text.split_at(text.floor_char_boundary(4096));
            self.update(json!({
                "sessionUpdate": kind,
                "content":{"type":"text", "text":part}
            }))
            .await?;
            text = rest;
        }
        Ok(())
    }

    /// Replay a recorded user message. A live prompt cannot impersonate a user.
    pub async fn user(&self, text: &str) -> Result<(), Error> {
        if self.cancel.is_some() {
            return Err(Error::Invalid);
        }
        self.message("user_message_chunk", text).await
    }

    /// Emit one agent response or fragment.
    pub async fn agent(&self, text: &str) -> Result<(), Error> {
        self.message("agent_message_chunk", text).await
    }

    /// The shared observation records have neither stable tool-call IDs nor
    /// verified child roots. Preserve their actual labels as observations,
    /// without constructing an ACP child session or faking tool transitions.
    pub async fn activity(&self, activity: &Activity) -> Result<(), Error> {
        let title = match activity {
            Activity::Child { id, status } if self.caps.subagents => {
                format!("Native child {id} ({status})")
            }
            Activity::Child { status, .. } => format!("Native child activity ({status})"),
            Activity::Tool { name, status } => format!("Tool {name} ({status})"),
            Activity::Permission { allowed: true } => "Permission granted".into(),
            Activity::Permission { allowed: false } => "Permission denied".into(),
            Activity::SteeringAccepted => "Steering accepted".into(),
        };
        if title.len() > 512 || sensitive(&title) || title.chars().any(char::is_control) {
            return Err(Error::Invalid);
        }
        if self.caps.notices {
            // Live notices never form part of historical replay.
            if self.cancel.is_none() {
                return Ok(());
            }
            self.update(json!({"sessionUpdate":"notice","severity":"info","title":title}))
                .await
        } else {
            self.agent(&format!("\n[Observed] {title}\n")).await
        }
    }

    /// Forward a single live challenge. The backend remains responsible for
    /// checking its exact immutable scope and expiration at decision time.
    pub async fn permission(&self, challenge: &Challenge) -> bool {
        let Some(mut cancel) = self.cancel.clone() else {
            return false;
        };
        if self.session != Some(challenge.session) || *cancel.borrow_and_update() {
            return false;
        }
        let id = RequestKey::generate().to_string();
        let title = format!(
            "{} [{} in {}]",
            challenge.tool, challenge.profile, challenge.workspace
        );
        let frame = json!({
            "jsonrpc":"2.0","id":id,"method":"session/request_permission",
            "params": {
                "sessionId":challenge.session,
                "toolCall":{
                    "toolCallId":id, "title":title, "name":challenge.tool,
                    "status":"pending","kind":"other","rawInput":challenge.arguments
                },
                "options":[
                    {"optionId":"reject-once","kind":"reject_once","name":"Reject once"},
                    {"optionId":"allow-once","kind":"allow_once","name":"Allow once"}
                ]
            }
        });
        let encoded = frame.to_string();
        if encoded.len() > 16384 || sensitive(&encoded) || encoded.chars().any(invisible) {
            return false;
        }
        // Shorter than the local approval deadline. A closed channel, late
        // confirmation or cancellation is never sufficient evidence of consent.
        tokio::select! {
            biased;
            _ = cancel.changed() => false,
            result = tokio::time::timeout(Duration::from_secs(25), self.send(frame, Some(id))) => {
                matches!(result, Ok(Ok(true))) && !*cancel.borrow()
            }
        }
    }
}

fn invisible(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}
