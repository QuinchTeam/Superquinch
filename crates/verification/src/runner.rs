use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use superquinch_supervisor::{Error as ProcessError, Program};

use crate::{Check, Error, Evidence, Finding, Reason, diagnostics::location, digest, hex};

/// A process observation awaiting a fresh workspace and private policy check.
/// It cannot be deserialized, cloned or used to authorize integration directly.
pub struct Attempt(Evidence);

impl Attempt {
    /// Require unchanged workspace and current policy even on a nonzero exit.
    pub fn seal(self, after: &str, current_policy: &str) -> Result<Evidence, Error> {
        self.0.validate(current_policy, after)?;
        Ok(self.0)
    }
}

/// Revalidate the exact executable and files without launching a process.
/// This is useful when consuming previously recorded evidence.
pub async fn recheck(
    check: &Check,
    approved: &str,
    workspace: &Path,
    excluded: &[PathBuf],
) -> Result<(), Error> {
    if check.digest()? != approved {
        return Err(Error::Policy);
    }
    preflight(check, workspace, excluded).await.map(|_| ())
}

async fn preflight(
    check: &Check,
    workspace: &Path,
    excluded: &[PathBuf],
) -> Result<Program, Error> {
    let check = check.clone();
    let workspace = workspace.to_owned();
    let excluded = excluded.to_vec();
    tokio::task::spawn_blocking(move || {
        let program = Program::check_excluding(&check.binary, &workspace, &excluded)
            .map_err(|_| Error::Criterion)?;
        if hex(&program.sha256()) != check.sha256 {
            return Err(Error::Criterion);
        }
        for pin in &check.files {
            let hash = program
                .criterion_hash(&pin.path)
                .map_err(|_| Error::Criterion)?;
            if hex(&hash) != pin.sha256 {
                return Err(Error::Criterion);
            }
        }
        Ok(program)
    })
    .await
    .map_err(|_| Error::Execution)?
}

/// Execute once under the supplied, independently approved check digest.
/// The owner must authorize this workspace and exclude all other protected
/// roots, including daemon state. Supply a complete checkout fingerprint.
/// The host must call [Attempt::seal] with newly measured state after return.
pub async fn run(
    check: &Check,
    approved: &str,
    workspace: &Path,
    excluded: &[PathBuf],
    before: &str,
) -> Result<Attempt, Error> {
    let policy = check.digest()?;
    if policy != approved {
        return Err(Error::Policy);
    }
    if !digest(before) {
        return Err(Error::Stale);
    }
    let program = preflight(check, workspace, excluded).await?;
    // Check::digest has already required a 64-byte lowercase hexadecimal pin.
    let mut expected = [0u8; 32];
    for (i, byte) in expected.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&check.sha256[2 * i..2 * i + 2], 16).map_err(|_| Error::Policy)?;
    }
    let result = program
        .run_check(
            expected,
            &check.args,
            Duration::from_millis(check.timeout_ms),
        )
        .await;
    let (exit, reason, location) = match result {
        Ok(output) => {
            let reason = match output.exit {
                Some(0) => None,
                Some(_) => Some(Reason::Exit),
                None => Some(Reason::Signal),
            };
            let loc =
                reason.and_then(|_| location(&output.stderr).or_else(|| location(&output.stdout)));
            (output.exit, reason, loc)
        }
        Err(error) => {
            let reason = match error {
                ProcessError::Timeout => Reason::Timeout,
                ProcessError::OutputLimit => Reason::OutputLimit,
                ProcessError::DiagnosticsLimit => Reason::DiagnosticsLimit,
                ProcessError::UntrustedPath => return Err(Error::Criterion),
                ProcessError::Cleanup => return Err(Error::Cleanup),
                _ => return Err(Error::Execution),
            };
            (None, Some(reason), None)
        }
    };
    if preflight(check, workspace, excluded).await? != program {
        return Err(Error::Criterion);
    }
    let finding = reason
        .map(|r| Finding::from_check(check, r, location))
        .transpose()?;
    Ok(Attempt(Evidence {
        check: check.name.clone(),
        kind: check.kind,
        policy,
        revision: before.into(),
        passed: exit == Some(0),
        exit,
        finding,
    }))
}
