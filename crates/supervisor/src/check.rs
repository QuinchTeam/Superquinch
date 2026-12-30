//! Dedicated role for a pinned, operator-approved verification command.
//! No provider environment, shell expansion, interactive input or automatic retry.

use std::{fs::File, io::Read, time::Duration};

use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    time::timeout,
};

use crate::{
    Error, Program,
    worker::{WORKERS, Worker, communication},
};

const OUTPUT_LIMIT: u64 = 64 * 1024;
const FILE_LIMIT: u64 = 8 * 1024 * 1024;

/// Bounded, untrusted process output. Deliberately has no Debug or serialization.
/// Extract an allowlisted location and discard the raw streams.
pub struct CheckOutput {
    /// Zero means normal success. A signal can leave no code.
    pub exit: Option<i32>,
    /// Complete standard output, including partial diagnostic lines.
    pub stdout: Vec<u8>,
    /// Complete standard error, including partial diagnostic lines.
    pub stderr: Vec<u8>,
}

impl Program {
    /// Run a previously authorized check. The caller must authenticate the
    /// private policy and supply only its exact pinned argument vector.
    /// A command can run code with the user's rights. This is not a sandbox.
    pub async fn run_check(
        &self,
        expected: [u8; 32],
        args: &[String],
        deadline: Duration,
    ) -> Result<CheckOutput, Error> {
        if expected != self.sha256() {
            return Err(Error::UntrustedPath);
        }
        if deadline.is_zero()
            || deadline > Duration::from_secs(600)
            || args.len() > 64
            || args
                .iter()
                .any(|arg| arg.len() > 2048 || arg.chars().any(char::is_control))
            || args.iter().map(String::len).sum::<usize>() > 16 * 1024
        {
            return Err(Error::InvalidRequest);
        }
        let _permit = WORKERS.try_acquire().map_err(|_| Error::Busy)?;
        let (scratch, home) = self.scratch_home()?;
        let mut command = self.command().await?;
        command.current_dir(self.workspace()).args(args);
        for variable in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TMPDIR",
            "TMP",
            "TEMP",
        ] {
            command.env(variable, &home);
        }
        command
            .env("CARGO_TARGET_DIR", home.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("GIT_TERMINAL_PROMPT", "0");
        let outcome = bounded_output(command, deadline).await;
        // A build can create many artifacts. Never walk its output tree on
        // the cooperative runtime thread that serves unrelated commands.
        tokio::task::spawn_blocking(move || scratch.close())
            .await
            .map_err(|_| Error::Cleanup)?
            .map_err(|_| Error::Cleanup)?;
        outcome
    }

    /// True for portable, bounded workspace-relative criterion file names.
    /// Call criterion_hash to check the filesystem as well.
    pub fn valid_criterion_path(relative: &str) -> bool {
        if relative.len() > 512
            || relative.contains(['\\', ':'])
            || relative.chars().any(char::is_control)
        {
            return false;
        }
        relative.split('/').all(|part| {
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            !part.is_empty()
                && !part.ends_with([' ', '.'])
                && !part.eq_ignore_ascii_case(".git")
                && !matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                && !stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|n| {
                        matches!(n, "¹" | "²" | "³")
                            || n.len() == 1 && n.as_bytes()[0].is_ascii_digit()
                    })
        })
    }

    /// Hash one policy-selected regular file, at most 8 MiB. Walk without
    /// following symlinks. This performs blocking I/O outside the owner loop.
    pub fn criterion_hash(&self, relative: &str) -> Result<[u8; 32], Error> {
        if !Self::valid_criterion_path(relative) {
            return Err(Error::UntrustedPath);
        }
        let file = open(self, relative)?;
        let meta = file.metadata().map_err(|_| Error::UntrustedPath)?;
        if !meta.is_file() || meta.len() > FILE_LIMIT {
            return Err(Error::UntrustedPath);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err(Error::UntrustedPath);
            }
        }
        let mut reader = file.take(meta.len() + 1);
        let mut hash = Sha256::new();
        let mut block = [0; 16384];
        loop {
            let n = reader.read(&mut block).map_err(|_| Error::UntrustedPath)?;
            if n == 0 {
                break;
            }
            hash.update(&block[..n]);
        }
        if reader.limit() != 1 {
            return Err(Error::UntrustedPath);
        }
        Ok(hash.finalize().into())
    }
}

