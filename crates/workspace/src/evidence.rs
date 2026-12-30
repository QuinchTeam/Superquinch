//! Keep display output separate from complete evidence for authorization.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::unix::{current, oid, string};
use crate::{
    Change, Diff, Error, Integration, Report, Repository, Reservation, Workspace, claims, git, scan,
};

type Entries = BTreeMap<String, (String, bool)>;

fn bounded<T: Serialize>(value: T) -> Result<T, Error> {
    if serde_json::to_vec(&value).map_err(|_| Error::Limit)?.len() > 50 * 1024 {
        return Err(Error::Limit);
    }
    Ok(value)
}

fn blob(mode: &str, hash: &str) -> Result<(String, bool), Error> {
    if !matches!(mode, "100644" | "100755") || !oid(hash) {
        return Err(Error::UnsafeRepository);
    }
    Ok((hash.to_owned(), mode == "100755"))
}

/// Validate the complete tree before checkout, including directories. A
/// symlink, gitlink, alias or object too large for a later scan blocks creation.
pub(super) async fn tree(path: &Path, head: &str) -> Result<Entries, Error> {
    let bytes = git::run(
        path,
        &["ls-tree", "-r", "-t", "-l", "--full-tree", "-z", head],
    )
    .await?;
    let mut names = BTreeSet::new();
    let mut entries = Entries::new();
    let mut total = 0;
    for entry in git::records(&bytes)? {
        let (fields, name) = entry.split_once('\t').ok_or(Error::Git)?;
        let mut fields = fields.split_ascii_whitespace();
        let (Some(mode), Some(kind), Some(hash), Some(size), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(Error::Git);
        };
        if names.len() >= scan::MAX_ENTRIES || name.matches('/').count() > 32 {
            return Err(Error::Limit);
        }
        if !names.insert(claims::normalize(name)?) {
            return Err(Error::Conflict);
        }
        if kind == "tree" && mode == "040000" {
            continue;
        }
        if kind != "blob" {
            return Err(Error::UnsafeRepository);
        }
        let size = size.parse::<u64>().map_err(|_| Error::Git)?;
        if size > scan::MAX_FILE || total + size > scan::MAX_BYTES {
            return Err(Error::Limit);
        }
        total += size;
        entries.insert(name.to_owned(), blob(mode, hash)?);
    }
    Ok(entries)
}

async fn index(path: &Path) -> Result<Entries, Error> {
    let bytes = git::run(path, &["ls-files", "-v", "--stage", "-z"]).await?;
    let mut entries = Entries::new();
    let mut names = BTreeSet::new();
    for entry in git::records(&bytes)? {
        let (fields, name) = entry.split_once('\t').ok_or(Error::Git)?;
        let mut fields = fields.split_ascii_whitespace();
        // Lowercase tags mean assume-unchanged. Skip-worktree entries,
        // unmerged stages, symlinks and submodules are unsupported too.
        let (Some("H"), Some(mode), Some(hash), Some("0"), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(Error::UnsafeRepository);
        };
        if names.len() >= scan::MAX_ENTRIES {
            return Err(Error::Limit);
        }
        if !names.insert(claims::normalize(name)?) {
            return Err(Error::Conflict);
        }
        entries.insert(name.to_owned(), blob(mode, hash)?);
    }
    Ok(entries)
}

