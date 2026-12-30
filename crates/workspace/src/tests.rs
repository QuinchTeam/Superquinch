//! All Git operations target fresh private temporary repositories.
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;

impl Repository {
    async fn retire(&self, w: &Workspace) -> Result<(), Error> {
        self.retire_at(w, &self.inspect(w).await?.fingerprint).await
    }
}

struct Fixture {
    repo: Repository,
    source: PathBuf,
    managed: PathBuf,
    _root: TempDir,
}

async fn commit(path: &Path) -> Result<(), Error> {
    git::run(path, &["add", "-A"]).await?;
    git::run(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=example@example.invalid",
            "commit",
            "-qm",
            "disposable fixture",
        ],
    )
    .await?;
    Ok(())
}

impl Fixture {
    async fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let root = tempfile::Builder::new()
            .prefix("workspace-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir()?;
        let parent = root.path().canonicalize()?;
        let source = parent.join("Source café 文");
        let managed = parent.join("managed root");
        fs::create_dir(&source)?;
        let source = source.canonicalize()?;
        DirBuilder::new().mode(0o700).create(&managed)?;
        git::run(&source, &["init", "--quiet", "-b", "main"]).await?;
        fs::create_dir(source.join("src"))?;
        fs::write(source.join("src/a file"), "first\n")?;
        fs::write(source.join(".gitignore"), "*.ignore\n")?;
        commit(&source).await?;
        let repo = Repository::open(&source, &managed).await?;
        Ok(Self {
            repo,
            source,
            managed,
            _root: root,
        })
    }

    async fn reserve(&self) -> Result<Reservation, Error> {
        let head = self.repo.head().await?;
        self.repo.reserve("worker-1", &head, &["src".into()]).await
    }

    async fn create(&self) -> Result<(Workspace, PathBuf), Error> {
        let w = self.repo.create(&self.reserve().await?).await?;
        let path = self.repo.path(&w).await?;
        Ok((w, path))
    }
}