#[cfg(unix)]
fn open(program: &Program, relative: &str) -> Result<File, Error> {
    use rustix::fs::{Mode, OFlags, open, openat};
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = open(
        program.workspace(),
        flags | OFlags::DIRECTORY,
        Mode::empty(),
    )
    .map_err(|_| Error::UntrustedPath)?;
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        let mode = if parts.peek().is_some() {
            flags | OFlags::DIRECTORY
        } else {
            flags
        };
        fd = openat(&fd, part, mode, Mode::empty()).map_err(|_| Error::UntrustedPath)?;
    }
    Ok(fd.into())
}

#[cfg(windows)]
fn open(program: &Program, relative: &str) -> Result<File, Error> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let mut path = program.workspace().to_owned();
    for part in relative.split('/') {
        path.push(part);
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| Error::UntrustedPath)?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Error::UntrustedPath);
        }
    }
    File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| Error::UntrustedPath)
}

pub(super) async fn bounded_output(
    command: tokio::process::Command,
    deadline: Duration,
) -> Result<CheckOutput, Error> {
    let mut worker = Worker::spawn(command)?;
    let result = timeout(deadline, collect(&mut worker))
        .await
        .unwrap_or(Err(Error::Timeout));
    if !worker.reaped() {
        worker.terminate().await?;
    }
    result
}

async fn collect(worker: &mut Worker) -> Result<CheckOutput, Error> {
    let (stdin, stdout, stderr) = worker.pipes()?;
    drop(stdin);
    let (stdout, stderr) = tokio::try_join!(
        read(stdout, Error::OutputLimit),
        read(stderr, Error::DiagnosticsLimit)
    )?;
    let exit = match worker.wait().await {
        Ok(()) => Some(0),
        Err(Error::Exited(code)) => code,
        Err(e) => return Err(e),
    };
    Ok(CheckOutput {
        exit,
        stdout,
        stderr,
    })
}

async fn read(pipe: impl AsyncRead + Unpin, limit: Error) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    pipe.take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(communication)?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err(limit);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::program::{fixture_binary, scratch};

    #[test]
    fn verify_paths_never_include_workspace_escapes_or_windows_devices() {
        for invalid in [
            "",
            "/absolute",
            "app/../other",
            "a/./b",
            "a//b",
            "a\\b",
            ".git/config",
            "file:stream",
            "dir.",
            "PRN.TXT",
            "nul .txt",
            "C:/config",
            "obj/LPT3",
            "COM¹.dat",
            "aux",
            "q\nr",
        ] {
            assert!(!Program::valid_criterion_path(invalid), "{invalid:?}");
        }
        assert!(Program::valid_criterion_path("tests/queue rules_ñ.rs"));
    }

    #[tokio::test]
    async fn check_role_rejects_invalid_invocations_before_startup() {
        let tools = scratch().unwrap();
        let workspace = scratch().unwrap();
        let file = fixture_binary(tools.path()).unwrap();
        let program = Program::check(&file, workspace.path()).unwrap();
        let pin = program.sha256();
        assert!(matches!(
            program
                .run_check([0; 32], &[], Duration::from_secs(1))
                .await,
            Err(Error::UntrustedPath)
        ));
        for args in [
            vec!["bad\0arg".into()],
            vec!["x".repeat(2049)],
            vec![String::new(); 65],
        ] {
            assert!(matches!(
                program.run_check(pin, &args, Duration::from_secs(1)).await,
                Err(Error::InvalidRequest)
            ));
        }
        for deadline in [Duration::ZERO, Duration::from_secs(601)] {
            assert!(matches!(
                program.run_check(pin, &[], deadline).await,
                Err(Error::InvalidRequest)
            ));
        }
    }
}
