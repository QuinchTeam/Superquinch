//! An optional, bounded routing grant lets the lead assign Superquinch workers.
//! Without it, only explicitly addressed members receive user text.
use super::{ProfileId, SessionRef, TaskRef, Text};
use serde::{Deserialize, Serialize};

/// Six maximally escaped messages and all eight receipts each fit a 64 KiB frame.
pub const CHAT_PAGE: usize = 6;
pub const CHAT_MEMBERS: usize = 8;
pub const CHAT_POSTS: usize = 128;
pub const CHAT_QUEUE: usize = 8;
/// Leave room for a page of escaped text, receipts and handoff offsets.
pub const CHAT_SETTINGS_BYTES: usize = 6144;

/// Digest of a private, single-chat folder grant. The grant itself and the
/// filesystem path never travel over chat RPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct ChatScope([u8; 32]);

impl ChatScope {
    pub fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }
}

impl TryFrom<String> for ChatScope {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        const INVALID: &str = "Expected a lowercase 64-digit chat scope";
        if value.len() != 64
            || value
                .bytes()
                .any(|b| !b.is_ascii_hexdigit() || b.is_ascii_uppercase())
        {
            return Err(INVALID);
        }
        let mut digest = [0; 32];
        for (i, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| INVALID)?;
        }
        Ok(Self(digest))
    }
}

