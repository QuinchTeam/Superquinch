//! Private system Git runner. Every subcommand and option is selected by this
//! crate. No script interpreter, user-selected executable or inherited config.
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop, ProcessGroup};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

use crate::Error;

const SYSTEM_GIT: &str = "/usr/bin/git";
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(20);

struct Child {
    handle: Box<dyn ChildWrapper>,
    done: bool,
}

impl Drop for Child {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.handle.start_kill();
        }
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "Sole workspace launcher, fixed root-owned system Git and scrubbed environment"
)]
fn command(cwd: &Path, args: &[&str]) -> Result<Command, Error> {
    let binary = fs::symlink_metadata(SYSTEM_GIT).map_err(|_| Error::Git)?;
    if !binary.is_file() || binary.uid() != 0 || binary.mode() & 0o022 != 0 {
        return Err(Error::Git);
    }
    let mut git = Command::new(SYSTEM_GIT);
    git.env_clear()
        .current_dir(cwd)
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("HOME", "/")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .arg("--no-pager")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for option in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "core.attributesFile=/dev/null",
        "core.excludesFile=/dev/null",
        "core.untrackedCache=false",
        "core.fileMode=true",
        "core.autocrlf=false",
        "protocol.allow=never",
        "submodule.recurse=false",
        "branch.autoSetupMerge=false",
        "gc.auto=0",
        "maintenance.auto=false",
        "checkout.workers=1",
        "color.ui=false",
        "worktree.useRelativePaths=false",
    ] {
        git.args(["-c", option]);
    }
    git.args(args);
    Ok(git)
}

async fn execute(command: Command) -> Result<(i32, Vec<u8>), Error> {
    let mut group = CommandWrap::from(command);
    group.wrap(KillOnDrop).wrap(ProcessGroup::leader());
    #[cfg(target_os = "linux")]
    group.wrap(process_wrap::tokio::PropagateThreadDeath::default());
    let mut child = Child {
        handle: group.spawn().map_err(|_| Error::Git)?,
        done: false,
    };
    let stdout = child.handle.stdout().take().ok_or(Error::Git)?;
    let run = async {
        let mut bytes = Vec::new();
        stdout
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| Error::Io)?;
        if bytes.len() as u64 > MAX_OUTPUT {
            return Err(Error::Limit);
        }
        let status = child.handle.wait().await.map_err(|_| Error::Git)?;
        child.done = true;
        Ok((status.code().ok_or(Error::Git)?, bytes))
    };
    let result = timeout(DEADLINE, run).await.unwrap_or(Err(Error::Timeout));
    if !child.done {
        let _ = child.handle.start_kill();
        timeout(Duration::from_secs(2), child.handle.wait())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(|_| Error::Git)?;
        child.done = true;
    }
    result
}

pub(super) async fn run(cwd: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    match execute(command(cwd, args)?).await? {
        (0, bytes) => Ok(bytes),
        _ => Err(Error::Git),
    }
}

pub(super) async fn line(cwd: &Path, args: &[&str]) -> Result<String, Error> {
    let bytes = run(cwd, args).await?;
    let text = std::str::from_utf8(&bytes).map_err(|_| Error::UnsafePath)?;
    let line = text.strip_suffix('\n').ok_or(Error::Git)?;
    if line.is_empty() || line.chars().any(char::is_control) {
        return Err(Error::Git);
    }
    Ok(line.to_owned())
}

pub(super) fn records(bytes: &[u8]) -> Result<impl Iterator<Item = &str>, Error> {
    if !bytes.is_empty() && !bytes.ends_with(&[0]) {
        return Err(Error::Git);
    }
    Ok(std::str::from_utf8(bytes)
        .map_err(|_| Error::UnsafePath)?
        .split_terminator('\0'))
}

pub(super) async fn preview(
    cwd: &Path,
    objects: &Path,
    scratch: &Path,
    source: &str,
    destination: &str,
) -> Result<(bool, Vec<u8>), Error> {
    let mut cmd = command(
        cwd,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "-z",
            "--no-messages",
            destination,
            source,
        ],
    )?;
    // merge-tree writes new objects even in review mode. Direct every write
    // into the private scratch area and only read existing repository objects.
    cmd.env("GIT_OBJECT_DIRECTORY", scratch)
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects);
    match execute(cmd).await? {
        (code @ (0 | 1), output) => Ok((code == 1, output)),
        _ => Err(Error::Git),
    }
}