async fn changes(path: &Path, snapshot: &scan::Snapshot) -> Result<Vec<Change>, Error> {
    let entries = index(path).await?;
    let bytes = git::run(
        path,
        &[
            "status",
            "--porcelain=v1",
            "--no-renames",
            "-z",
            "--untracked-files=all",
            "--ignored=traditional",
        ],
    )
    .await?;
    let mut rows = BTreeMap::<String, (char, char)>::new();
    let mut changes = Vec::new();
    for entry in git::records(&bytes)? {
        let [x, y, b' ', ..] = *entry.as_bytes() else {
            return Err(Error::Git);
        };
        let name = entry.get(3..).ok_or(Error::UnsafePath)?;
        claims::normalize(name)?;
        // Removing an entry from the index can leave a second, untracked
        // file at exactly the same path. Both observations matter for review.
        if let Some((index, worktree)) = rows.insert(name.to_owned(), (x.into(), y.into())) {
            changes.push(Change {
                path: name.to_owned(),
                index,
                worktree,
            });
        }
    }
    // Git ignores empty directories entirely. Treat them as untracked content.
    for name in &snapshot.empty {
        rows.entry(name.clone()).or_insert(('?', '?'));
    }
    // Git can miss same-stat edits and normalized content. Compare raw blobs
    // independently. A conversion that prevents a byte comparison fails closed.
    let tracked = entries
        .keys()
        .filter(|name| snapshot.files.contains_key(*name))
        .map(String::as_str)
        .collect::<Vec<_>>();
    for chunk in tracked.chunks(64) {
        let mut args = vec!["hash-object", "--no-filters", "--"];
        args.extend_from_slice(chunk);
        let hashes = git::run(path, &args).await?;
        let mut hashes = std::str::from_utf8(&hashes)
            .map_err(|_| Error::Git)?
            .lines();
        for &name in chunk {
            let hash = hashes.next().filter(|s| oid(s)).ok_or(Error::Git)?;
            let (expected, executable) = &entries[name];
            if hash != expected || &snapshot.files[name] != executable {
                rows.entry(name.to_owned()).or_insert((' ', ' ')).1 = 'M';
            }
        }
        if hashes.next().is_some() {
            return Err(Error::Git);
        }
    }
    for name in entries.keys().filter(|k| !snapshot.files.contains_key(*k)) {
        rows.entry(name.clone()).or_insert((' ', 'D'));
    }
    for name in snapshot.files.keys().filter(|k| !entries.contains_key(*k)) {
        rows.entry(name.clone()).or_insert(('?', '?'));
    }
    changes.extend(rows.into_iter().map(|(path, (index, worktree))| Change {
        path,
        index,
        worktree,
    }));
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(changes)
}

pub(super) async fn report(
    path: &Path,
    admin: &Path,
    r: Option<&Reservation>,
) -> Result<Report, Error> {
    let head = current(path).await?;
    let before = scan::snapshot(path, admin, &head).await?;
    let changes = changes(path, &before).await?;
    let mut outside = BTreeSet::new();
    if let Some(r) = r {
        let claims = claims::checked(&r.claims)?;
        let committed = git::run(
            path,
            &[
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                &r.base,
                &head,
                "--",
            ],
        )
        .await?;
        for name in git::records(&committed)?.chain(changes.iter().map(|c| c.path.as_str())) {
            if !claims::contains(&claims, name)? {
                outside.insert(name.to_owned());
            }
        }
    }
    if head != current(path).await? || before != scan::snapshot(path, admin, &head).await? {
        return Err(Error::IdentityChanged);
    }
    bounded(Report {
        head,
        changes,
        outside_claims: outside.into_iter().collect(),
        locked: r.is_some() && scan::present(&admin.join("locked"))?,
        fingerprint: before.fingerprint,
    })
}

async fn patch(path: &Path, revisions: &[&str], truncated: &mut bool) -> Result<String, Error> {
    let mut args = vec![
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
    ];
    args.extend_from_slice(revisions);
    args.push("--");
    let bytes = git::run(path, &args).await?;
    let text = String::from_utf8_lossy(&bytes);
    *truncated |= matches!(text, std::borrow::Cow::Owned(_));
    let mut output = String::new();
    let mut budget = 15 * 1024;
    for mut ch in text.chars() {
        if ch.is_control() && !matches!(ch, '\n' | '\t') {
            *truncated = true;
            ch = char::REPLACEMENT_CHARACTER;
        }
        let bytes = if matches!(ch, '\n' | '\t' | '"' | '\\') {
            2
        } else {
            ch.len_utf8()
        };
        if budget < bytes {
            *truncated = true;
            break;
        }
        budget -= bytes;
        output.push(ch);
    }
    Ok(output)
}

fn clean(report: &Report) -> Result<(), Error> {
    if report.locked {
        return Err(Error::Locked);
    }
    if !report.changes.is_empty() {
        return Err(Error::Dirty);
    }
    if !report.outside_claims.is_empty() {
        return Err(Error::Conflict);
    }
    Ok(())
}

impl Repository {
    /// Check ownership, record all physical file content and detect claim violations.
    pub async fn inspect(&self, w: &Workspace) -> Result<Report, Error> {
        let path = self.path(w).await?;
        let report = report(&path, &self.admin(&w.reservation), Some(&w.reservation)).await?;
        self.path(w).await?;
        Ok(report)
    }

