use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::process::geteuid;
use uuid::Uuid;

use crate::{Error, Report, Reservation, Roots, Workspace, claims, evidence, git, scan};

const OWNER: &str = "superquinch-owner";

/// The original repository and an independent, owner-only checkout root.
/// Retain one verified handle per operation. Its identities are rechecked on use.
pub struct Repository {
    pub(super) source: PathBuf,
    pub(super) managed: PathBuf,
    roots: Roots,
}

pub(super) fn string(path: &Path) -> Result<&str, Error> {
    let s = path.to_str().ok_or(Error::UnsafePath)?;
    if s.len() > 2048 || s.chars().any(char::is_control) || s.contains(':') {
        return Err(Error::UnsafePath);
    }
    Ok(s)
}

fn roots(source: &Path, managed: &Path) -> Result<Roots, Error> {
    if source.starts_with(managed) || managed.starts_with(source) {
        return Err(Error::UnsafePath);
    }
    for (path, skip) in [(source, 1), (managed, 0)] {
        string(path)?;
        if path.canonicalize().map_err(|_| Error::UnsafePath)? != path {
            return Err(Error::UnsafePath);
        }
        for ancestor in path.ancestors().skip(skip) {
            if scan::present(&ancestor.join(".git"))? {
                return Err(Error::UnsafeRepository);
            }
        }
    }
    let roots = Roots {
        source: scan::identity(source)?,
        git: scan::identity(&source.join(".git"))?,
        managed: scan::identity(managed)?,
    };
    if roots.managed == roots.source
        || roots.managed == roots.git
        || fs::symlink_metadata(managed)
            .map_err(|_| Error::UnsafePath)?
            .mode()
            & 0o7777
            != 0o700
    {
        return Err(Error::UnsafePath);
    }
    Ok(roots)
}

fn safe_key(key: &str) -> bool {
    if matches!(
        key,
        "core.repositoryformatversion"
            | "core.filemode"
            | "core.bare"
            | "core.logallrefupdates"
            | "core.ignorecase"
            | "core.precomposeunicode"
            | "extensions.objectformat"
            | "user.name"
            | "user.email"
    ) {
        return true;
    }
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let Some((name, field)) = rest.rsplit_once('.') else {
        return false;
    };
    !name.is_empty()
        && !name.chars().any(char::is_control)
        && matches!(
            (section, field),
            ("remote", "url" | "fetch") | ("branch", "remote" | "merge")
        )
}

async fn check_config(source: &Path) -> Result<(), Error> {
    let admin = source.join(".git");
    for path in [
        "objects",
        "objects/info",
        "objects/pack",
        "refs",
        "refs/heads",
        "refs/heads/superquinch",
        "logs",
        "logs/refs",
        "logs/refs/heads",
        "logs/refs/heads/superquinch",
        "info",
        "worktrees",
    ] {
        let path = admin.join(path);
        if scan::present(&path)? {
            scan::identity(&path)?;
        }
    }
    for path in [
        "config.worktree",
        "commondir",
        "modules",
        "shallow",
        "objects/info/alternates",
        "objects/info/http-alternates",
        "info/grafts",
        "info/attributes",
        "info/sparse-checkout",
    ] {
        if scan::present(&admin.join(path))? {
            return Err(Error::UnsafeRepository);
        }
    }
    for path in ["HEAD", "index", "packed-refs", "info/exclude"] {
        let path = admin.join(path);
        if scan::present(&path)? {
            let info = fs::symlink_metadata(&path).map_err(|_| Error::Io)?;
            if !info.is_file() || info.nlink() != 1 || info.uid() != geteuid().as_raw() {
                return Err(Error::UnsafeRepository);
            }
        }
    }
    let path = admin.join("config");
    let info = fs::symlink_metadata(&path).map_err(|_| Error::UnsafeRepository)?;
    if !info.is_file()
        || info.nlink() != 1
        || info.uid() != geteuid().as_raw()
        || info.len() > 65536
    {
        return Err(Error::UnsafeRepository);
    }
    // Before entering the repository, parse just local key names. Read no
    // remote URLs, honor no include directives and reject all unknown sections.
    let keys = git::run(
        Path::new("/"),
        &[
            "config",
            "--file",
            string(&path)?,
            "--no-includes",
            "--name-only",
            "-z",
            "--list",
        ],
    )
    .await?;
    if !git::records(&keys)?.all(safe_key) {
        return Err(Error::UnsafeRepository);
    }
    Ok(())
}