#[tokio::test]
async fn creation_and_clean_retirement_preserve_original_and_local_branch() {
    let f = Fixture::new().await.unwrap();
    fs::write(f.source.join("src/a file"), "staged changes\n").unwrap();
    git::run(&f.source, &["add", "src/a file"]).await.unwrap();
    fs::write(f.source.join("src/a file"), "unstaged changes\n").unwrap();
    fs::write(f.source.join("leave.ignore"), "private\n").unwrap();
    let original = f.repo.original().await.unwrap();
    let original_index = fs::read(f.source.join(".git/index")).unwrap();
    assert!(
        original
            .changes
            .iter()
            .any(|c| c.index == 'M' && c.worktree == 'M')
    );
    let (w, path) = f.create().await.unwrap();
    assert_eq!(
        fs::read_to_string(path.join("src/a file")).unwrap(),
        "first\n"
    );
    let inspection = f.repo.inspect(&w).await.unwrap();
    assert!(inspection.changes.is_empty());
    assert_eq!(inspection.head, original.head);
    assert_eq!(inspection.fingerprint.len(), 64);
    assert!(
        inspection
            .fingerprint
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(
        f.repo.reconcile(&w.reservation).await.unwrap(),
        Some(w.clone())
    );
    f.repo.retire(&w).await.unwrap();
    assert!(!path.exists());
    assert_eq!(f.repo.original().await.unwrap(), original);
    assert_eq!(
        fs::read(f.source.join(".git/index")).unwrap(),
        original_index
    );
    assert_eq!(
        git::line(&f.source, &["rev-parse", &w.reservation.branch])
            .await
            .unwrap(),
        original.head
    );
    assert_eq!(f.repo.reconcile(&w.reservation).await, Err(Error::Conflict));
    assert!(f.repo.retire(&w).await.is_err());
}

#[tokio::test]
async fn status_and_diff_track_staged_unstaged_untracked_ignored_and_empty_paths() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    let clean = f.repo.inspect(&w).await.unwrap();
    fs::write(path.join("src/a file"), "stage\n").unwrap();
    git::run(&path, &["add", "src/a file"]).await.unwrap();
    let staged = f.repo.inspect(&w).await.unwrap();
    assert_ne!(staged.fingerprint, clean.fingerprint);
    fs::write(path.join("src/a file"), "later\n").unwrap();
    let unstaged = f.repo.inspect(&w).await.unwrap();
    assert_ne!(unstaged.fingerprint, staged.fingerprint);
    fs::write(path.join("src/未確認"), "added\n").unwrap();
    let untracked = f.repo.inspect(&w).await.unwrap();
    assert_ne!(untracked.fingerprint, unstaged.fingerprint);
    fs::write(path.join("local.ignore"), "secret").unwrap();
    let ignored = f.repo.inspect(&w).await.unwrap();
    assert_ne!(ignored.fingerprint, untracked.fingerprint);
    fs::write(path.join("local.ignore"), "edited").unwrap();
    assert_ne!(
        f.repo.inspect(&w).await.unwrap().fingerprint,
        ignored.fingerprint
    );
    fs::create_dir(path.join("empty")).unwrap();
    let report = f.repo.inspect(&w).await.unwrap();
    assert_eq!(report.outside_claims, ["empty/", "local.ignore"]);
    for (name, index, worktree) in [
        ("src/a file", 'M', 'M'),
        ("src/未確認", '?', '?'),
        ("local.ignore", '!', '!'),
        ("empty/", '?', '?'),
    ] {
        assert!(
            report.changes.contains(&Change {
                path: name.into(),
                index,
                worktree
            }),
            "{report:?}"
        );
    }
    let diff = f.repo.diff(&w).await.unwrap();
    assert!(diff.staged.contains("+stage") && diff.unstaged.contains("+later"));
    assert!(diff.committed.is_empty() && !diff.truncated);
    assert_eq!(f.repo.integration(&w).await, Err(Error::Dirty));
    assert_eq!(f.repo.retire(&w).await, Err(Error::Dirty));
    assert_eq!(
        fs::read_to_string(path.join("local.ignore")).unwrap(),
        "edited"
    );
}

#[tokio::test]
async fn stale_reservations_and_concurrent_requests_never_take_over() {
    let f = Fixture::new().await.unwrap();
    let stale = f.reserve().await.unwrap();
    assert_eq!(f.repo.reconcile(&stale).await.unwrap(), None);
    fs::write(f.source.join("src/new"), "changed\n").unwrap();
    commit(&f.source).await.unwrap();
    assert_eq!(f.repo.create(&stale).await, Err(Error::IdentityChanged));
    assert!(!f.managed.join("worker-1").exists());
    let a = f.reserve().await.unwrap();
    let b = f.reserve().await.unwrap();
    let (first, second) = tokio::join!(f.repo.create(&a), f.repo.create(&b));
    let (w, other) = match (first, second) {
        (Ok(w), Err(Error::Conflict)) => (w, b),
        (Err(Error::Conflict), Ok(w)) => (w, a),
        results => panic!("wanted exactly one successful reservation, got {results:?}"),
    };
    assert_eq!(f.repo.reconcile(&other).await, Err(Error::IdentityChanged));
    assert_eq!(f.repo.create(&w.reservation).await, Err(Error::Conflict));
    assert_eq!(
        f.repo
            .reserve("worker-1", &w.reservation.base, &["src".into()])
            .await,
        Err(Error::Conflict)
    );
    assert_eq!(
        f.repo
            .reserve("worker-2", &"0".repeat(40), &["src".into()])
            .await,
        Err(Error::IdentityChanged)
    );
    let mut bad = w.reservation.clone();
    bad.name = "../unsafe".into();
    assert_eq!(f.repo.reconcile(&bad).await, Err(Error::InvalidReservation));
}

