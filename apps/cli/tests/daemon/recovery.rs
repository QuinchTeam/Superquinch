//! Offline recovery must never activate a scheduler or import local policy.
use super::*;
use std::fs;

fn verify(archive: &Harness) -> Output {
    fixture_binary(false)
        .args(["--json", "store", "verify", "--from"])
        .arg(&archive.dir)
        .output()
        .unwrap()
}

#[test]
fn stopped_store_round_trip_replays_receipts_and_preserves_the_original() {
    let source = Harness::new();
    let archive = Harness::new();
    let restored = Harness::new();
    let path = archive.dir.to_str().unwrap();
    let backup = ["store", "backup", "--to", path];
    let restore = ["store", "restore", "--from", path];

    source.rejected(&backup, -32095);
    assert!(!source.dir.exists());
    source.ok(&["daemon", "start"]);
    source.ok(&["profile", "register", "offline"]);
    let parent = field(&source.ok(&["session", "create", "offline"]), "session");
    let session = field(
        &source.ok(&["session", "create", "offline", "--parent", &parent]),
        "session",
    );
    source.ok(&["message", "send", &parent, &session, "recovery proof"]);
    let task = field(&source.ok(&["task", "assign", &session, "count"]), "task");
    let key = RequestKey::generate().to_string();
    let execute = ["--key", &key, "task", "execute", &session, &task];
    let result = source.ok(&execute);
    let history = source.ok(&["session", "history"]);
    source.rejected(&backup, -32095);
    assert!(!archive.dir.exists());
    source.ok(&["daemon", "stop"]);

    let db = source.dir.join("state.sqlite3");
    let original = fs::read(&db).unwrap();
    for name in ["providers.json", "workspaces.json", "mcp.json", "auth.json"] {
        fs::write(source.dir.join(name), b"fixture-only-private-file").unwrap();
    }
    let report = source.ok(&backup);
    assert_eq!(report["source_schema"], 4);
    assert_eq!(report["source_cursor"], history["next"]);
    assert_eq!(report["unfinished_plans"], 0);
    source.rejected(&backup, -32095);
    assert_eq!(fs::read(&db).unwrap(), original);
    assert_eq!(fs::read_dir(&archive.dir).unwrap().count(), 2);
    let image = archive.dir.join("snapshot.sqlite3");
    let frozen = fs::read(&image).unwrap();
    let verified = verify(&archive);
    assert!(verified.status.success(), "{verified:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&verified.stdout).unwrap(),
        report
    );
    archive.rejected(&["daemon", "start"], -32094);
    assert!(!archive.dir.join("state.sqlite3").exists());

    source.rejected(&restore, -32095);
    assert_eq!(restored.ok(&restore), report);
    assert_eq!(fs::read_dir(&restored.dir).unwrap().count(), 1);
    assert!(restored.dir.join("state.sqlite3").is_file());
    assert_eq!(fs::read(&image).unwrap(), frozen);
    restored.rejected(&["daemon", "status"], -32090);
    restored.rejected(&restore, -32095);
    let boot = restored.ok(&["daemon", "start"]);
    assert_eq!(boot["cursor"], history["next"]);
    assert_eq!(restored.ok(&execute), result);
    assert_eq!(restored.ok(&["task", "result", &task]), result);
    assert_eq!(restored.ok(&["session", "history"]), history);
    restored.ok(&["session", "cancel", &session]);
    restored.ok(&["daemon", "stop"]);
    assert_eq!(fs::read(&db).unwrap(), original);
    source.ok(&["daemon", "start"]);
    assert_eq!(source.ok(&["session", "history"]), history);
    source.ok(&["daemon", "stop"]);
}

#[test]
fn interrupted_modified_or_linked_archives_cannot_boot_or_publish_a_store() {
    let source = Harness::new();
    let archive = Harness::new();
    let target = Harness::new();
    source.ok(&["daemon", "start"]);
    source.ok(&["daemon", "stop"]);
    let path = archive.dir.to_str().unwrap();
    source.ok(&["store", "backup", "--to", path]);
    let restore = ["store", "restore", "--from", path];
    let failed = || {
        target.rejected(&restore, -32095);
        assert!(!target.dir.exists());
        assert!(!verify(&archive).status.success());
    };
    let image = archive.dir.join("snapshot.sqlite3");
    let alias = archive.dir.join("alias");
    fs::hard_link(&image, &alias).unwrap();
    failed();
    fs::remove_file(alias).unwrap();
    for name in [
        "snapshot.sqlite3-wal",
        "snapshot.sqlite3-shm",
        "snapshot.sqlite3-journal",
        "recovery-incomplete",
    ] {
        let path = archive.dir.join(name);
        fs::write(&path, b"stale").unwrap();
        failed();
        fs::remove_file(path).unwrap();
    }
    let mut damaged = fs::read(&image).unwrap();
    let last = damaged.len() - 1;
    damaged[last] ^= 0x01;
    fs::write(&image, &damaged).unwrap();
    failed();
    fs::remove_file(archive.dir.join("archive.json")).unwrap();
    failed();

    let _dir = DataDir::create_new(&target.dir).unwrap();
    fs::write(target.dir.join("recovery-incomplete"), b"").unwrap();
    target.rejected(&["daemon", "start"], -32094);
    assert!(!target.dir.join("state.sqlite3").exists());
}

#[cfg(unix)]
#[test]
fn reject_unsafe_source_and_nested_or_repository_destinations() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let source = Harness::new();
    let archive = Harness::new();
    source.ok(&["daemon", "start"]);
    source.ok(&["daemon", "stop"]);
    let nested = source.dir.join("backup");
    source.rejected(
        &["store", "backup", "--to", nested.to_str().unwrap()],
        -32095,
    );
    assert!(!nested.exists());
    let repo = archive.dir.parent().unwrap().join(".git");
    fs::create_dir(&repo).unwrap();
    let backup = ["store", "backup", "--to", archive.dir.to_str().unwrap()];
    source.rejected(&backup, -32095);
    fs::remove_dir(repo).unwrap();
    let state = source.dir.join("state.sqlite3");
    let sidecar = source.dir.join("state.sqlite3-wal");
    symlink(&state, &sidecar).unwrap();
    source.rejected(&backup, -32095);
    fs::remove_file(sidecar).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o644)).unwrap();
    source.rejected(&backup, -32095);
    assert!(!archive.dir.exists());
}
