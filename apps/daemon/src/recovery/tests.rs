use super::*;
use superquinch_storage::{Change, Outcome as Record};

fn private_parent() -> TempDir {
    let mut builder = Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder
        .prefix("sq")
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap()
}

#[test]
fn truncated_growing_and_short_write_copies_do_not_produce_an_accepted_digest() {
    let body = b"sample";
    assert!(copy_image(&body[..], io::sink(), 7).is_err());
    assert!(copy_image(&body[..], io::sink(), 5).is_err());
    assert!(copy_image(&body[..], &mut [0; 2][..], 6).is_err());
}

#[tokio::test]
async fn incomplete_publication_is_guarded_and_never_clobbers_an_existing_file() {
    let root = private_parent();
    let source = Offline::lock(DataDir::create_new(&root.path().join("in")).unwrap()).unwrap();
    let path = root.path().join("out");
    let target = source.destination(&path).unwrap();
    let staged = target.empty().unwrap();
    fs::write(&staged, b"first").unwrap();
    target.publish(staged, STATE).unwrap();
    let second = target.empty().unwrap();
    fs::write(&second, b"replacement").unwrap();
    assert!(target.publish(second, STATE).is_err());
    // Simulate loss after publication and before the commit guard is removed.
    drop(target);
    let reopened = Offline::existing(&path).unwrap();
    assert!(require_store(&reopened.dir).is_err());
    assert_eq!(fs::read(path.join(STATE)).unwrap(), b"first");
}

#[tokio::test]
async fn valid_sqlite_with_an_undecodable_projection_does_not_become_an_archive() {
    let root = private_parent();
    let source = DataDir::create_new(&root.path().join("input")).unwrap();
    let db = source.path().join(STATE);
    let store = Store::open(&db).await.unwrap();
    store
        .commit(Change {
            expected_revision: 0,
            key: &RequestKey::generate().to_string(),
            fingerprint: &[1; 32],
            projection: b"unsupported checkpoint",
            events: &[],
            outcome: Record::Complete(b"{}"),
        })
        .await
        .unwrap();
    store.close().await;
    assert_eq!(Store::verify(&db).await.unwrap().revision, 1);
    let archive = root.path().join("archive");
    assert!(backup(source.path(), &archive).await.is_err());
    assert!(archive.join(INCOMPLETE).is_file());
    assert!(!archive.join(MANIFEST).exists());
    assert!(!archive.join(IMAGE).exists());
    assert!(verify(&archive).await.is_err());
    assert_eq!(Store::verify(&db).await.unwrap().revision, 1);
}

#[tokio::test]
async fn interrupted_rehearsal_has_no_bootable_store() {
    let root = private_parent();
    let dir = DataDir::create_new(&root.path().join("source")).unwrap();
    let db = dir.path().join(STATE);
    Store::open(&db).await.unwrap().close().await;
    let version = Store::verify(&db).await.unwrap();
    let pending = rehearse(&dir, File::open(&db).unwrap(), version, None, false)
        .await
        .unwrap();
    assert!(!pending.scratch.path().join(STATE).exists());
    assert!(pending.scratch.path().join(REHEARSAL).is_file());
    assert!(pending.scratch.path().join(INCOMPLETE).is_file());
    // Windows scratch inherits its parent's private ACL. It is intentionally
    // not a separately protected state root. Check the marker guard directly.
    assert!(check_markers(pending.scratch.path()).is_err());
    assert!(
        backup(pending.scratch.path(), &root.path().join("out"))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn maintenance_never_probes_or_replaces_an_unrelated_socket() {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixListener;
    let root = private_parent();
    let dir = DataDir::create_new(&root.path().join("private")).unwrap();
    let socket = dir.path().join("rpc.sock");
    drop(UnixListener::bind(&socket).unwrap());
    let inode = fs::metadata(&socket).unwrap().ino();
    assert!(verify(dir.path()).await.is_err());
    assert!(
        backup(dir.path(), &root.path().join("archive"))
            .await
            .is_err()
    );
    assert_eq!(inode, fs::metadata(socket).unwrap().ino());
}
