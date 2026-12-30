//! Offline, owner-only recovery. An archive consists solely of a validated
//! pre-upgrade database and a fixed-format manifest. No policy files, provider
//! homes, external worktrees or IPC state are copied.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use superquinch_ipc::{DataDir, MaintenanceGuard, directory_identity};
use superquinch_protocol::{Call, Fault, Outcome, PlanRef, Reply, RequestKey};
use superquinch_storage::{Store, Version};
use tempfile::{Builder, TempDir, TempPath};

use crate::{owner::Owner, turns::Admission};

#[cfg(test)]
mod tests;

const STATE: &str = "state.sqlite3";
const REHEARSAL: &str = "rehearsal.sqlite3";
const IMAGE: &str = "snapshot.sqlite3";
const MANIFEST: &str = "archive.json";
const INCOMPLETE: &str = "recovery-incomplete";
const FORMAT: u32 = 1;
const ERROR: i32 = -32095;

fn invalid() -> Fault {
    Fault::new(
        ERROR,
        "Backup or database failed integrity, compatibility or recovery checks",
    )
}
fn unsafe_path() -> Fault {
    Fault::new(
        ERROR,
        "Use private absolute paths outside repositories and a new, separate destination",
    )
}
fn write_failed() -> Fault {
    Fault::new(
        ERROR,
        "Recovery write failed. Check free space and use a fresh destination",
    )
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    schema: i64,
    revision: u64,
    cursor: u64,
    bytes: u64,
    sha256: String,
}

/// Body-free positions from the input and the rehearsed or restored copy.
/// Reconciliation and explicit cancellations may add events and receipts.
#[derive(Serialize)]
pub struct Report {
    source_schema: i64,
    source_revision: u64,
    source_cursor: u64,
    upgraded_schema: i64,
    revision: u64,
    cursor: u64,
    unfinished_plans: usize,
    cancelled_plans: usize,
}

fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

// Never let an incomplete restoration or an archive masquerade as a live store.
pub(super) fn require_store(dir: &DataDir) -> Result<(), Fault> {
    check_markers(dir.path())
}

fn check_markers(root: &Path) -> Result<(), Fault> {
    if [INCOMPLETE, MANIFEST, IMAGE, REHEARSAL]
        .iter()
        .all(|name| absent(&root.join(name)))
    {
        Ok(())
    } else {
        Err(Fault::new(
            ERROR,
            "Archive or incomplete recovery directory cannot serve as a store",
        ))
    }
}

fn check_root(path: &Path) -> Result<(), Fault> {
    if !path.is_absolute()
        || path.to_str().is_none()
        || path.ancestors().any(|dir| !absent(&dir.join(".git")))
    {
        return Err(unsafe_path());
    }
    Ok(())
}

struct Offline {
    dir: DataDir,
    // Same owner as the daemon on every platform. Never accept a client.
    _lock: MaintenanceGuard,
}

impl Offline {
    fn lock(dir: DataDir) -> Result<Self, Fault> {
        let lock = dir.maintenance().map_err(|_| {
            Fault::new(
                ERROR,
                "Cannot obtain exclusive local ownership. Stop the daemon and check the directory",
            )
        })?;
        Ok(Self { dir, _lock: lock })
    }

    fn existing(path: &Path) -> Result<Self, Fault> {
        let dir = DataDir::existing(path).map_err(|_| unsafe_path())?;
        check_root(dir.path())?;
        Self::lock(dir)
    }

    fn destination(&self, path: &Path) -> Result<Self, Fault> {
        let parent = path.parent().ok_or_else(unsafe_path)?;
        if path.to_str().is_none()
            || path
                .file_name()
                .is_none_or(|s| s.eq_ignore_ascii_case(".git"))
        {
            return Err(unsafe_path());
        }
        // Prove local drive and no links before any repository metadata access.
        // The untrusted leaf may be a redirect and must not be traversed.
        directory_identity(parent).map_err(|_| unsafe_path())?;
        check_root(parent)?;
        // Compare physical identities, including case aliases on Windows.
        let source = directory_identity(self.dir.path()).map_err(|_| unsafe_path())?;
        for parent in path.ancestors().skip(1).filter(|p| p.file_name().is_some()) {
            if directory_identity(parent).map_err(|_| unsafe_path())? == source {
                return Err(unsafe_path());
            }
        }
        let dir = DataDir::create_new(path).map_err(|_| unsafe_path())?;
        let dest = Self::lock(dir)?;
        // An unexpected occupant must never be overwritten or incorporated into the copy.
        if fs::read_dir(path)
            .map_err(|_| unsafe_path())?
            .next()
            .is_some()
        {
            return Err(unsafe_path());
        }
        new_file(&path.join(INCOMPLETE))?
            .sync_all()
            .map_err(|_| write_failed())?;
        sync_dir(path)?;
        sync_dir(path.parent().ok_or_else(unsafe_path)?)?;
        Ok(dest)
    }

