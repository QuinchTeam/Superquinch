use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener as ForeignListener;

use super::*;
use crate::tests::private_parent;

#[test]
fn rejects_other_user_ids_and_insecure_paths() {
    assert!(require_owner(geteuid().as_raw().wrapping_add(1)).is_err());
    let parent = private_parent();
    let path = parent.path().join("existing");
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
    assert!(DataDir::open(&path).is_err());
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o755);
    fs::set_permissions(&path, Permissions::from_mode(0o777)).unwrap();
    assert!(DataDir::open(&path.join("private")).is_err());
    assert!(!path.join("private").exists());
    let alias = parent.path().join("alias");
    symlink(&path, &alias).unwrap();
    assert!(DataDir::open(&alias).is_err());
    assert!(DataDir::open(&alias.join("private")).is_err());
    fs::create_dir(path.join("subdir")).unwrap();
    assert!(directory_identity(&alias).is_err());
    assert!(directory_identity(&alias.join("subdir")).is_err());
}

#[test]
fn reads_only_the_validated_policy_handle_and_rejects_unsafe_replacements() {
    use std::io::Read;

    let parent = private_parent();
    let dir = DataDir::open(&parent.path().join("state")).unwrap();
    let name = "providers.json";
    let path = dir.path().join(name);
    fs::write(&path, b"approved").unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
    assert!(dir.read_policy(name).is_err());
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    let mut validated = dir.open_policy(name).unwrap();
    let moved = dir.path().join("moved");
    fs::rename(&path, &moved).unwrap();
    fs::write(&path, b"replacement").unwrap();
    let mut read = String::new();
    validated.read_to_string(&mut read).unwrap();
    assert_eq!(read, "approved");
    fs::remove_file(&path).unwrap();
    symlink(&moved, &path).unwrap();
    assert!(dir.read_policy(name).is_err());
    fs::remove_file(&path).unwrap();
    rustix::fs::mkfifoat(&*dir.handle, name, Mode::RUSR | Mode::WUSR).unwrap();
    assert!(dir.read_policy(name).is_err());
}

#[tokio::test]
async fn stale_socket_recovery_preserves_live_endpoints_and_sets_private_modes() {
    let parent = private_parent();
    let dir = DataDir::open(&parent.path().join("state")).unwrap();
    assert_eq!(dir.handle.metadata().unwrap().mode() & 0o777, 0o700);
    let socket = dir.path().join(SOCKET);
    let foreign = ForeignListener::bind(&socket).unwrap();
    assert!(matches!(Listener::bind(&dir), Err(e) if e.kind() == io::ErrorKind::AddrInUse));
    assert!(socket.exists());
    drop(foreign);
    let listener = Listener::bind(&dir).unwrap();
    assert_eq!(fs::metadata(&socket).unwrap().mode() & 0o777, 0o600);
    fs::set_permissions(&socket, Permissions::from_mode(0o666)).unwrap();
    assert!(connect(&dir).await.is_err());
    drop(listener);
    assert!(!socket.exists());
}

#[tokio::test]
async fn preserves_unrelated_files_links_and_replaced_endpoints() {
    let parent = private_parent();
    let dir = DataDir::open(&parent.path().join("state")).unwrap();
    let path = dir.path().join(SOCKET);
    let target = dir.path().join("original");
    fs::write(&target, "important").unwrap();
    symlink(&target, &path).unwrap();
    assert!(Listener::bind(&dir).is_err());
    assert!(connect(&dir).await.is_err());
    assert_eq!(fs::read_link(&path).unwrap(), target);
    fs::remove_file(&path).unwrap();
    fs::write(&path, "another file").unwrap();
    assert!(Listener::bind(&dir).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"another file");
    fs::remove_file(&path).unwrap();

    let listener = Listener::bind(&dir).unwrap();
    fs::rename(&path, dir.path().join("retained")).unwrap();
    let replacement = ForeignListener::bind(&path).unwrap();
    drop(listener);
    assert!(path.exists());
    assert_eq!(fs::read(target).unwrap(), b"important");
    drop(replacement);
}

#[tokio::test]
async fn refuses_a_replaced_root_and_cleans_only_the_original_directory() {
    let parent = private_parent();
    let path = parent.path().join("state");
    let moved = parent.path().join("moved");
    let original = DataDir::open(&path).unwrap();
    let listener = Listener::bind(&original).unwrap();
    fs::rename(&path, &moved).unwrap();
    let replacement = DataDir::open(&path).unwrap();
    let other = Listener::bind(&replacement).unwrap();
    assert!(connect(&original).await.is_err());
    assert!(Listener::bind(&original).is_err());
    drop(listener);
    assert!(!moved.join(SOCKET).exists());
    assert!(path.join(SOCKET).exists());
    drop(other);
}

#[tokio::test]
async fn changing_the_type_of_a_bound_socket_never_chmods_or_unlinks_a_symlink() {
    let parent = private_parent();
    let state = DataDir::open(&parent.path().join("state")).unwrap();
    let listener = Listener::bind(&state).unwrap();
    let socket = state.path().join(SOCKET);
    let original = state.path().join("unrelated");
    fs::write(&original, "must survive").unwrap();
    fs::set_permissions(&original, Permissions::from_mode(0o400)).unwrap();
    fs::remove_file(&socket).unwrap();
    symlink(&original, &socket).unwrap();
    assert!(restrict_socket(&listener.directory, &listener.identity).is_err());
    drop(listener);
    assert_eq!(fs::read_link(socket).unwrap(), original);
    assert_eq!(fs::metadata(original).unwrap().mode() & 0o777, 0o400);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn linux_descriptor_paths_work_beyond_sockaddr_un_length() {
    let parent = private_parent();
    let state = DataDir::open(&parent.path().join("a".repeat(128))).unwrap();
    let mut listener = Listener::bind(&state).unwrap();
    let (server, client) = tokio::join!(listener.accept(), connect(&state));
    assert!(server.is_ok());
    assert!(client.is_ok());
}