    /// Return bounded, display-only patches without external formatters.
    pub async fn diff(&self, w: &Workspace) -> Result<Diff, Error> {
        let path = self.path(w).await?;
        let before = self.inspect(w).await?;
        let mut truncated = false;
        let staged = patch(&path, &["--cached", &before.head], &mut truncated).await?;
        let unstaged = patch(&path, &[], &mut truncated).await?;
        let committed = patch(&path, &[&w.reservation.base, &before.head], &mut truncated).await?;
        if before != self.inspect(w).await? {
            return Err(Error::IdentityChanged);
        }
        bounded(Diff {
            staged,
            unstaged,
            committed,
            truncated,
        })
    }

    /// Compute conflicts against the current clean destination without updating
    /// any branch, checkout, index or repository object. Never authorizes a merge.
    pub async fn integration(&self, w: &Workspace) -> Result<Integration, Error> {
        let source = self.inspect(w).await?;
        clean(&source)?;
        let destination = self.original().await?;
        clean(&destination)?;
        let scratch = tempfile::Builder::new()
            .prefix(".preview-")
            .tempdir_in(&self.managed)
            .map_err(|_| Error::Io)?;
        let (conflicted, bytes) = git::preview(
            &self.source,
            &self.source.join(".git/objects"),
            scratch.path(),
            &source.head,
            &destination.head,
        )
        .await?;
        let mut records = git::records(&bytes)?;
        records.next().filter(|s| oid(s)).ok_or(Error::Git)?;
        let mut conflicts = Vec::new();
        for name in records {
            claims::normalize(name)?;
            conflicts.push(name.to_owned());
        }
        if !conflicted && !conflicts.is_empty() {
            return Err(Error::Git);
        }
        if source != self.inspect(w).await? || destination != self.original().await? {
            return Err(Error::IdentityChanged);
        }
        bounded(Integration {
            base: w.reservation.base.clone(),
            source: source.head,
            destination: destination.head,
            conflicts,
            conflicted,
        })
    }

    /// Remove only a proven clean and owned linked checkout still matching
    /// the approved fingerprint. Retain its branch. No force or prune.
    pub async fn retire_at(&self, w: &Workspace, expected_fingerprint: &str) -> Result<(), Error> {
        let before = self.inspect(w).await?;
        if before.fingerprint != expected_fingerprint {
            return Err(Error::IdentityChanged);
        }
        clean(&before)?;
        let path = self.path(w).await?;
        let admin = self.admin(&w.reservation);
        if tree(&path, &before.head).await? != index(&path).await? {
            return Err(Error::Dirty);
        }
        if before != self.inspect(w).await? {
            return Err(Error::IdentityChanged);
        }
        safe_to_remove(&admin, false)?;
        git::run(&self.source, &["worktree", "remove", "--", string(&path)?]).await?;
        if scan::present(&path)? || scan::present(&admin)? {
            return Err(Error::IdentityChanged);
        }
        Ok(())
    }
}

// Git removes the entire per-worktree metadata directory. Refuse partial
// operations, unknown content, symlinks or locks even with a clean checkout.
fn safe_to_remove(dir: &Path, logs: bool) -> Result<(), Error> {
    for item in fs::read_dir(dir).map_err(|_| Error::Io)? {
        let item = item.map_err(|_| Error::Io)?;
        let name = item.file_name();
        let path = item.path();
        match (logs, name.to_str().ok_or(Error::UnsafePath)?) {
            (false, "refs") => {
                scan::identity(&path)?;
                if fs::read_dir(&path).map_err(|_| Error::Io)?.next().is_some() {
                    return Err(Error::Dirty);
                }
            }
            (false, "logs") => {
                scan::identity(&path)?;
                safe_to_remove(&path, true)?;
            }
            (_, "HEAD")
            | (
                false,
                "gitdir" | "commondir" | "ORIG_HEAD" | "index" | "superquinch-owner"
                | "COMMIT_EDITMSG",
            ) => {
                if !item.file_type().map_err(|_| Error::Io)?.is_file() {
                    return Err(Error::UnsafePath);
                }
            }
            (false, "locked") => return Err(Error::Locked),
            _ => return Err(Error::Dirty),
        }
    }
    Ok(())
}