#[tokio::test]
async fn interrupted_add_requires_matching_lock_and_explicit_reconciliation() {
    let f = Fixture::new().await.unwrap();
    let r = f.reserve().await.unwrap();
    let other = f.reserve().await.unwrap();
    let target = f.managed.join(&r.name);
    let admin = f.repo.admin(&r);
    git::run(
        &f.source,
        &[
            "worktree",
            "add",
            "--lock",
            "--reason",
            &format!("superquinch:{}", r.token),
            "-b",
            &r.branch,
            target.to_str().unwrap(),
            &r.base,
        ],
    )
    .await
    .unwrap();
    assert_eq!(f.repo.reconcile(&other).await, Err(Error::IdentityChanged));
    assert!(!admin.join("superquinch-owner").exists());
    assert!(admin.join("locked").exists());
    let w = f.repo.reconcile(&r).await.unwrap().unwrap();
    assert_eq!(f.repo.path(&w).await.unwrap(), target);
    assert!(!admin.join("locked").exists());
    assert!(admin.join("superquinch-owner").exists());
    git::run(
        &f.source,
        &[
            "worktree",
            "lock",
            "--reason",
            "owner requested",
            target.to_str().unwrap(),
        ],
    )
    .await
    .unwrap();
    assert!(f.repo.inspect(&w).await.unwrap().locked);
    assert_eq!(f.repo.reconcile(&r).await.unwrap(), Some(w.clone()));
    assert_eq!(f.repo.retire(&w).await, Err(Error::Locked));
    assert!(admin.join("locked").exists());
    fs::remove_file(admin.join("superquinch-owner")).unwrap();
    assert!(f.repo.path(&w).await.is_err());
    assert!(f.repo.inspect(&w).await.is_err());
    assert_eq!(f.repo.reconcile(&r).await, Err(Error::IdentityChanged));
    assert!(!admin.join("superquinch-owner").exists());
}

#[tokio::test]
async fn moved_checkout_replacement_and_identity_changes_are_rejected() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    let swapped = f.managed.join("moved");
    fs::rename(&path, &swapped).unwrap();
    symlink(&f.source, &path).unwrap();
    assert!(f.repo.retire(&w).await.is_err());
    assert!(f.repo.reconcile(&w.reservation).await.is_err());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    fs::copy(swapped.join(".git"), path.join(".git")).unwrap();
    assert_eq!(f.repo.path(&w).await, Err(Error::IdentityChanged));
    assert_eq!(
        f.repo.reconcile(&w.reservation).await,
        Err(Error::IdentityChanged)
    );
    fs::rename(&f.managed, f.managed.with_file_name("prior")).unwrap();
    DirBuilder::new().mode(0o700).create(&f.managed).unwrap();
    assert_eq!(f.repo.head().await, Err(Error::IdentityChanged));
    assert_eq!(
        fs::read_to_string(f.source.join("src/a file")).unwrap(),
        "first\n"
    );
}

#[tokio::test]
async fn unsupported_repositories_and_metadata_fail_before_mutation() {
    let f = Fixture::new().await.unwrap();
    let repo = &f.repo;
    assert!(Repository::open(&f.source, &f.source).await.is_err());
    let nested = f.source.join("src");
    assert!(Repository::open(&nested, &f.managed).await.is_err());
    let alias = f.managed.with_file_name("source-alias");
    symlink(&f.source, &alias).unwrap();
    assert!(Repository::open(&alias, &f.managed).await.is_err());
    fs::set_permissions(&f.managed, Permissions::from_mode(0o755)).unwrap();
    assert_eq!(repo.head().await, Err(Error::UnsafePath));
    fs::set_permissions(&f.managed, Permissions::from_mode(0o700)).unwrap();
    let config = f.source.join(".git/config");
    let trusted = fs::read_to_string(&config).unwrap();
    for custom in [
        "[core]\n\tfsmonitor = /dev/null\n",
        "[alias]\n\tstatus = !true\n",
        "[filter \"x\"]\n\tprocess = false\n",
        "[include]\n\tpath = unknown\n",
        "[diff]\n\texternal = false\n",
        "[core]\n\thooksPath = /dev/null\n",
        "[core]\n\tworktree = ..\n",
        "[merge \"x\"]\n\tdriver = false\n",
    ] {
        fs::write(&config, format!("{trusted}{custom}")).unwrap();
        assert_eq!(
            repo.head().await,
            Err(Error::UnsafeRepository),
            "{custom:?}"
        );
    }
    fs::write(config, trusted).unwrap();
    let hook = f.source.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, Permissions::from_mode(0o700)).unwrap();
    let (w, target) = f.create().await.unwrap();
    assert!(Repository::open(&target, &f.managed).await.is_err());
    fs::write(repo.admin(&w.reservation).join("saved"), "do not discard").unwrap();
    assert_eq!(repo.retire(&w).await, Err(Error::Dirty));
    assert!(target.exists());
    fs::write(f.source.join(".gitmodules"), "untrusted").unwrap();
    commit(&f.source).await.unwrap();
    let head = repo.head().await.unwrap();
    assert_eq!(
        repo.reserve("fresh", &head, &["src".into()]).await,
        Err(Error::UnsafePath)
    );
    assert!(!f.managed.join("fresh").exists());
}

