//! Scoped memory commands. Only stdin carries fact bodies. Authority belongs
//! to the daemon, including the final read at task execution.
use std::io::{self, Read};

use clap::{Args, Subcommand};
use serde::de::{DeserializeOwned, value::StrDeserializer};
use superquinch_core::{ProfileId, Text};
use superquinch_protocol::{
    Budget, Call, FactRef, Fault, Kind, RequestKey, Scope, SessionRef, Space, TaskRef,
};

use super::{Lifetime, invalid};

#[derive(Subcommand)]
pub(crate) enum Memory {
    /// Bind a session once. Omit --organization for personal memory.
    Bind {
        session: SessionRef,
        #[arg(long)]
        organization: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, requires = "project")]
        workspace: Option<String>,
    },
    /// Read one UTF-8 fact from stdin (1–4096 bytes). Do not include secrets.
    Add {
        #[command(flatten)]
        target: Target,
        /// Non-secret provenance, such as an issue or revision identifier.
        #[arg(long)]
        source: String,
        /// global, organization, project, workspace, profile, session, task or temporary.
        /// Use --task for task or temporary facts. Global facts must be personal preferences.
        #[arg(long, default_value = "session", value_parser = symbol::<Scope>)]
        scope: Scope,
        /// preference, decision, plan, progress, contract, bug, failed_approach,
        /// verification, summary, knowledge or question.
        #[arg(long, default_value = "knowledge", value_parser = symbol::<Kind>)]
        kind: Kind,
        #[command(flatten)]
        retention: Retention,
    },
    /// Retrieve authorized facts that fit the context budget.
    Search {
        #[command(flatten)]
        target: Target,
        /// Search terms (1–8 words). Avoid sensitive text on the command line.
        query: String,
        #[command(flatten)]
        budget: Reservations,
    },
    /// Derive a bounded summary. Repeat --fact for up to 16 distinct sources.
    Compact {
        #[command(flatten)]
        target: Target,
        #[arg(long = "fact", required = true, value_name = "ID")]
        facts: Vec<FactRef>,
        #[arg(long, default_value_t = 2048, value_parser = clap::value_parser!(u32).range(1..=4096))]
        max_bytes: u32,
        #[command(flatten)]
        retention: Retention,
    },
    /// Grant one session access to a private fact in the same space and profile.
    Grant {
        session: SessionRef,
        fact: FactRef,
        to: SessionRef,
        #[command(flatten)]
        lifetime: Lifetime,
    },
    /// Withdraw a fact grant.
    Revoke {
        session: SessionRef,
        fact: FactRef,
        to: SessionRef,
    },
    /// Delete a fact and invalidate its derivatives.
    Forget { session: SessionRef, fact: FactRef },
    /// Select context for an assigned task. Repeat --fact for up to 16 distinct facts.
    Attach {
        session: SessionRef,
        task: TaskRef,
        #[arg(long = "fact", required = true, value_name = "ID")]
        facts: Vec<FactRef>,
        #[command(flatten)]
        budget: Reservations,
    },
    /// Rebuild the local search index.
    Reindex,
    /// List authorized fact metadata without bodies.
    List {
        #[command(flatten)]
        target: Target,
        /// Exclusive cursor from a previous page.
        #[arg(long)]
        after: Option<FactRef>,
        #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u32).range(1..=32))]
        limit: u32,
    },
}

#[derive(Args)]
pub(crate) struct Target {
    session: SessionRef,
    /// Include this session's task-scoped knowledge.
    #[arg(long)]
    task: Option<TaskRef>,
}

#[derive(Args)]
pub(crate) struct Retention {
    /// Time to live, in seconds (1–31536000).
    #[arg(long, default_value_t = 86400, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..=31536000))]
    ttl: u64,
}

#[derive(Args)]
pub(crate) struct Reservations {
    /// Total context window before reservations.
    #[arg(long, default_value_t = Budget::default().window)]
    window: u32,
    /// Reserve room for policy instructions.
    #[arg(long, default_value_t = Budget::default().policy)]
    policy: u32,
    /// Reserve room for the objective.
    #[arg(long, default_value_t = Budget::default().objective)]
    objective: u32,
    /// Reserve room for tools.
    #[arg(long, default_value_t = Budget::default().tools)]
    tools: u32,
    /// Reserve room for the response.
    #[arg(long, default_value_t = Budget::default().response)]
    response: u32,
}

impl From<Reservations> for Budget {
    fn from(v: Reservations) -> Self {
        Self {
            window: v.window,
            policy: v.policy,
            objective: v.objective,
            tools: v.tools,
            response: v.response,
        }
    }
}

fn symbol<T: DeserializeOwned>(s: &str) -> Result<T, serde::de::value::Error> {
    T::deserialize(StrDeserializer::new(s))
}

fn read_body(source: impl Read) -> Result<Text, Fault> {
    let mut value = String::new();
    source.take(4097).read_to_string(&mut value).map_err(|_| {
        Fault::new(
            -32602,
            "Cannot read fact. Supply up to 4096 UTF-8 bytes on stdin",
        )
    })?;
    Text::new(value).map_err(invalid)
}

