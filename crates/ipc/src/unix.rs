use std::fs::{File, Metadata, TryLockError};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat, mkdirat, openat, statat, unlinkat};
use rustix::io::Errno;
use rustix::net::SocketAddrUnix;
use rustix::process::geteuid;
use tokio::net::{UnixListener, UnixSocket, UnixStream};

use crate::{Access, denied, validate_path};

const SOCKET: &str = "rpc.sock";

/// Return the device and inode of an existing absolute directory. No component
/// may be a symlink. This is an identity check, not a permissions check.
pub fn directory_identity(path: &Path) -> io::Result<[u64; 2]> {
    validate_path(path)?;
    let info = walk(path, Walk::Identify)?.metadata()?;
    Ok([info.dev(), info.ino()])
}

/// Private state root. The open descriptor pins its identity across path changes.
#[derive(Clone, Debug)]
pub struct DataDir {
    path: PathBuf,
    handle: Arc<File>,
}

impl DataDir {
    pub(super) fn private(path: &Path, access: Access) -> io::Result<Self> {
        validate_path(path)?;
        let handle = Arc::new(walk(path, Walk::Private(access))?);
        Ok(Self {
            path: path.to_owned(),
            handle,
        })
    }

    /// Absolute path of the validated directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Recheck private access and the original directory identity after a
    /// blocking operation, without opening any files inside the directory.
    pub fn revalidate(&self) -> io::Result<()> {
        self.reopen().map(drop)
    }

    /// Validate an optional user-owned private regular file before reading.
    pub fn validate_file(&self, name: &str) -> io::Result<()> {
        validate_filename(name)?;
        let dir = self.reopen()?;
        let info = match statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(info) => info,
            Err(Errno::NOENT) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        validate_private_file(&info)
    }

    pub(super) fn open_policy(&self, name: &str) -> io::Result<File> {
        validate_filename(name)?;
        let dir = self.reopen()?;
        // Validate the handle we read. Never follow a swapped symlink, wait on
        // a FIFO writer or acquire a controlling terminal before the type check.
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let handle = openat(&dir, name, flags, Mode::empty())?;
        validate_private_file(&rustix::fs::fstat(&handle)?)?;
        Ok(File::from(handle))
    }

    fn endpoint(&self) -> PathBuf {
        // Linux resolves this short name relative to a pinned directory. It also
        // avoids sockaddr_un's length limit for deeply nested state roots.
        #[cfg(target_os = "linux")]
        return proc_path(self.handle.as_ref()).join(SOCKET);
        #[cfg(not(target_os = "linux"))]
        self.path.join(SOCKET)
    }

    fn reopen(&self) -> io::Result<File> {
        let fresh = walk(&self.path, Walk::Private(Access::Existing))?;
        let original = self.handle.metadata()?;
        let current = fresh.metadata()?;
        if (original.dev(), original.ino()) != (current.dev(), current.ino()) {
            return Err(denied("state directory was replaced"));
        }
        Ok(fresh)
    }
}

/// Identify a validated handle without reading its contents.
pub fn file_identity(file: &File) -> io::Result<[u64; 2]> {
    let info = file.metadata()?;
    Ok([info.dev(), info.ino()])
}

fn validate_filename(name: &str) -> io::Result<()> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        || name.starts_with('.')
    {
        return Err(denied("invalid private file name"));
    }
    Ok(())
}