fn name_ok(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) async fn current(path: &Path) -> Result<String, Error> {
    let head = git::line(
        path,
        &["rev-parse", "--verify", "--end-of-options", "HEAD^{commit}"],
    )
    .await?;
    if !oid(&head) {
        return Err(Error::UnsafeRepository);
    }
    Ok(head)
}

fn link(path: &Path, expected: &str) -> Result<(), Error> {
    if scan::read(path, 4096)? != format!("{expected}\n").as_bytes() {
        return Err(Error::IdentityChanged);
    }
    Ok(())
}

impl Repository {
    /// Select two existing, disjoint local directories. The original must be
    /// the primary checkout. The managed directory must have mode 0700.
    pub async fn open(repo: &Path, managed_root: &Path) -> Result<Self, Error> {
        let roots = roots(repo, managed_root)?;
        let version = git::line(Path::new("/"), &["--version"]).await?;
        let mut numbers = version
            .strip_prefix("git version ")
            .ok_or(Error::Git)?
            .split('.');
        let major = numbers
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .ok_or(Error::Git)?;
        let minor = numbers
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .ok_or(Error::Git)?;
        if (major, minor) < (2, 38) {
            return Err(Error::Git);
        }
        let repository = Self {
            source: repo.to_owned(),
            managed: managed_root.to_owned(),
            roots,
        };
        repository.validate().await?;
        if git::line(repo, &["rev-parse", "--show-toplevel"]).await? != string(repo)?
            || git::line(repo, &["rev-parse", "--absolute-git-dir"]).await?
                != string(&repo.join(".git"))?
        {
            return Err(Error::UnsafeRepository);
        }
        Ok(repository)
    }

    pub(super) async fn validate(&self) -> Result<(), Error> {
        if self.roots != roots(&self.source, &self.managed)? {
            return Err(Error::IdentityChanged);
        }
        check_config(&self.source).await
    }

    /// Resolve the currently checked-out commit of the original repository.
    pub async fn head(&self) -> Result<String, Error> {
        self.validate().await?;
        current(&self.source).await
    }

    /// Read pending changes without refreshing or writing the original index.
    pub async fn original(&self) -> Result<Report, Error> {
        self.validate().await?;
        let report = evidence::report(&self.source, &self.source.join(".git"), None).await?;
        self.validate().await?;
        Ok(report)
    }

    pub(super) fn admin(&self, r: &Reservation) -> PathBuf {
        self.source.join(".git/worktrees").join(&r.name)
    }

    fn request(&self, r: &Reservation) -> Result<PathBuf, Error> {
        if !name_ok(&r.name)
            || !oid(&r.base)
            || r.branch != format!("superquinch/{}", r.name)
            || Uuid::parse_str(&r.token).is_err()
            || r.token.len() != 36
        {
            return Err(Error::InvalidReservation);
        }
        if r.roots != self.roots {
            return Err(Error::IdentityChanged);
        }
        claims::checked(&r.claims)?;
        Ok(self.managed.join(&r.name))
    }