    fn finish(self) -> Result<(), Fault> {
        sync_dir(self.dir.path())?;
        fs::remove_file(self.dir.path().join(INCOMPLETE)).map_err(|_| write_failed())?;
        sync_dir(self.dir.path())
    }

    fn empty(&self) -> Result<TempPath, Fault> {
        Builder::new()
            .prefix("stage-")
            .tempfile_in(self.dir.path())
            .map(|file| file.into_temp_path())
            .map_err(|_| write_failed())
    }

    fn publish(&self, staged: TempPath, name: &str) -> Result<(), Fault> {
        OpenOptions::new()
            .write(true)
            .open(&staged)
            .and_then(|file| file.sync_all())
            .map_err(|_| write_failed())?;
        staged
            .persist_noclobber(self.dir.path().join(name))
            .map_err(|_| write_failed())?;
        self.dir.validate_file(name).map_err(|_| unsafe_path())
    }
}

fn new_file(path: &Path) -> Result<File, Fault> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|_| write_failed())
}

fn sync_dir(_path: &Path) -> Result<(), Fault> {
    #[cfg(unix)]
    File::open(_path)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| write_failed())?;
    Ok(())
}

/// Capture an existing, stopped store into a fresh private sibling or separate
/// directory. Verify a staged upgrade before publishing the original version.
pub async fn backup(source: &Path, to: &Path) -> Result<Report, Fault> {
    let source = Offline::existing(source)?;
    require_store(&source.dir)?;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        source
            .dir
            .validate_file(&format!("{STATE}{suffix}"))
            .map_err(|_| unsafe_path())?;
    }
    let db = source.dir.path().join(STATE);
    if absent(&db) {
        return Err(invalid());
    }
    let target = source.destination(to)?;
    let snapshot = target.empty()?;
    let version = Store::snapshot(&db, &snapshot)
        .await
        .map_err(|_| invalid())?;
    let name = snapshot
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(unsafe_path)?;
    let file = target.dir.open_private(name).map_err(|_| unsafe_path())?;
    let rehearsal = rehearse(&target.dir, file, version, None, false).await?;
    let manifest = serde_json::to_vec(&rehearsal.manifest).map_err(|_| write_failed())?;
    rehearsal.scratch.close().map_err(|_| write_failed())?;
    target.publish(snapshot, IMAGE)?;
    let mut marker = new_file(&target.dir.path().join(MANIFEST))?;
    marker
        .write_all(&manifest)
        .and_then(|()| marker.sync_all())
        .map_err(|_| write_failed())?;
    drop(marker);
    target.finish()?;
    Ok(rehearsal.report)
}

/// Check the archive and rehearse migration and crash reconciliation. Never
/// start the scheduler, invoke a provider, execute a tool or load a policy.
pub async fn verify(from: &Path) -> Result<Report, Fault> {
    let archive = Offline::existing(from)?;
    let rehearsal = archive.read(false).await?;
    rehearsal.scratch.close().map_err(|_| write_failed())?;
    Ok(rehearsal.report)
}

/// Restore only into a new directory. Any unfinished plans require explicit
/// cancellation on the restored copy to prevent automatic dispatch on boot.
pub async fn restore(from: &Path, destination: &Path, cancel_plans: bool) -> Result<Report, Fault> {
    let archive = Offline::existing(from)?;
    let rehearsal = archive.read(cancel_plans).await?;
    if rehearsal.report.unfinished_plans != 0 {
        return Err(Fault::new(
            ERROR,
            "Unfinished plans. Review the archive and restore with --cancel-plans to cancel them on the copy",
        ));
    }
    let target = archive.destination(destination)?;
    let staged = target.empty()?;
    let version = Store::snapshot(&rehearsal.scratch.path().join(REHEARSAL), &staged)
        .await
        .map_err(|_| write_failed())?;
    if version != rehearsal.upgraded {
        return Err(invalid());
    }
    rehearsal.scratch.close().map_err(|_| write_failed())?;
    target.publish(staged, STATE)?;
    target.finish()?;
    Ok(rehearsal.report)
}

