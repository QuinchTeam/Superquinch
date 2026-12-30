use std::{fs, path::Path};

use tempfile::{Builder, TempDir};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::{DataDir, Listener, Stream, connect, directory_identity};

pub(super) fn private_parent() -> TempDir {
    let mut builder = Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    // A short prefix leaves space in macOS's sockaddr_un. Canonicalize only
    // the system temp root before creating the test's own private directory.
    builder
        .prefix("sq")
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap()
}

#[test]
fn backup_sources_are_existing_and_destinations_exclusive() {
    let parent = private_parent();
    let root = parent.path().join("new");
    assert!(DataDir::existing(&root).is_err());
    assert!(DataDir::create_new(&root.join("nested")).is_err());
    assert!(!root.exists());
    let first = DataDir::create_new(&root).unwrap();
    assert!(DataDir::create_new(&root).is_err());
    assert_eq!(first.path(), DataDir::existing(&root).unwrap().path());
}

#[test]
fn directory_identity_tracks_a_directory_across_renames_without_creating_it() {
    let parent = private_parent();
    let workspace = parent.path().join("workspace");
    let moved = parent.path().join("moved");
    assert!(directory_identity(Path::new("relative")).is_err());
    assert!(directory_identity(&workspace).is_err());
    assert!(!workspace.exists());
    fs::create_dir(&workspace).unwrap();
    let original = directory_identity(&workspace).unwrap();
    let file = workspace.join("file");
    fs::write(&file, b"data").unwrap();
    assert!(directory_identity(&file).is_err());
    assert_eq!(directory_identity(&workspace).unwrap(), original);
    fs::rename(&workspace, &moved).unwrap();
    fs::create_dir(&workspace).unwrap();
    assert_eq!(directory_identity(&moved).unwrap(), original);
    assert_ne!(directory_identity(&workspace).unwrap(), original);
}

#[test]
fn policy_is_a_required_bounded_private_single_link_file_outside_repositories() {
    let parent = private_parent();
    let state = DataDir::open(&parent.path().join("state")).unwrap();
    let name = "providers.json";
    let path = state.path().join(name);
    assert!(state.read_policy(name).is_err());
    assert!(state.read_policy("../providers.json").is_err());
    let limit = vec![b'x'; 65_536];
    fs::write(&path, &limit).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(state.read_policy(name).unwrap(), limit);
    fs::write(&path, vec![b'x'; 65_537]).unwrap();
    assert!(state.read_policy(name).is_err());
    fs::write(&path, b"{}").unwrap();
    let alias = state.path().join("copy");
    fs::hard_link(&path, &alias).unwrap();
    assert!(state.read_policy(name).is_err());
    fs::remove_file(alias).unwrap();
    assert_eq!(state.read_policy(name).unwrap(), b"{}");
    fs::create_dir(parent.path().join(".git")).unwrap();
    assert!(state.read_policy(name).is_err());
}

#[test]
fn transport_fits_the_daemon_boundary() {
    fn stream<T: AsyncRead + AsyncWrite + Send + Unpin>() {}
    fn shared<T: Send + Sync>() {}
    fn owned<T: Send>() {}
    stream::<Stream>();
    shared::<DataDir>();
    owned::<Listener>();
}

#[test]
fn validates_roots_and_reopens_the_same_directory() {
    let parent = private_parent();
    assert!(DataDir::open(Path::new("relative")).is_err());
    // PathBuf::push normalizes ".." when the Windows prefix is verbatim.
    // Supply the actual traversal to the validator instead.
    let mut traversal = parent.path().as_os_str().to_owned();
    traversal.push(if cfg!(windows) {
        r"\first\..\other"
    } else {
        "/first/../other"
    });
    assert!(DataDir::open(Path::new(&traversal)).is_err());
    assert!(!parent.path().join("first").exists());
    let path = parent.path().join("missing").join("state");
    let first = DataDir::open(&path).unwrap();
    let second = DataDir::open(&path).unwrap();
    assert_eq!(first.path(), path);
    assert_eq!(second.path(), path);
    let file = path.join("file");
    std::fs::write(&file, "unchanged").unwrap();
    assert!(DataDir::open(&file).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"unchanged");
}

#[tokio::test]
async fn authenticates_both_ends_and_rebinds_after_clean_shutdown() {
    let parent = private_parent();
    let state = DataDir::open(&parent.path().join("state")).unwrap();
    assert!(connect(&state).await.is_err());
    let mut listener = Listener::bind(&state).unwrap();
    assert!(Listener::bind(&state).is_err());
    for _ in 0..2 {
        let (client, server) = tokio::join!(connect(&state), listener.accept());
        let (mut client, mut server) = (client.unwrap(), server.unwrap());
        client.write_all(b"hello").await.unwrap();
        let mut buf = [0; 5];
        server.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hello");
        server.write_all(b"reply").await.unwrap();
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"reply");
        drop(client);
        assert_eq!(server.read(&mut buf).await.unwrap(), 0);
    }
    drop(listener);
    assert!(connect(&state).await.is_err());
    drop(Listener::bind(&state).unwrap());
}

#[tokio::test]
async fn losing_an_accept_race_preserves_the_endpoint_and_final_response() {
    let parent = private_parent();
    let path = parent.path().join("state");
    let mut listener = Listener::bind(&DataDir::open(&path).unwrap()).unwrap();
    let state = DataDir::open(&path).unwrap();
    // The daemon races acceptance against shutdown and other commands.
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("no client has connected"),
        _ = std::future::ready(()) => {}
    }
    let (client, server) = tokio::join!(connect(&state), listener.accept());
    let mut client = client.unwrap();
    let mut server = server.unwrap();
    server.write_all(b"ok\n").await.unwrap();
    server.flush().await.unwrap();
    drop(server);
    let mut response = Vec::new();
    client.read_to_end(&mut response).await.unwrap();
    assert_eq!(response, b"ok\n");
}