impl std::fmt::Display for ChatScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for ChatScope {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// New chat input can become a prompt or a local label. Refuse likely secrets
/// and directional overrides before persisting either form.
pub fn chat_text_allowed(text: &Text) -> bool {
    chat_body_allowed(text.as_str())
}

/// Screen the full provider result before turning it into a bounded excerpt.
pub fn chat_body_allowed(value: &str) -> bool {
    !superquinch_core::sensitive(value)
        && !value.to_ascii_lowercase().contains("secret=")
        && !value.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

/// Optional local display label. Never derived from private transcript text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Text")]
pub struct ChatTitle(Text);

impl TryFrom<Text> for ChatTitle {
    type Error = &'static str;

    fn try_from(text: Text) -> Result<Self, Self::Error> {
        let value = text.as_str();
        if value.trim() != value
            || value.chars().count() > 64
            || value.chars().any(|c| {
                c.is_control()
                    || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
            })
            || !chat_text_allowed(&text)
        {
            return Err("Use a short, single-line session name without sensitive information");
        }
        Ok(Self(text))
    }
}

/// Select a member or start a fresh session of an approved profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChatTarget {
    Spawn {
        profile: ProfileId,
    },
    /// Join a new team without receiving the lead's initial planning prompt.
    Join {
        profile: ProfileId,
    },
    Member {
        session: SessionRef,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatSummary {
    pub lead: SessionRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<ChatScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<ChatTitle>,
    pub members: Vec<SessionRef>,
    pub total: u16,
    pub updated_ms: u64,
    pub queued: std::collections::BTreeMap<SessionRef, u8>,
}

pub(super) fn valid_summaries(chats: &[ChatSummary]) -> bool {
    let mut sessions = std::collections::BTreeSet::new();
    let mut scopes = std::collections::BTreeSet::new();
    chats.iter().all(|room| {
        room.members.first() == Some(&room.lead)
            && room.scope.is_none_or(|scope| scopes.insert(scope))
            && room.members.len() <= CHAT_MEMBERS
            && (1..=CHAT_POSTS).contains(&usize::from(room.total))
            && room.members.iter().all(|id| sessions.insert(id))
            && room.queued.iter().all(|(id, count)| {
                room.members.contains(id)
                    && (1..=CHAT_QUEUE).contains(&usize::from(*count))
                    && u16::from(*count) <= room.total
            })
    })
}

/// This allowlist is also the only source of default settings for future workers.
/// A handoff grants permission to show a brief locally, never to send it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recruit {
    pub profile: ProfileId,
    pub handoff: bool,
    #[serde(default)]
    pub settings: superquinch_harness::Preferences,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamConfig {
    pub coordinate: bool,
    pub limit: u8,
    /// Members are append-only, always in order of admission, lead first.
    pub members: Vec<superquinch_harness::Preferences>,
    pub recruits: Vec<Recruit>,
}

/// Only User and explicitly copied Report may be submitted by clients.
/// The daemon binds every other step to its source post in this chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TeamStep {
    User {
        /// A user-edited quotation can request synthesis without authorizing
        /// a fresh delegation, even if the chat preference remains enabled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        summary_only: bool,
        /// Present in the request and journal. History sends one current
        /// configuration per page instead of repeating large settings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config: Option<Box<TeamConfig>>,
    },
    Assignment {
        source: u16,
    },
    Handoff {
        source: u16,
        profile: ProfileId,
    },
    Review {
        source: u16,
    },
    Report {
        assignment: u16,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamView {
    pub config: Box<TeamConfig>,
    pub reported: Vec<u16>,
    /// Unanswered handoffs can outlive the current page of messages.
    pub pending: Vec<u16>,
}

/// A task receipt, never this status, establishes the outcome of a dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChatState {
    Added,
    Queued,
    Dispatched {
        task: TaskRef,
    },
    Withdrawn,
    /// The owner changed or this member closed before dispatch.
    Unsent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatDelivery {
    pub session: SessionRef,
    pub spawned: bool,
    pub state: ChatState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatPost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<TeamStep>,
    pub offset: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<ChatTitle>,
    pub created_ms: u64,
    pub text: Option<Text>,
    pub deliveries: Vec<ChatDelivery>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Call, MAX_FRAME, Outcome, Reply, RequestKey, Response, RpcId};
    use serde_json::json;

    #[test]
    fn posting_uses_a_durable_key_and_never_accepts_launch_arguments() {
        let key = RequestKey::generate();
        let mut wire = json!({"method":"v1/chat.post","params":{
            "key":key,"lead":null,"targets":[{"kind":"spawn","profile":"local"}],"text":"hi"
        }});
        let call: Call = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(call.key(), Some(key));
        assert_eq!(serde_json::to_value(call).unwrap(), wire);
        wire["params"]["scope"] = json!("af".repeat(32));
        let scoped: Call = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(scoped).unwrap(), wire);
        for invalid in ["/project", "", &"AF".repeat(32), &"0".repeat(65)] {
            wire["params"]["scope"] = json!(invalid);
            assert!(serde_json::from_value::<Call>(wire.clone()).is_err());
        }
        wire["params"].as_object_mut().unwrap().remove("scope");
        wire["params"]["targets"][0]["binary"] = json!("/some/path");
        assert!(serde_json::from_value::<Call>(wire).is_err());
    }

    #[test]
    fn names_are_bounded_plain_display_labels() {
        for invalid in [
            "  ",
            "one\ntwo",
            "secret=example",
            "bidi\u{202e}",
            &"a".repeat(65),
        ] {
            assert!(
                serde_json::from_value::<ChatTitle>(json!(invalid)).is_err(),
                "{invalid:?}"
            );
        }
        let title = serde_json::from_value::<ChatTitle>(json!("Queue review Δ")).unwrap();
        assert_eq!(serde_json::to_value(title).unwrap(), "Queue review Δ");
    }

    #[test]
    fn summary_rejects_conflicting_membership_and_queue_claims() {
        let lead = SessionRef::generate();
        let other = SessionRef::generate();
        let room = ChatSummary {
            lead,
            scope: None,
            title: None,
            members: vec![lead, other],
            total: 1,
            updated_ms: 0,
            queued: [(other, 1)].into(),
        };
        let matches = |chats| Reply::Chats { chats }.matches_call(&Call::Chats {});
        assert!(matches(vec![room.clone()]));
        assert!(!matches(vec![room.clone(), room.clone()]));
        assert!(!matches(vec![ChatSummary {
            lead: other,
            ..room.clone()
        }]));
        assert!(!matches(vec![ChatSummary {
            members: vec![lead, lead],
            ..room.clone()
        }]));
        assert!(!matches(vec![ChatSummary {
            queued: [(SessionRef::generate(), 1)].into(),
            ..room.clone()
        }]));
        assert!(!matches(vec![ChatSummary {
            queued: [(lead, 9)].into(),
            ..room
        }]));
    }

    #[test]
    fn desktop_list_with_a_grant_per_session_fits_one_frame() {
        let chats = (0..64)
            .map(|index| {
                let lead = SessionRef::generate();
                ChatSummary {
                    lead,
                    scope: Some(ChatScope::from_digest([index; 32])),
                    title: Some(Text::new("🗂".repeat(64)).unwrap().try_into().unwrap()),
                    members: vec![lead],
                    total: CHAT_POSTS as u16,
                    updated_ms: u64::MAX,
                    queued: [(lead, CHAT_QUEUE as u8)].into(),
                }
            })
            .collect();
        let reply = Reply::Chats { chats };
        assert!(reply.matches_call(&Call::DesktopChats {}));
        let response = Response::new(RpcId::String("\\".repeat(64)), Outcome::Result(reply));
        assert!(serde_json::to_vec(&response).unwrap().len() < MAX_FRAME);
    }

    #[test]
    fn full_page_fits_a_single_frame_with_maximum_escaping_and_receipts() {
        let members: Vec<_> = (0..CHAT_MEMBERS).map(|_| SessionRef::generate()).collect();
        let lead = members[0];
        let total = CHAT_POSTS as u16;
        let prefs = superquinch_harness::Preferences {
            model: Some("m".repeat(96)),
            subagent_model: Some("s".repeat(96)),
            effort: Some("a".repeat(74)),
            subagent_effort: Some("b".repeat(74)),
            ..Default::default()
        };
        // Fill the per-chat settings budget exactly. Even an implausibly
        // dense snapshot cannot prevent reading the end of a full chat.
        let mut team = TeamConfig {
            coordinate: true,
            limit: 7,
            members: vec![prefs.clone(); CHAT_MEMBERS],
            recruits: (0..5)
                .map(|i| Recruit {
                    profile: ProfileId::new(format!("example-{i}")).unwrap(),
                    handoff: false,
                    settings: prefs.clone(),
                })
                .collect(),
        };
        let mut left = CHAT_SETTINGS_BYTES.saturating_sub(serde_json::to_vec(&team).unwrap().len());
        for p in team
            .members
            .iter_mut()
            .chain(team.recruits.iter_mut().map(|r| &mut r.settings))
        {
            for effort in [&mut p.effort, &mut p.subagent_effort] {
                let n = left.min(22);
                effort.as_mut().unwrap().push_str(&"x".repeat(n));
                left -= n;
            }
        }
        assert_eq!(
            serde_json::to_vec(&team).unwrap().len(),
            CHAT_SETTINGS_BYTES
        );
        let posts = (total - CHAT_PAGE as u16..total)
            .map(|offset| ChatPost {
                step: Some(TeamStep::User {
                    summary_only: true,
                    config: None,
                }),
                offset,
                title: None,
                created_ms: u64::MAX,
                text: Some(Text::new("\"".repeat(4096)).unwrap()),
                deliveries: members
                    .iter()
                    .map(|&session| ChatDelivery {
                        session,
                        spawned: false,
                        state: ChatState::Dispatched {
                            task: TaskRef::generate(),
                        },
                    })
                    .collect(),
            })
            .collect();
        let reply = Reply::ChatPage {
            lead,
            total,
            posts,
            team: Some(TeamView {
                config: Box::new(team),
                reported: (0..total / 2).collect(),
                pending: (total / 2..total).collect(),
            }),
        };
        assert!(reply.matches_call(&Call::ChatHistory { lead, before: None }));
        assert!(!reply.matches_call(&Call::ChatHistory {
            lead,
            before: Some(0)
        }));
        let response = Response::new(RpcId::String("\\".repeat(64)), Outcome::Result(reply));
        assert!(serde_json::to_vec(&response).unwrap().len() < MAX_FRAME);
    }
}
