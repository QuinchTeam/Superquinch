//! Workspace commands use registered repository names and exact revisions.
//! The owner resolves filesystem paths and controls every executable.
use clap::{Args, Subcommand};
use serde::{Deserialize, de::value::StrDeserializer};
use superquinch_core::ProfileId;
use superquinch_protocol::{
    Call, Fault, RequestKey, ReviewInput, ReviewSource, SessionRef, TaskRef,
};

#[derive(Subcommand)]
pub(crate) enum Workspace {
    /// Inspect a repository registered in the private workspaces.json policy.
    Repo { name: String },
    /// Reserve a branch, checkout and relative file claims for an assigned task.
    Reserve {
        #[arg(value_name = "REPO")]
        repository: String,
        session: SessionRef,
        task: TaskRef,
        /// Exact commit reported by workspace repo.
        #[arg(long, value_name = "SHA")]
        base: String,
        /// Repeat for up to 32 files or directories the task may change.
        #[arg(long = "claim", required = true, value_name = "RELATIVE")]
        claims: Vec<String>,
    },
    /// Materialize the reserved checkout.
    Create { task: TaskRef },
    /// Reconcile ownership after an interrupted operation.
    Reconcile { task: TaskRef },
    /// List managed worktrees and their recorded states.
    List,
    /// Inspect changes, claim violations and the current revision fingerprint.
    Inspect { task: TaskRef },
    /// Read bounded staged, unstaged and committed diffs.
    Diff { task: TaskRef },
    /// Preview integration and conflicts without merging or publishing.
    Integration { task: TaskRef },
    /// Retire a clean owned checkout at the inspected revision.
    Retire {
        task: TaskRef,
        /// Exact fingerprint reported by workspace inspect.
        #[arg(long, value_name = "DIGEST")]
        revision: String,
    },
    /// Run one approved check. A failed check prints evidence and exits nonzero.
    Check(Check),
    /// Record a review finding. Avoid secrets in command arguments.
    Feedback {
        #[command(flatten)]
        check: Check,
        /// human, browser, runtime, review or log.
        #[arg(long, value_parser = review_source)]
        source: ReviewSource,
        /// Relative path with optional line and column numbers.
        #[arg(long, value_name = "PATH")]
        location: Option<String>,
        /// Constraint violated at this revision.
        #[arg(long, value_name = "TEXT")]
        constraint: String,
        /// Action the assignee should take.
        #[arg(long, value_name = "TEXT")]
        remediation: String,
    },
    /// Read the latest evidence for each check. See session history for earlier runs.
    Evidence { task: TaskRef },
}

#[derive(Args)]
pub(crate) struct Check {
    task: TaskRef,
    name: String,
    /// Exact fingerprint reported by workspace inspect.
    #[arg(long, value_name = "DIGEST")]
    revision: String,
}

fn review_source(value: &str) -> Result<ReviewSource, serde::de::value::Error> {
    ReviewSource::deserialize(StrDeserializer::new(value))
}

fn repository_name(value: String) -> Result<ProfileId, Fault> {
    ProfileId::new(value).map_err(|_| {
        Fault::new(
            -32602,
            "Repository name must be 1 to 64 ASCII letters, digits, underscores or hyphens",
        )
    })
}

impl Workspace {
    pub(super) fn call(self, key: impl FnOnce() -> RequestKey) -> Result<Call, Fault> {
        Ok(match self {
            Self::Repo { name } => Call::Repo {
                repository: repository_name(name)?,
            },
            Self::Reserve {
                repository,
                session,
                task,
                base,
                claims,
            } => Call::WorkspaceReserve {
                key: key(),
                repository: repository_name(repository)?,
                session,
                task,
                base,
                claims,
            },
            Self::Create { task } => Call::WorkspaceCreate { key: key(), task },
            Self::Reconcile { task } => Call::WorkspaceReconcile { key: key(), task },
            Self::List => Call::Workspaces {},
            Self::Inspect { task } => Call::WorkspaceInspect { task },
            Self::Diff { task } => Call::WorkspaceDiff { task },
            Self::Integration { task } => Call::Integration { task },
            Self::Retire { task, revision } => Call::WorkspaceRetire {
                key: key(),
                task,
                revision,
            },
            Self::Check(Check {
                task,
                name,
                revision,
            }) => Call::Check {
                key: key(),
                task,
                check: name,
                revision,
            },
            Self::Feedback {
                check:
                    Check {
                        task,
                        name,
                        revision,
                    },
                source,
                location,
                constraint,
                remediation,
            } => Call::Feedback {
                key: key(),
                task,
                check: name,
                revision,
                feedback: ReviewInput {
                    source,
                    location,
                    constraint,
                    remediation,
                },
            },
            Self::Evidence { task } => Call::Evidence { task },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Action;
    use clap::Parser;

    fn action(args: &[&str]) -> Result<Action, Fault> {
        let cli = crate::Cli::try_parse_from(
            ["superquinch", "workspace"]
                .into_iter()
                .chain(args.iter().copied()),
        )
        .map_err(|_| Fault::invalid_params())?;
        let crate::Command::Local(cmd) = cli.command else {
            panic!("expected local command")
        };
        cmd.action(cli.key)
    }

    #[test]
    fn reservations_use_registered_names_and_require_explicit_claims() {
        let session = SessionRef::generate().to_string();
        let task = TaskRef::generate().to_string();
        let key = RequestKey::generate();
        let head = "b".repeat(40);
        assert!(action(&["repo", "../repo"]).is_err());
        assert!(action(&["reserve", "demo", &session, &task, "--base", &head]).is_err());
        let huge = "x".repeat(superquinch_protocol::MAX_FRAME);
        assert!(matches!(
            action(&[
                "reserve", "demo", &session, &task, "--base", &head, "--claim", &huge
            ]),
            Err(Fault { code: -32602, .. })
        ));
        assert!(matches!(
            action(&["reserve","demo",&session,&task,"--base",&head,"--claim","src","--claim","notes.md","--key",&key.to_string()]),
            Ok(Action::Rpc(Call::WorkspaceReserve{key:k,base,claims,..}))
            if k==key && base==head && claims==["src","notes.md"]
        ));
    }

    #[test]
    fn mutations_require_an_explicit_revision_and_reads_reject_keys() {
        let task = TaskRef::generate().to_string();
        for operation in ["inspect", "integration", "diff", "evidence"] {
            assert!(action(&[operation, &task]).is_ok());
            assert!(
                action(&[
                    operation,
                    &task,
                    "--key",
                    &RequestKey::generate().to_string()
                ])
                .is_err()
            );
        }
        assert!(action(&["check", &task, "test"]).is_err());
        assert!(action(&["retire", &task]).is_err());
        let revision = "a".repeat(64);
        for source in ["human", "browser", "runtime", "review", "log"] {
            assert!(matches!(
                action(&["feedback",&task,"test","--revision",&revision,
                    "--source",source,"--constraint","valid response","--remediation","correct encoder"]),
                Ok(Action::Rpc(Call::Feedback{revision:r,check,feedback,..}))
                    if r==revision && check=="test" && feedback.location.is_none()
            ));
        }
    }
}