#[tokio::test]
async fn unsafe_entries_and_unsupported_git_index_flags_block_cleanup() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    for flag in ["assume-unchanged", "skip-worktree"] {
        git::run(&path, &["update-index", &format!("--{flag}"), "src/a file"])
            .await
            .unwrap();
        assert_eq!(f.repo.retire(&w).await, Err(Error::UnsafeRepository));
        git::run(
            &path,
            &["update-index", &format!("--no-{flag}"), "src/a file"],
        )
        .await
        .unwrap();
    }
    let entry = path.join("hidden.ignore");
    fs::write(&entry, "discarding this would lose work").unwrap();
    assert_eq!(f.repo.retire(&w).await, Err(Error::Dirty));
    fs::remove_file(&entry).unwrap();
    symlink(&f.source, &entry).unwrap();
    assert_eq!(f.repo.retire(&w).await, Err(Error::UnsafePath));
    fs::remove_file(&entry).unwrap();
    fs::hard_link(f.source.join("src/a file"), &entry).unwrap();
    assert_eq!(f.repo.inspect(&w).await, Err(Error::UnsafePath));
    fs::remove_file(&entry).unwrap();
    fs::File::create(&entry)
        .unwrap()
        .set_len(scan::MAX_FILE + 1)
        .unwrap();
    assert_eq!(f.repo.inspect(&w).await, Err(Error::Limit));
    fs::remove_file(&entry).unwrap();
    let empty = path.join("empty");
    fs::create_dir(&empty).unwrap();
    assert_eq!(f.repo.retire(&w).await, Err(Error::Dirty));
    fs::create_dir(empty.join(".git")).unwrap();
    assert_eq!(f.repo.retire(&w).await, Err(Error::UnsafePath));
    symlink("src/a file", f.source.join("pointer")).unwrap();
    commit(&f.source).await.unwrap();
    let head = f.repo.head().await.unwrap();
    assert_eq!(
        f.repo.reserve("link", &head, &["src".into()]).await,
        Err(Error::UnsafeRepository)
    );
    assert!(!f.managed.join("link").exists());
}