fn validate_private_file(info: &Stat) -> io::Result<()> {
    require_owner(info.st_uid)?;
    if FileType::from_raw_mode(info.st_mode) != FileType::RegularFile
        || info.st_mode & 0o7777 != 0o600
        || info.st_nlink != 1
    {
        return Err(denied(
            "private files must be regular mode 0600 files with one link",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn proc_path(fd: &impl std::os::fd::AsRawFd) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

enum Walk {
    Identify,
    Private(Access),
}

fn walk(path: &Path, purpose: Walk) -> io::Result<File> {
    let mut parent = File::open("/")?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            continue;
        };
        if matches!(purpose, Walk::Private(Access::CreateNew)) && components.peek().is_none() {
            mkdirat(&parent, name, Mode::RWXU)?;
        }
        let next = match openat(&parent, name, flags, Mode::empty()) {
            Err(Errno::NOENT) if matches!(purpose, Walk::Private(Access::OpenOrCreate)) => {
                match mkdirat(&parent, name, Mode::RWXU) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(e.into()),
                }
                openat(&parent, name, flags, Mode::empty())?
            }
            result => result?,
        };
        parent = File::from(next);
        if !matches!(purpose, Walk::Identify) {
            check_ancestor(&parent.metadata()?)?;
        }
    }
    if matches!(purpose, Walk::Identify) {
        return Ok(parent);
    }
    let root = parent.metadata()?;
    require_owner(root.uid())?;
    if root.mode() & 0o7777 != 0o700 {
        return Err(denied("state directory must have mode 0700"));
    }
    Ok(parent)
}

fn check_ancestor(info: &Metadata) -> io::Result<()> {
    // A root- or user-owned sticky directory such as /tmp protects entries
    // owned by this user against replacement by a different unprivileged UID.
    if (info.uid() != 0 && info.uid() != geteuid().as_raw())
        || (info.mode() & 0o022 != 0 && info.mode() & 0o1000 == 0)
    {
        return Err(denied(
            "untrusted owner or writable state-directory ancestor",
        ));
    }
    Ok(())
}

fn require_owner(uid: u32) -> io::Result<()> {
    if uid != geteuid().as_raw() {
        return Err(denied("IPC requires the same effective user"));
    }
    Ok(())
}

fn socket_info(dir: &File) -> io::Result<Stat> {
    let info = statat(dir, SOCKET, AtFlags::SYMLINK_NOFOLLOW)?;
    require_owner(info.st_uid)?;
    if FileType::from_raw_mode(info.st_mode) != FileType::Socket || info.st_nlink != 1 {
        return Err(denied("IPC endpoint must be a single, owned socket"));
    }
    Ok(info)
}

fn same_socket(expected: &Stat, current: &Stat) -> io::Result<()> {
    if (expected.st_dev, expected.st_ino) != (current.st_dev, current.st_ino) {
        return Err(denied("IPC endpoint was replaced"));
    }
    Ok(())
}

fn remove_socket(dir: &File, expected: &Stat) -> io::Result<()> {
    same_socket(expected, &socket_info(dir)?)?;
    unlinkat(dir, SOCKET, AtFlags::empty())?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn restrict_socket(dir: &File, expected: &Stat) -> io::Result<()> {
    // Linux's fchmodat lacks AT_SYMLINK_NOFOLLOW. Pin the path without
    // following a replacement link, then chmod the verified object via procfs.
    let fd = openat(
        dir,
        SOCKET,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    same_socket(expected, &rustix::fs::fstat(&fd)?)?;
    rustix::fs::chmod(proc_path(&fd), Mode::RUSR | Mode::WUSR)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn restrict_socket(dir: &File, expected: &Stat) -> io::Result<()> {
    same_socket(expected, &socket_info(dir)?)?;
    rustix::fs::chmodat(
        dir,
        SOCKET,
        Mode::RUSR | Mode::WUSR,
        AtFlags::SYMLINK_NOFOLLOW,
    )?;
    Ok(())
}

fn busy() -> io::Error {
    io::Error::new(io::ErrorKind::AddrInUse, "daemon already listening")
}

fn lock_directory(dir: &File) -> io::Result<()> {
    // An independent descriptor per bind keeps duplicate owners out even while
    // recovering a stale path. The kernel releases the flock on process exit.
    match dir.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(busy()),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    Ok(())
}

pub(super) fn maintenance(data: &DataDir) -> io::Result<File> {
    let directory = data.reopen()?;
    lock_directory(&directory)?;
    Ok(directory)
}

fn prepare_socket(dir: &File, path: &Path) -> io::Result<()> {
    lock_directory(dir)?;
    let previous = match socket_info(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    // Never block on another service's full backlog. Only an explicit refusal
    // proves a stale socket. An in-progress connection is not evidence of death.
    let probe = UnixSocket::new_stream()?;
    let address = SocketAddrUnix::new(path)?;
    match rustix::net::connect(&probe, &address) {
        Err(Errno::CONNREFUSED) => remove_socket(dir, &previous),
        _ => Err(busy()),
    }
}

/// An authenticated Unix-domain byte stream.
pub type Stream = UnixStream;

/// Exclusive daemon endpoint. Only the socket created by this listener is removed.
pub struct Listener {
    socket: UnixListener,
    directory: File,
    identity: Stat,
}

impl Listener {
    /// Claim an exclusive socket in the private directory, recovering a stale one.
    pub fn bind(data: &DataDir) -> io::Result<Self> {
        let directory = data.reopen()?;
        let path = data.endpoint();
        prepare_socket(&directory, &path)?;
        let socket = UnixListener::bind(path)?;
        let identity = socket_info(&directory)?;
        let listener = Self {
            socket,
            directory,
            identity,
        };
        // The containing directory is private even before chmod. Never change
        // the process-wide umask, which would race other threads.
        restrict_socket(&listener.directory, &listener.identity)?;
        Ok(listener)
    }

    /// Authenticate the kernel-reported peer before exposing any application bytes.
    pub async fn accept(&mut self) -> io::Result<Stream> {
        let (stream, _) = self.socket.accept().await?;
        let peer = stream
            .peer_cred()
            .map_err(|_| denied("could not verify local peer"))?;
        require_owner(peer.uid())?;
        Ok(stream)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Cleanup is best effort. A future bind can recover a refused socket.
        let _ = remove_socket(&self.directory, &self.identity);
    }
}

/// Connect only to the same user's private socket, verifying the actual peer.
pub async fn connect(data: &DataDir) -> io::Result<Stream> {
    let directory = data.reopen()?;
    let info = socket_info(&directory)?;
    if info.st_mode & 0o7777 != 0o600 {
        return Err(denied("IPC socket must have mode 0600"));
    }
    let stream = UnixStream::connect(data.endpoint()).await?;
    require_owner(stream.peer_cred()?.uid())?;
    Ok(stream)
}

#[cfg(test)]
mod tests;