impl Offline {
    async fn read(&self, cancel_plans: bool) -> Result<Rehearsal, Fault> {
        let root = self.dir.path();
        if !absent(&root.join(INCOMPLETE))
            || !absent(&root.join(STATE))
            || ["-wal", "-shm", "-journal"]
                .iter()
                .any(|s| !absent(&root.join(format!("{IMAGE}{s}"))))
        {
            return Err(invalid());
        }
        let manifest: Manifest =
            serde_json::from_slice(&self.dir.read_policy(MANIFEST).map_err(|_| invalid())?)
                .map_err(|_| invalid())?;
        let file = self.dir.open_private(IMAGE).map_err(|_| unsafe_path())?;
        if manifest.format != FORMAT
            || manifest.bytes != file.metadata().map_err(|_| invalid())?.len()
        {
            return Err(invalid());
        }
        let version = Version {
            schema: manifest.schema,
            revision: manifest.revision,
            cursor: manifest.cursor,
        };
        rehearse(&self.dir, file, version, Some(&manifest), cancel_plans).await
    }
}

struct Rehearsal {
    scratch: TempDir,
    manifest: Manifest,
    report: Report,
    upgraded: Version,
}

async fn rehearse(
    dir: &DataDir,
    file: File,
    version: Version,
    expected: Option<&Manifest>,
    cancel_plans: bool,
) -> Result<Rehearsal, Fault> {
    // Keep scratch files inside the trusted private directory, never shared tmp.
    let mut builder = Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let scratch = builder
        .prefix("rehearse-")
        .tempdir_in(dir.path())
        .map_err(|_| write_failed())?;
    // An unclean exit can leave this directory behind. It must never be a
    // bootable daemon store, including while verifying an active plan.
    new_file(&scratch.path().join(INCOMPLETE))?
        .sync_all()
        .map_err(|_| write_failed())?;
    sync_dir(scratch.path())?;
    let path = scratch.path().join(REHEARSAL);
    let bytes = file.metadata().map_err(|_| invalid())?.len();
    let sha256 = copy_image(file, new_file(&path)?, bytes)?;
    let manifest = Manifest {
        format: FORMAT,
        schema: version.schema,
        revision: version.revision,
        cursor: version.cursor,
        bytes,
        sha256,
    };
    if expected.is_some_and(|m| *m != manifest)
        || Store::verify(&path).await.map_err(|_| invalid())? != version
    {
        return Err(invalid());
    }
    // Only the private copy goes through migrations and command reconciliation.
    let mut owner = Owner::open(&path).await.map_err(|_| invalid())?;
    let plans = settle(&mut owner, cancel_plans).await;
    owner.close().await;
    let (unfinished_plans, cancelled_plans) = plans?;
    let upgraded = Store::verify(&path).await.map_err(|_| invalid())?;
    if upgraded.cursor < version.cursor || upgraded.revision < version.revision {
        return Err(invalid());
    }
    let report = Report {
        source_schema: version.schema,
        source_revision: version.revision,
        source_cursor: version.cursor,
        upgraded_schema: upgraded.schema,
        revision: upgraded.revision,
        cursor: upgraded.cursor,
        unfinished_plans,
        cancelled_plans,
    };
    Ok(Rehearsal {
        scratch,
        manifest,
        report,
        upgraded,
    })
}

fn copy_image(mut input: impl Read, mut output: impl Write, bytes: u64) -> Result<String, Fault> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 16384];
    let mut copied = 0;
    loop {
        let n = input.read(&mut buffer).map_err(|_| invalid())?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        if copied > bytes {
            return Err(invalid());
        }
        output.write_all(&buffer[..n]).map_err(|_| write_failed())?;
        hash.update(&buffer[..n]);
    }
    if copied != bytes || copied == 0 {
        return Err(invalid());
    }
    output.flush().map_err(|_| write_failed())?;
    use std::fmt::Write as _;
    let mut digest = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(digest, "{byte:02x}").map_err(|_| invalid())?;
    }
    Ok(digest)
}

async fn unfinished(owner: &mut Owner) -> Result<Vec<PlanRef>, Fault> {
    let Ok(Admission::Ready(Outcome::Result(Reply::Plans { plans }))) =
        owner.admit(Call::Plans {}).await
    else {
        return Err(invalid());
    };
    Ok(plans
        .into_iter()
        .filter(|p| !p.done)
        .map(|p| p.plan)
        .collect())
}

async fn settle(owner: &mut Owner, cancel: bool) -> Result<(usize, usize), Fault> {
    let plans = unfinished(owner).await?;
    if !cancel || plans.is_empty() {
        return Ok((plans.len(), 0));
    }
    for &plan in &plans {
        let command = Call::CancelPlan {
            key: RequestKey::generate(),
            plan,
            label: None,
        };
        if !matches!(owner.admit(command).await,
            Ok(Admission::Ready(Outcome::Result(Reply::PlanCancelled { plan: id }))) if id == plan)
        {
            return Err(invalid());
        }
    }
    Ok((unfinished(owner).await?.len(), plans.len()))
}
