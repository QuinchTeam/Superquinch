//! An authenticated operator may submit feedback. Only a fresh supervised
//! check can create successful evidence for an integration review.
use super::*;
use superquinch_protocol::{CheckResult, Finding, ReviewInput, ReviewSource};
use superquinch_verification::{self as verify, Corrections, Decision, Evidence, Feedback, Source};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Proof {
    corrections: Corrections,
    evidence: Option<Evidence>,
    pub(super) view: CheckResult,
    pub(super) offered: bool,
}

pub(super) fn feedback(input: &ReviewInput) -> Result<Feedback, Fault> {
    let feedback = Feedback {
        source: match input.source {
            ReviewSource::Human => Source::Human,
            ReviewSource::Runtime => Source::Runtime,
            ReviewSource::Log => Source::Log,
            ReviewSource::Browser => Source::Browser,
            ReviewSource::Review => Source::Review,
        },
        location: input.location.clone(),
        constraint: input.constraint.clone(),
        remediation: input.remediation.clone(),
    };
    feedback.finding().map_err(|_| stale())?;
    Ok(feedback)
}

fn finding(f: verify::Finding) -> Finding {
    let reason = match f.reason {
        verify::Reason::Exit => "exit",
        verify::Reason::Signal => "signal",
        verify::Reason::Timeout => "timeout",
        verify::Reason::OutputLimit => "output_limit",
        verify::Reason::DiagnosticsLimit => "diagnostics_limit",
        verify::Reason::External(kind) => match kind {
            Source::Human => "human",
            Source::Runtime => "runtime",
            Source::Log => "log",
            Source::Browser => "browser",
            Source::Review => "review",
        },
    };
    Finding {
        reason: reason.into(),
        location: f.location,
        constraint: f.constraint,
        remediation: f.remediation,
        fingerprint: f.fingerprint,
    }
}

fn decision(d: Decision) -> String {
    match d {
        Decision::Correct => "correct",
        Decision::Repeated => "repeated",
        Decision::Passed => "passed",
        Decision::Exhausted => "exhausted",
        Decision::Expired => "expired",
    }
    .into()
}

impl Proof {
    pub(super) fn validate(&self) -> anyhow::Result<()> {
        self.corrections.validate()?;
        let v = &self.view;
        if let Some(e) = &self.evidence {
            e.validate(&v.policy, &v.revision)?;
            anyhow::ensure!(
                v.check == e.check
                    && v.passed == (e.passed && v.decision != "expired")
                    && v.exit == e.exit
                    && v.finding == e.finding.clone().map(finding),
                "inconsistent evidence"
            );
        } else {
            anyhow::ensure!(
                !v.passed && v.exit.is_none() && v.finding.is_some(),
                "unverified success"
            );
        }
        anyhow::ensure!(
            v.remaining == self.corrections.remaining() && v.passed == (v.decision == "passed"),
            "invalid correction state"
        );
        Ok(())
    }

    pub(super) fn current(&self, policy: &str, revision: &str) -> bool {
        self.view.passed
            && self
                .evidence
                .as_ref()
                .is_some_and(|e| e.certifies(policy, revision))
    }

    pub(super) async fn run(
        job: &Job,
        repo: &git::Repository,
        lease: &Lease,
        name: &str,
        revision: &str,
    ) -> Result<Self, Fault> {
        let check = job.policy.check(name)?;
        let policy = check.digest().map_err(|_| denied())?;
        let mut corrections = match lease.proofs.get(name) {
            Some(last) if !last.view.passed => last.corrections.clone(),
            _ => Corrections::new(&policy, job.policy.max_corrections, lease.deadline_ms)
                .map_err(|_| stale())?,
        };
        let tree = lease.ready()?;
        let before = repo.inspect(tree).await.map_err(git_error)?;
        if before.fingerprint != revision {
            return Err(stale());
        }
        if before.locked || !before.outside_claims.is_empty() {
            return Err(conflict());
        }
        let (evidence, outcome, diagnostic) = if let Call::Feedback {
            feedback: input, ..
        } = &job.call
        {
            let item = feedback(input)?;
            let result = corrections
                .feedback(&item, &policy, now_ms())
                .map_err(|_| closed())?;
            (None, result, Some(item.finding().map_err(|_| stale())?))
        } else {
            let path = repo.path(tree).await.map_err(git_error)?;
            let excluded = [
                job.data.clone(),
                job.policy.root.clone(),
                job.policy.managed_root.clone(),
            ];
            job.check_policy()?;
            let attempt = verify::run(check, &policy, &path, &excluded, revision)
                .await
                .map_err(|e| match e {
                    verify::Error::Cleanup => uncertain(),
                    verify::Error::Execution => Fault::new(-32036, "Check failed to launch"),
                    _ => stale(),
                })?;
            let after = repo.inspect(tree).await.map_err(git_error)?;
            if after.locked || !after.outside_claims.is_empty() {
                return Err(conflict());
            }
            job.check_policy()?;
            let evidence = attempt
                .seal(&after.fingerprint, &policy)
                .map_err(|_| stale())?;
            let result = corrections
                .review(&evidence, &policy, revision, now_ms())
                .map_err(|_| closed())?;
            let diagnostic = evidence.finding.clone();
            (Some(evidence), result, diagnostic)
        };
        let view = CheckResult {
            check: name.into(),
            policy,
            revision: revision.into(),
            passed: outcome == Decision::Passed,
            decision: decision(outcome),
            remaining: corrections.remaining(),
            exit: evidence.as_ref().and_then(|e| e.exit),
            finding: diagnostic.map(finding),
        };
        Ok(Self {
            corrections,
            evidence,
            view,
            offered: false,
        })
    }
}