#[tokio::test]
async fn preview_computes_conflicts_without_creating_objects_or_modifying_refs() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    let base = f.repo.inspect(&w).await.unwrap();
    fs::write(path.join("src/a file"), "managed revision\n").unwrap();
    commit(&path).await.unwrap();
    let source = f.repo.inspect(&w).await.unwrap();
    assert_ne!(source.fingerprint, base.fingerprint);
    assert_ne!(source.head, base.head);
    assert_eq!(
        f.repo.retire_at(&w, &base.fingerprint).await,
        Err(Error::IdentityChanged)
    );
    assert!(path.exists());
    let diff = f.repo.diff(&w).await.unwrap();
    assert!(diff.committed.contains("+managed revision"));
    assert!(diff.staged.is_empty() && diff.unstaged.is_empty());
    let plan = f.repo.integration(&w).await.unwrap();
    assert_eq!(plan.base, base.head);
    assert_eq!(plan.source, source.head);
    assert_eq!(plan.destination, base.head);
    assert!(!plan.conflicted && plan.conflicts.is_empty());
    fs::write(f.source.join("src/a file"), "destination revision\n").unwrap();
    assert_eq!(f.repo.integration(&w).await, Err(Error::Dirty));
    commit(&f.source).await.unwrap();
    let destination = f.repo.original().await.unwrap();
    let refs = git::run(&f.source, &["show-ref"]).await.unwrap();
    let objects = git::run(&f.source, &["count-objects", "-v"]).await.unwrap();
    let plan = f.repo.integration(&w).await.unwrap();
    assert_eq!(plan.base, base.head);
    assert_eq!(plan.source, source.head);
    assert_eq!(plan.destination, destination.head);
    assert!(plan.conflicted);
    assert_eq!(plan.conflicts, ["src/a file"]);
    assert_eq!(f.repo.original().await.unwrap(), destination);
    assert_eq!(f.repo.inspect(&w).await.unwrap(), source);
    assert_eq!(git::run(&f.source, &["show-ref"]).await.unwrap(), refs);
    assert_eq!(
        git::run(&f.source, &["count-objects", "-v"]).await.unwrap(),
        objects
    );
    assert_eq!(fs::read_dir(&f.managed).unwrap().count(), 1);
    f.repo.retire(&w).await.unwrap();
    assert_eq!(git::run(&f.source, &["show-ref"]).await.unwrap(), refs);
}

#[tokio::test]
async fn a_rename_outside_the_lease_is_detected_before_and_after_commit() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    fs::rename(path.join("src/a file"), path.join("other")).unwrap();
    git::run(&path, &["add", "-A"]).await.unwrap();
    let staged = f.repo.inspect(&w).await.unwrap();
    assert_eq!(staged.outside_claims, ["other"]);
    assert!(
        staged
            .changes
            .iter()
            .any(|c| c.path == "src/a file" && c.index == 'D')
    );
    assert!(
        staged
            .changes
            .iter()
            .any(|c| c.path == "other" && c.index == 'A')
    );
    fs::remove_dir(path.join("src")).unwrap();
    commit(&path).await.unwrap();
    let committed = f.repo.inspect(&w).await.unwrap();
    assert!(committed.changes.is_empty());
    assert_eq!(committed.outside_claims, ["other"]);
    assert_eq!(f.repo.integration(&w).await, Err(Error::Conflict));
    assert_eq!(f.repo.retire(&w).await, Err(Error::Conflict));
    assert!(path.join("other").exists());
}

#[tokio::test]
async fn bounded_display_never_truncates_evidence_or_allows_terminal_controls() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    fs::write(path.join("src/a file"), "\u{1b}[31m\n\"文\\\t".repeat(4000)).unwrap();
    let patch = f.repo.diff(&w).await.unwrap();
    assert!(patch.truncated && !patch.unstaged.contains('\u{1b}'));
    assert!(serde_json::to_vec(&patch).unwrap().len() < 52 * 1024);
    for n in 0..350 {
        fs::write(
            path.join(format!("outside-{n}-{}", "a".repeat(90))),
            "untracked",
        )
        .unwrap();
    }
    assert_eq!(f.repo.inspect(&w).await, Err(Error::Limit));
    assert_eq!(f.repo.retire(&w).await, Err(Error::Limit));
    assert!(path.exists());
}