fn selection(facts: Vec<FactRef>) -> Result<Vec<FactRef>, Fault> {
    if !(1..=16).contains(&facts.len())
        || facts
            .iter()
            .enumerate()
            .any(|(i, f)| facts[..i].contains(f))
    {
        return Err(Fault::new(-32602, "Select 1 to 16 distinct facts"));
    }
    Ok(facts)
}

impl Memory {
    pub(super) fn call(self, key: impl FnOnce() -> RequestKey) -> Result<Call, Fault> {
        Ok(match self {
            Self::Bind {
                session,
                organization,
                project,
                workspace,
            } => {
                for label in [&organization, &project, &workspace].into_iter().flatten() {
                    ProfileId::new(label.clone()).map_err(invalid)?;
                }
                Call::MemoryBind {
                    key: key(),
                    session,
                    space: Space {
                        organization,
                        project,
                        workspace,
                    },
                }
            }
            Self::Add {
                target,
                scope,
                kind,
                source,
                retention,
            } => {
                if source.trim().is_empty()
                    || source.len() > 256
                    || source.chars().any(char::is_control)
                {
                    return Err(Fault::new(
                        -32602,
                        "Source must be 1 to 256 UTF-8 bytes without control characters",
                    ));
                }
                Call::Remember {
                    key: key(),
                    session: target.session,
                    task: target.task,
                    scope,
                    kind,
                    source,
                    body: read_body(io::stdin().lock())?,
                    ttl_secs: retention.ttl,
                }
            }
            Self::Search {
                target,
                query,
                budget,
            } => {
                if query.len() > 512 {
                    return Err(Fault::new(-32602, "Query exceeds 512 UTF-8 bytes"));
                }
                Call::Recall {
                    session: target.session,
                    task: target.task,
                    query,
                    budget: budget.into(),
                }
            }
            Self::Compact {
                target,
                facts,
                max_bytes,
                retention,
            } => Call::Compact {
                key: key(),
                session: target.session,
                task: target.task,
                facts: selection(facts)?,
                max_bytes,
                ttl_secs: retention.ttl,
            },
            Self::Grant {
                session,
                fact,
                to,
                lifetime,
            } => Call::MemoryGrant {
                key: key(),
                session,
                fact,
                to,
                ttl_secs: lifetime.ttl,
            },
            Self::Revoke { session, fact, to } => Call::MemoryRevoke {
                key: key(),
                session,
                fact,
                to,
            },
            Self::Forget { session, fact } => Call::Forget {
                key: key(),
                session,
                fact,
            },
            Self::Attach {
                session,
                task,
                facts,
                budget,
            } => Call::Attach {
                key: key(),
                session,
                task,
                facts: selection(facts)?,
                budget: budget.into(),
            },
            Self::Reindex => Call::Reindex { key: key() },
            Self::List {
                target,
                after,
                limit,
            } => Call::Memories {
                session: target.session,
                task: target.task,
                after,
                limit,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parses(args: &[&str]) -> bool {
        crate::Cli::try_parse_from(
            ["superquinch", "memory"]
                .into_iter()
                .chain(args.iter().copied()),
        )
        .is_ok()
    }

    #[test]
    fn facts_are_bounded_utf8_with_input_safe_errors() {
        let exact = "é".repeat(2048);
        assert_eq!(read_body(exact.as_bytes()).unwrap().as_str(), exact);
        for invalid in [
            b" \n".as_slice(),
            b"private-input\xff",
            &b"private-input".repeat(400),
        ] {
            let error = read_body(invalid).unwrap_err();
            assert_eq!(error.code, -32602);
            assert!(!error.message.contains("private-input"));
        }
    }

    #[test]
    fn repeated_fact_arguments_share_a_single_limit() {
        let id = FactRef::generate();
        assert!(selection(vec![id, id]).is_err());
        let mut full: Vec<_> = (0..16).map(|_| FactRef::generate()).collect();
        assert!(selection(full.clone()).is_ok());
        full.push(id);
        assert!(selection(full).is_err());
    }

    #[test]
    fn memory_flags_use_wire_names_and_finite_limits() {
        let owner = SessionRef::generate().to_string();
        let fact = FactRef::generate().to_string();
        assert!(!parses(&["bind", &owner, "--workspace", "unbound"]));
        assert!(parses(&[
            "add",
            &owner,
            "--source",
            "doc",
            "--kind",
            "failed_approach",
            "--scope",
            "task"
        ]));
        assert!(!parses(&[
            "add", &owner, "--source", "doc", "--ttl", "31536001"
        ]));
        assert!(!parses(&[
            "add",
            &owner,
            "--source",
            "doc",
            "body-on-command-line"
        ]));
        assert!(!parses(&["list", &owner, "--limit", "33"]));
        assert!(!parses(&[
            "compact",
            &owner,
            "--fact",
            &fact,
            "--max-bytes",
            "0"
        ]));
        assert!(!parses(&[
            "attach",
            &owner,
            &TaskRef::generate().to_string()
        ]));
    }
}