    // Git locates worktrees by path for unlock and removal. Ambiguous records
    // must never let a valid ownership marker select somebody else's metadata.
    async fn registration(&self, r: &Reservation, occupied: bool) -> Result<(), Error> {
        let target = format!("worktree {}", string(&self.request(r)?)?);
        let branch = format!("branch refs/heads/{}", r.branch);
        let bytes = git::run(&self.source, &["worktree", "list", "--porcelain", "-z"]).await?;
        let mut matches = 0;
        let (mut path_matches, mut branch_matches) = (false, false);
        for field in git::records(&bytes)?.chain(std::iter::once("")) {
            if field.is_empty() {
                if path_matches != branch_matches {
                    return Err(Error::Conflict);
                }
                matches += usize::from(path_matches);
                path_matches = false;
                branch_matches = false;
            } else {
                path_matches |= field == target;
                branch_matches |= field == branch;
            }
        }
        if matches != usize::from(occupied) {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    async fn unoccupied(&self, r: &Reservation) -> Result<(), Error> {
        let path = self.request(r)?;
        if scan::present(&path)?
            || scan::present(&self.admin(r))?
            || scan::present(&self.source.join(".git/refs/heads").join(&r.branch))?
            || scan::present(&self.source.join(".git/logs/refs/heads").join(&r.branch))?
        {
            return Err(Error::Conflict);
        }
        self.registration(r, false).await?;
        let branches = git::run(
            &self.source,
            &["for-each-ref", "--format=%(refname)", "refs/heads"],
        )
        .await?;
        let expected = format!("refs/heads/{}", r.branch);
        if std::str::from_utf8(&branches)
            .map_err(|_| Error::UnsafePath)?
            .lines()
            .any(|existing| {
                let existing = existing.to_ascii_lowercase();
                existing == expected
                    || existing == "refs/heads/superquinch"
                    || existing
                        .strip_prefix(&expected)
                        .is_some_and(|s| s.starts_with('/'))
            })
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Prepare a new branch and path bound to current HEAD without writing.
    /// The owner must also check claims against other durable reservations.
    pub async fn reserve(
        &self,
        name: &str,
        base: &str,
        claims: &[String],
    ) -> Result<Reservation, Error> {
        let reservation = Reservation {
            name: name.to_owned(),
            branch: format!("superquinch/{name}"),
            base: base.to_owned(),
            claims: claims.to_vec(),
            roots: self.roots.clone(),
            token: Uuid::new_v4().to_string(),
        };
        self.request(&reservation)?;
        if self.head().await? != base {
            return Err(Error::IdentityChanged);
        }
        self.unoccupied(&reservation).await?;
        evidence::tree(&self.source, base).await?;
        Ok(reservation)
    }

    /// Create an isolated worktree on a fresh local branch. After an error
    /// reconcile the existing reservation. Never force or repeat an uncertain write.
    pub async fn create(&self, r: &Reservation) -> Result<Workspace, Error> {
        let path = self.request(r)?;
        if self.head().await? != r.base {
            return Err(Error::IdentityChanged);
        }
        evidence::tree(&self.source, &r.base).await?;
        self.unoccupied(r).await?;
        self.validate().await?;
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => Error::Conflict,
                _ => Error::Io,
            })?;
        let created = scan::identity(&path)?;
        git::run(
            &self.source,
            &[
                "worktree",
                "add",
                "--quiet",
                "--lock",
                "--reason",
                &format!("superquinch:{}", r.token),
                "-b",
                &r.branch,
                "--",
                string(&path)?,
                &r.base,
            ],
        )
        .await?;
        if created != scan::identity(&path)? {
            return Err(Error::IdentityChanged);
        }
        let workspace = self.reconcile(r).await?.ok_or(Error::IdentityChanged)?;
        let report = self.inspect(&workspace).await?;
        if report.head != r.base || report.locked || !report.changes.is_empty() {
            return Err(Error::Dirty);
        }
        Ok(workspace)
    }

    fn linked(&self, r: &Reservation) -> Result<Workspace, Error> {
        let path = self.request(r)?;
        let admin = self.admin(r);
        let checkout = scan::identity(&path)?;
        let index = scan::identity(&admin)?;
        if checkout == self.roots.source
            || checkout == self.roots.managed
            || index == self.roots.git
        {
            return Err(Error::IdentityChanged);
        }
        link(&path.join(".git"), &format!("gitdir: {}", string(&admin)?))?;
        link(&admin.join("gitdir"), string(&path.join(".git"))?)?;
        link(&admin.join("commondir"), "../..")?;
        link(
            &admin.join("HEAD"),
            &format!("ref: refs/heads/{}", r.branch),
        )?;
        self.direct_branch(r)?;
        if scan::present(&admin.join("config.worktree"))? || scan::present(&admin.join("config"))? {
            return Err(Error::UnsafeRepository);
        }
        Ok(Workspace {
            reservation: r.clone(),
            checkout,
            admin: index,
        })
    }

    fn direct_branch(&self, r: &Reservation) -> Result<(), Error> {
        let reference = self.source.join(".git/refs/heads").join(&r.branch);
        // A direct reference can be packed. A loose symref here could instead
        // route managed writes to a different branch despite a matching HEAD.
        if scan::present(&reference)? {
            let bytes = scan::read(&reference, 128)?;
            let value = std::str::from_utf8(&bytes).map_err(|_| Error::UnsafeRepository)?;
            if !value.strip_suffix('\n').is_some_and(oid) {
                return Err(Error::IdentityChanged);
            }
        }
        Ok(())
    }

    /// Observe an interrupted retirement without performing any repair. Call
    /// only for a durably recorded removal attempt against this exact workspace.
    /// An absent directory alone is insufficient to establish retirement.
    pub async fn retired(&self, w: &Workspace) -> Result<bool, Error> {
        let r = &w.reservation;
        let path = self.request(r)?;
        self.validate().await?;
        if scan::present(&path)? {
            return Ok(false);
        }
        if scan::present(&self.admin(r))? {
            return Err(Error::IdentityChanged);
        }
        self.registration(r, false).await?;
        self.direct_branch(r)?;
        let reference = format!("refs/heads/{}", r.branch);
        let args = ["show-ref", "--verify", "--hash", &reference];
        let tip = git::line(&self.source, &args)
            .await
            .map_err(|_| Error::IdentityChanged)?;
        if !oid(&tip) {
            return Err(Error::IdentityChanged);
        }
        git::run(
            &self.source,
            &["merge-base", "--is-ancestor", &r.base, &tip],
        )
        .await
        .map_err(|_| Error::IdentityChanged)?;
        self.validate().await?;
        self.direct_branch(r)?;
        self.registration(r, false).await?;
        if git::line(&self.source, &args).await? != tip || scan::present(&self.admin(r))? {
            return Err(Error::IdentityChanged);
        }
        Ok(!scan::present(&path)?)
    }

    /// Explicit recovery after an interrupted create. Only our unique initial
    /// Git lock may finish installing the owner record and be unlocked here.
    /// A different lock, branch-only state or ambiguous path is never repaired.
    pub async fn reconcile(&self, r: &Reservation) -> Result<Option<Workspace>, Error> {
        let path = self.request(r)?;
        self.validate().await?;
        if !scan::present(&path)? {
            self.unoccupied(r).await?;
            return Ok(None);
        }
        let workspace = self.linked(r)?;
        self.registration(r, true).await?;
        let admin = self.admin(r);
        let owner = admin.join(OWNER);
        let lock = admin.join("locked");
        let bootstrap = scan::present(&lock)?
            && scan::read(&lock, 4096)? == format!("superquinch:{}\n", r.token).as_bytes();
        let bytes = serde_json::to_vec(&workspace).map_err(|_| Error::InvalidReservation)?;
        if scan::present(&owner)? {
            if scan::read(&owner, 65536)? != bytes {
                return Err(Error::IdentityChanged);
            }
        } else {
            if !bootstrap || current(&path).await? != r.base {
                return Err(Error::IdentityChanged);
            }
            let mut file = OpenOptions::new()
                .write(true)
                .mode(0o600)
                .create_new(true)
                .open(&owner)
                .map_err(|_| Error::Io)?;
            file.write_all(&bytes)
                .and_then(|()| file.sync_all())
                .map_err(|_| Error::Io)?;
        }
        self.path(&workspace).await?;
        if bootstrap {
            link(&lock, &format!("superquinch:{}", r.token))?;
            git::run(&self.source, &["worktree", "unlock", "--", string(&path)?]).await?;
        }
        Ok(Some(workspace))
    }

    /// Resolve an owned worktree without creating, unlocking or repairing it.
    pub async fn path(&self, workspace: &Workspace) -> Result<PathBuf, Error> {
        let r = &workspace.reservation;
        self.validate().await?;
        if self.linked(r)? != *workspace
            || scan::read(&self.admin(r).join(OWNER), 65536)?
                != serde_json::to_vec(workspace).map_err(|_| Error::InvalidReservation)?
        {
            return Err(Error::IdentityChanged);
        }
        let path = self.request(r)?;
        self.registration(r, true).await?;
        git::run(&path, &["merge-base", "--is-ancestor", &r.base, "HEAD"])
            .await
            .map_err(|_| Error::IdentityChanged)?;
        Ok(path)
    }
}