#[tokio::test]
async fn an_interrupted_retirement_requires_missing_metadata_and_the_preserved_branch() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    assert!(!f.repo.retired(&w).await.unwrap());
    fs::write(path.join("src/a file"), "managed revision\n").unwrap();
    commit(&path).await.unwrap();
    let report = f.repo.inspect(&w).await.unwrap();
    let admin = f.repo.admin(&w.reservation);
    let branch = f.source.join(".git/refs/heads").join(&w.reservation.branch);
    f.repo.retire_at(&w, &report.fingerprint).await.unwrap();
    assert!(f.repo.retired(&w).await.unwrap());
    assert!(!path.exists() && !admin.exists());
    assert_eq!(
        fs::read_to_string(&branch).unwrap(),
        format!("{}\n", report.head)
    );
    fs::create_dir_all(&admin).unwrap();
    assert_eq!(f.repo.retired(&w).await, Err(Error::IdentityChanged));
    fs::remove_dir(&admin).unwrap();
    let saved = f.managed.join("saved-branch");
    fs::rename(&branch, &saved).unwrap();
    assert_eq!(f.repo.retired(&w).await, Err(Error::IdentityChanged));
    symlink(&saved, &branch).unwrap();
    assert_eq!(f.repo.retired(&w).await, Err(Error::UnsafePath));
    fs::remove_file(&branch).unwrap();
    fs::write(&branch, "ref: refs/heads/main\n").unwrap();
    assert_eq!(f.repo.retired(&w).await, Err(Error::IdentityChanged));
    let unrelated = git::line(
        &f.source,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=example@example.invalid",
            "commit-tree",
            "HEAD^{tree}",
            "-m",
            "unrelated history",
        ],
    )
    .await
    .unwrap();
    fs::write(&branch, format!("{unrelated}\n")).unwrap();
    assert_eq!(f.repo.retired(&w).await, Err(Error::IdentityChanged));
    assert_eq!(
        fs::read_to_string(&branch).unwrap(),
        format!("{unrelated}\n")
    );
}

#[tokio::test]
async fn staged_deletion_and_untracked_copy_can_share_one_path() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    git::run(&path, &["rm", "--cached", "--", "src/a file"])
        .await
        .unwrap();
    let report = f.repo.inspect(&w).await.unwrap();
    assert!(
        report
            .changes
            .iter()
            .any(|c| c.path == "src/a file" && c.index == 'D')
    );
    assert!(
        report
            .changes
            .iter()
            .any(|c| c.path == "src/a file" && c.index == '?')
    );
    assert_eq!(
        f.repo.retire_at(&w, &report.fingerprint).await,
        Err(Error::Dirty)
    );
}

#[tokio::test]
async fn ambiguous_registrations_and_private_refs_block_cleanup() {
    let f = Fixture::new().await.unwrap();
    let (w, path) = f.create().await.unwrap();
    let admin = f.repo.admin(&w.reservation);
    let fingerprint = f.repo.inspect(&w).await.unwrap().fingerprint;
    let reference = f.source.join(".git/refs/heads").join(&w.reservation.branch);
    let previous = fs::read(&reference).unwrap();
    fs::write(&reference, "ref: refs/heads/main\n").unwrap();
    assert_eq!(
        f.repo.retire_at(&w, &fingerprint).await,
        Err(Error::IdentityChanged)
    );
    fs::write(&reference, previous).unwrap();
    let refs = admin.join("refs");
    fs::create_dir_all(&refs).unwrap();
    fs::write(refs.join("saved"), format!("{}\n", w.reservation.base)).unwrap();
    assert_eq!(f.repo.retire_at(&w, &fingerprint).await, Err(Error::Dirty));
    assert!(refs.join("saved").exists());
    fs::rename(&refs, f.managed.join("saved-refs")).unwrap();
    symlink(&f.source, &refs).unwrap();
    assert_eq!(
        f.repo.retire_at(&w, &fingerprint).await,
        Err(Error::UnsafePath)
    );
    fs::remove_file(&refs).unwrap();
    let duplicate = admin.with_file_name("duplicate");
    fs::create_dir(&duplicate).unwrap();
    for name in ["HEAD", "gitdir", "commondir"] {
        fs::copy(admin.join(name), duplicate.join(name)).unwrap();
    }
    assert_eq!(
        f.repo.retire_at(&w, &fingerprint).await,
        Err(Error::Conflict)
    );
    assert!(duplicate.exists() && admin.exists() && path.exists());
}
