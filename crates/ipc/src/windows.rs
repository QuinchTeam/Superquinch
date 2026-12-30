//! Win32 has no safe standard-library API for supplying a protected DACL to
//! CreateNamedPipeW. Keep all FFI here, synchronous and scoped to owned handles.

use std::ffi::{OsStr, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{offset_of, replace, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::pin::Pin;
use std::ptr::{from_mut, null_mut};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, ERROR_SUCCESS, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, GetAce,
    GetLengthSid, GetSecurityDescriptorControl, GetTokenInformation, INHERITED_ACE,
    IsValidSecurityDescriptor, OBJECT_INHERIT_ACE, OWNER_SECURITY_INFORMATION, PSID,
    SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, TOKEN_OWNER, TOKEN_QUERY,
    TOKEN_USER, TokenOwner, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetFileInformationByHandle, READ_CONTROL,
    SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;

use crate::{denied, validate_path};

fn checked(success: i32) -> io::Result<()> {
    if success == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut result: Vec<_> = value.encode_wide().collect();
    if result.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded NUL"));
    }
    result.push(0);
    Ok(result)
}

// Only wrap results whose documented deallocator is LocalFree.
struct LocalMemory(*mut c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        // SAFETY: We own this single allocation and borrow its contents only until drop.
        unsafe { LocalFree(self.0) };
    }
}

/// The caller must provide a valid SID for the duration of this call.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: The caller keeps the SID alive. On success Win32 allocates a
    // NUL-terminated wide string. LocalMemory owns it until we copy its contents.
    checked(unsafe { ConvertSidToStringSidW(sid, &mut text) })?;
    let _storage = LocalMemory(text.cast());
    let mut length = 0;
    // SAFETY: The returned string ends with an initialized NUL and stays alive here.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: The loop counted exactly these initialized UTF-16 units.
    let units = unsafe { std::slice::from_raw_parts(text, length) };
    String::from_utf16(units).map_err(|_| denied("invalid Windows identity"))
}

fn process_token(process: HANDLE) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    // SAFETY: The process is either a current-process pseudo-handle or borrowed
    // from an OwnedHandle. A successful call transfers ownership of one token.
    checked(unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) })?;
    // SAFETY: OpenProcessToken succeeded and no other object owns this handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

fn process_sid(process: HANDLE) -> io::Result<String> {
    let token = process_token(process)?;
    #[repr(C)]
    struct TokenBuffer {
        user: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut buffer = TokenBuffer {
        user: TOKEN_USER::default(),
        sid: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    let mut returned = 0;
    // SAFETY: The buffer starts with an aligned TOKEN_USER followed by enough
    // room for a maximum-size SID. Win32 checks the buffer length on entry.
    checked(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            from_mut(&mut buffer).cast(),
            size_of::<TokenBuffer>() as u32,
            &mut returned,
        )
    })?;
    // SAFETY: A successful TokenUser query set the SID pointer into this live buffer.
    unsafe { sid_text(buffer.user.User.Sid) }
}

fn current_sid() -> io::Result<String> {
    // SAFETY: GetCurrentProcess returns a borrowed pseudo-handle with no arguments.
    process_sid(unsafe { GetCurrentProcess() })
}

// Windows can assign the token's default owner to SQLite-created files even
// though the file inherits a single grant to the user from its parent.
fn current_default_owner() -> io::Result<String> {
    // SAFETY: GetCurrentProcess returns a borrowed pseudo-handle with no arguments.
    let token = process_token(unsafe { GetCurrentProcess() })?;
    #[repr(C)]
    struct OwnerBuffer {
        owner: TOKEN_OWNER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut buffer = OwnerBuffer {
        owner: TOKEN_OWNER::default(),
        sid: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    let mut returned = 0;
    // SAFETY: The buffer starts with an aligned TOKEN_OWNER and has room for
    // a maximum-size SID. The owned query handle remains live during this call.
    checked(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenOwner,
            from_mut(&mut buffer).cast(),
            size_of::<OwnerBuffer>() as u32,
            &mut returned,
        )
    })?;
    // SAFETY: The query succeeded and the owner SID borrows the live buffer.
    unsafe { sid_text(buffer.owner.Owner) }
}

fn verify_peer(pipe: &impl AsRawHandle, server_end: bool, owner: &str) -> io::Result<u32> {
    let mut pid = 0;
    // SAFETY: The connected pipe handle is borrowed throughout, and the PID
    // output has the size and alignment required by both APIs.
    checked(unsafe {
        if server_end {
            GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid)
        } else {
            GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid)
        }
    })?;
    // SAFETY: Request only process identity access. Win32 validates the peer PID.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcess returned a new, non-null owned handle.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    if process_sid(process.as_raw_handle())? != owner {
        return Err(denied("IPC requires the same Windows user"));
    }
    Ok(pid)
}

fn with_acl<T>(
    sddl: &str,
    create: impl FnOnce(&mut SECURITY_ATTRIBUTES) -> io::Result<T>,
) -> io::Result<T> {
    let description = wide(OsStr::new(sddl))?;
    let mut descriptor = null_mut();
    // SAFETY: The descriptor text is NUL terminated. The output is owned on success.
    checked(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            description.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    })?;
    let memory = LocalMemory(descriptor);
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: memory.0,
        bInheritHandle: 0,
    };
    create(&mut attributes)
}

enum Object<'a> {
    Directory(&'a File),
    File(&'a File),
    Pipe(&'a NamedPipeClient),
}

const BUILTIN_ADMINISTRATORS: &str = "S-1-5-32-544";

fn check_owner(object: &Object<'_>, owner: &str, user: &str) -> io::Result<()> {
    if owner == user {
        return Ok(());
    }
    // Never extend this exception to directories, pipe endpoints or ACL
    // trustees. Only the OS-selected Administrators owner is eligible.
    if matches!(object, Object::File(_))
        && owner == BUILTIN_ADMINISTRATORS
        && current_default_owner()? == owner
    {
        return Ok(());
    }
    Err(denied("untrusted owner of private IPC object"))
}

fn verify_access(object: Object<'_>, expected: &str) -> io::Result<()> {
    let (handle, kind) = match object {
        Object::Directory(file) | Object::File(file) => (file.as_raw_handle(), SE_FILE_OBJECT),
        Object::Pipe(pipe) => (pipe.as_raw_handle(), SE_KERNEL_OBJECT),
    };
    let mut owner = null_mut();
    let mut dacl = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: The object is open for READ_CONTROL. Owner and ACL pointers
    // borrow the single returned descriptor. Null outputs request no extra data.
    let error = unsafe {
        GetSecurityInfo(
            handle,
            kind,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    let memory = LocalMemory(descriptor);
    let invalid = || denied("unexpected owner or access rules on private IPC object");
    // SAFETY: The descriptor was returned by GetSecurityInfo and is owned by memory.
    if owner.is_null() || dacl.is_null() || unsafe { IsValidSecurityDescriptor(memory.0) } == 0 {
        return Err(invalid());
    }
    let mut control = 0;
    let mut revision = 0;
    // SAFETY: All inputs borrow the validated descriptor. Both outputs are initialized locals.
    checked(unsafe { GetSecurityDescriptorControl(memory.0, &mut control, &mut revision) })?;
    if matches!(object, Object::Directory(_)) && control & SE_DACL_PROTECTED == 0 {
        return Err(denied("state directory requires a protected DACL"));
    }
    // SAFETY: Owner and DACL are non-null validated components of the live descriptor.
    if unsafe { (*dacl).AceCount } != 1 {
        return Err(denied("expected a single access grant"));
    }
    // SAFETY: The owner SID belongs to the live security descriptor.
    let owner = unsafe { sid_text(owner) }?;
    check_owner(&object, &owner, expected)?;
    let mut entry = null_mut();
    // SAFETY: This ACL contains exactly one entry, and GetAce returns a pointer into it.
    checked(unsafe { GetAce(dacl, 0, &mut entry) })?;
    // SAFETY: All ACEs begin with ACE_HEADER. Validate the type before reading its body.
    let header = unsafe { *entry.cast::<ACE_HEADER>() };
    let offset = offset_of!(ACCESS_ALLOWED_ACE, SidStart);
    // Compare the grant against the authenticated user even when the file
    // owner's SID differs in value or length.
    let user_text = wide(OsStr::new(expected))?;
    let mut user = null_mut();
    // SAFETY: The input is NUL terminated. On success the caller owns the SID
    // and LocalMemory releases it with LocalFree after the comparison.
    checked(unsafe { ConvertStringSidToSidW(user_text.as_ptr(), &mut user) })?;
    let user = LocalMemory(user);
    // SAFETY: Conversion returned a valid SID owned by user for the rest of the check.
    let length = unsafe { GetLengthSid(user.0) } as usize;
    let flags = u32::from(header.AceFlags);
    let valid_flags = match object {
        Object::Directory(_) => flags == OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
        // An ordinary file gets an effective ACE from its directory. Windows
        // may mark that ACE inherited, but it must grant only the user's SID.
        Object::File(_) => matches!(flags, 0 | INHERITED_ACE),
        Object::Pipe(_) => flags == 0,
    };
    if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE
        || !valid_flags
        || usize::from(header.AceSize) != offset + length
    {
        return Err(denied("unexpected access entry type, flags or size"));
    }
    // SAFETY: We verified the ACE type and the exact number of bytes following
    // SidStart. Compare against the validated user's SID without trusting a
    // separate length encoded by the trustee. Both slices live in memory.
    let allowed = unsafe {
        let trustee = entry.byte_add(offset).cast::<u8>();
        (*entry.cast::<ACCESS_ALLOWED_ACE>()).Mask == FILE_ALL_ACCESS
            && std::slice::from_raw_parts(user.0.cast::<u8>(), length)
                == std::slice::from_raw_parts(trustee, length)
    };
    if !allowed {
        return Err(denied("unexpected access rights or trustee"));
    }
    Ok(())
}

fn file_information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The file or directory is open and the output is a correctly sized local.
    checked(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok(info)
}

fn open_entry(path: &Path, inspect_acl: bool) -> io::Result<File> {
    // Deny rename/delete while the handle is live. Open the entry itself even
    // if it is a junction or a dangling symlink.
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if inspect_acl { READ_CONTROL } else { 0 })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

fn open_directory(path: &Path, leaf: bool) -> io::Result<File> {
    let file = open_entry(path, leaf)?;
    let info = file.metadata()?;
    if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(denied("state path contains a file or reparse point"));
    }
    Ok(file)
}

fn validate_filename(name: &str) -> io::Result<()> {
    // A single ASCII leaf excludes path prefixes, alternate data streams,
    // separators and Unicode device aliases. DOS names also apply with extensions.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if stem.is_empty()
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
        )
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a simple state file name",
        ));
    }
    Ok(())
}

/// Return the volume serial number and file index of an existing absolute
/// directory. Every component must be local and free of reparse points.
pub fn directory_identity(path: &Path) -> io::Result<[u64; 2]> {
    validate_path(path)?;
    let pinned = pin_path(path, None, crate::Access::Existing)?;
    let dir = pinned.last().ok_or_else(|| denied("missing directory"))?;
    file_identity(dir)
}

/// Identify a validated handle without reading its contents.
pub fn file_identity(file: &File) -> io::Result<[u64; 2]> {
    let info = file_information(file)?;
    Ok([
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ])
}

// Only the private state root may be created. Identity checks on workspaces
// must neither create missing directories nor require a private state DACL.
fn pin_path(
    path: &Path,
    private_sid: Option<&str>,
    access: crate::Access,
) -> io::Result<Vec<File>> {
    use crate::Access;
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(denied("state path must be on a local drive"));
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return Err(denied("network and device paths are not allowed"));
    };
    let drive_root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // SAFETY: The drive root is a NUL-terminated wide string.
    if unsafe { GetDriveTypeW(drive_root.as_ptr()) } != DRIVE_FIXED {
        return Err(denied("state path must be on a fixed local drive"));
    }
    for component in components {
        if let Component::Normal(name) = component {
            let name = name.to_string_lossy();
            if name.contains([':', '\\', '/', '\0']) || name.ends_with(['.', ' ']) {
                return Err(denied("ambiguous state directory component"));
            }
        }
    }
    let mut pinned = Vec::new();
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let leaf = dir == path;
        let handle = match (
            open_directory(dir, leaf && private_sid.is_some()),
            private_sid,
        ) {
            (Ok(_), _) if leaf && access == Access::CreateNew => {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            (Err(e), Some(sid))
                if e.kind() == io::ErrorKind::NotFound
                    && (access == Access::OpenOrCreate
                        || (leaf && access == Access::CreateNew)) =>
            {
                let wide_path = wide(dir.as_os_str())?;
                // D:P prevents inherited permissions. Only this SID can access
                // the directory. The ACE also applies to new files and children.
                let result = with_acl(&format!("O:{sid}D:P(A;OICI;FA;;;{sid})"), |attrs| {
                    // SAFETY: Both NUL-terminated path and attributes live through creation.
                    checked(unsafe { CreateDirectoryW(wide_path.as_ptr(), attrs) })
                });
                match result {
                    Ok(()) => {}
                    Err(e)
                        if access == Access::OpenOrCreate
                            && e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
                open_directory(dir, leaf)?
            }
            (result, _) => result?,
        };
        if leaf && let Some(sid) = private_sid {
            verify_access(Object::Directory(&handle), sid)?;
        }
        pinned.push(handle);
    }
    Ok(pinned)
}

/// Private local state directory with pinned, non-reparse ancestors.
#[derive(Clone, Debug)]
pub struct DataDir {
    path: PathBuf,
    sid: String,
    pipe: String,
    pinned: Arc<Vec<File>>,
}

impl DataDir {
    pub(super) fn private(path: &Path, access: crate::Access) -> io::Result<Self> {
        validate_path(path)?;
        let sid = current_sid()?;
        let pinned = pin_path(path, Some(&sid), access)?;
        let dir = pinned
            .last()
            .ok_or_else(|| denied("missing state directory"))?;
        let file = file_information(dir)?;
        // Use physical directory identity so case aliases cannot fork ownership.
        let pipe = format!(
            r"\\.\pipe\superquinch-{sid}-{:08x}-{:08x}{:08x}",
            file.dwVolumeSerialNumber, file.nFileIndexHigh, file.nFileIndexLow,
        );
        Ok(Self {
            path: path.to_owned(),
            sid,
            pipe,
            pinned: Arc::new(pinned),
        })
    }

    /// Absolute path of the validated directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Preflight an existing state file before opening the database. A missing
    /// file can be created under the private directory's inheritable DACL.
    /// The name must be a plain ASCII leaf. This check does not lock the file
    /// against a subsequent replacement by another process of the same user.
    pub fn validate_file(&self, name: &str) -> io::Result<()> {
        validate_filename(name)?;
        self.revalidate()?;
        let file = match open_entry(&self.path.join(name), true) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
        self.validate_private_file(&file)
    }

    pub(super) fn open_policy(&self, name: &str) -> io::Result<File> {
        validate_filename(name)?;
        self.revalidate()?;
        // Pinned ancestors exclude rename and reparse races. Deny writes and
        // replacement of the leaf for the duration of validation and reading.
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))?;
        self.validate_private_file(&file)?;
        Ok(file)
    }

    fn validate_private_file(&self, file: &File) -> io::Result<()> {
        let info = file.metadata()?;
        if !info.is_file()
            || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || file_information(file)?.nNumberOfLinks != 1
        {
            return Err(denied("state file must be a regular file with one link"));
        }
        verify_access(Object::File(file), &self.sid)
    }

    /// Verify owner-only access again. The held handles pin the directory
    /// and every ancestor against rename or replacement.
    pub fn revalidate(&self) -> io::Result<()> {
        let dir = self
            .pinned
            .last()
            .ok_or_else(|| denied("missing state directory"))?;
        verify_access(Object::Directory(dir), &self.sid)
    }

    fn server(&self, first: bool) -> io::Result<NamedPipeServer> {
        let sid = &self.sid;
        with_acl(&format!("O:{sid}D:P(A;;FA;;;{sid})"), |attrs| {
            let mut options = ServerOptions::new();
            options
                .first_pipe_instance(first)
                .reject_remote_clients(true);
            // SAFETY: with_acl keeps both SECURITY_ATTRIBUTES and its descriptor
            // live during this synchronous CreateNamedPipeW call.
            unsafe {
                options.create_with_security_attributes_raw(&self.pipe, from_mut(attrs).cast())
            }
        })
    }
}

/// Exclusive, local-only named pipe listener.
pub struct Listener {
    data: DataDir,
    pending: NamedPipeServer,
}

impl Listener {
    /// Reserve the first instance. Fail if a daemon or an unrelated owner already holds it.
    pub fn bind(data: &DataDir) -> io::Result<Self> {
        data.revalidate()?;
        Ok(Self {
            data: data.clone(),
            pending: data.server(true)?,
        })
    }

    /// Verify the actual client process in addition to the pipe's access check.
    pub async fn accept(&mut self) -> io::Result<Stream> {
        let result = self.pending.connect().await;
        // Allocate our next instance before relinquishing the current one.
        let connected = replace(&mut self.pending, self.data.server(false)?);
        // Losing a client during connection or token lookup must never tear
        // down the daemon or expose an unverified stream to it.
        result.map_err(|e| io::Error::new(io::ErrorKind::ConnectionAborted, e))?;
        let pid = verify_peer(&connected, true, &self.data.sid)
            .map_err(|_| denied("could not verify local peer"))?;
        Ok(Stream(Box::new(connected), pid))
    }
}

/// Connect locally, declining impersonation and checking the server's process SID.
pub async fn connect(data: &DataDir) -> io::Result<Stream> {
    data.revalidate()?;
    let mut options = ClientOptions::new();
    options.security_qos_flags(SECURITY_IDENTIFICATION);
    // A concurrent accept briefly occupies the next instance. Bound retries
    // and return other failures immediately, including missing or denied pipes.
    let mut backoff = [1, 2, 4, 8, 16, 32, 64, 128].into_iter();
    let client = loop {
        match options.open(&data.pipe) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                let Some(delay) = backoff.next() else {
                    return Err(e);
                };
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            result => break result?,
        }
    };
    // Bind trust to the connected object, independently of PID lifetime.
    verify_access(Object::Pipe(&client), &data.sid)?;
    let pid = verify_peer(&client, false, &data.sid)?;
    Ok(Stream(Box::new(client), pid))
}

trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl Duplex for NamedPipeClient {}
impl Duplex for NamedPipeServer {}

/// Authenticated, duplex byte stream for either end of a named pipe.
pub struct Stream(Box<dyn Duplex>, pub(super) u32);

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::private_parent;

    #[test]
    fn rejects_network_paths_and_ambiguous_local_components() {
        for path in [
            r"\\server\share\state",
            r"\\.\pipe\state",
            r"C:\bad:stream",
            r"C:\trailing.",
        ] {
            assert!(DataDir::open(Path::new(path)).is_err());
        }
    }

    #[test]
    fn default_administrator_ownership_never_authorizes_a_group_grant_or_directory() {
        let parent = private_parent();
        let state = DataDir::open(&parent.path().join("state")).unwrap();
        let file = state.path().join("state.sqlite3");
        std::fs::write(&file, b"private").unwrap();
        let handle = open_entry(&file, true).unwrap();
        let dir = Object::Directory(state.pinned.last().unwrap());
        let object = Object::File(&handle);

        assert!(check_owner(&dir, BUILTIN_ADMINISTRATORS, &state.sid).is_err());
        assert!(check_owner(&object, "S-1-0-0", &state.sid).is_err());
        assert_eq!(
            check_owner(&object, BUILTIN_ADMINISTRATORS, &state.sid).is_ok(),
            current_default_owner().unwrap() == BUILTIN_ADMINISTRATORS
        );
        // Even if the OS made the group the owner, the single grant is to the user.
        assert!(verify_access(Object::File(&handle), BUILTIN_ADMINISTRATORS).is_err());
        verify_access(object, &state.sid).unwrap();
    }

    #[test]
    fn state_file_inherits_owner_access_and_rejects_hard_links() {
        let parent = private_parent();
        let state = DataDir::open(&parent.path().join("state")).unwrap();
        let name = "state.sqlite3";
        let file = state.path().join(name);
        state.validate_file(name).unwrap();
        assert!(!file.exists());
        std::fs::write(&file, b"unchanged").unwrap();
        state.validate_file(name).unwrap();
        let handle = open_entry(&file, true).unwrap();
        assert!(verify_access(Object::File(&handle), "S-1-0-0").is_err());
        drop(handle);
        let alias = "state.sqlite3-wal";
        std::fs::hard_link(&file, state.path().join(alias)).unwrap();
        for child in [name, alias] {
            let error = state.validate_file(child).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
        std::fs::remove_file(state.path().join(alias)).unwrap();
        state.validate_file(name).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"unchanged");
    }

    #[test]
    fn policy_handle_excludes_writers_and_replacement_until_read_completes() {
        let parent = private_parent();
        let state = DataDir::open(&parent.path().join("state")).unwrap();
        let name = "providers.json";
        let path = state.path().join(name);
        std::fs::write(&path, b"approved").unwrap();
        let policy = state.open_policy(name).unwrap();
        assert!(std::fs::write(&path, b"replacement").is_err());
        assert!(std::fs::rename(&path, state.path().join("moved")).is_err());
        drop(policy);
        assert_eq!(state.read_policy(name).unwrap(), b"approved");
    }

    #[test]
    fn state_file_rejects_an_extra_access_grant() {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL,
        };

        let parent = private_parent();
        let state = DataDir::open(&parent.path().join("state")).unwrap();
        let name = "state.sqlite3-shm";
        let path = wide(state.path().join(name).as_os_str()).unwrap();
        let sid = &state.sid;
        let extra = if sid == "S-1-5-18" { "BA" } else { "SY" };
        with_acl(
            &format!("O:{sid}D:P(A;;FA;;;{sid})(A;;FR;;;{extra})"),
            |attrs| {
                // SAFETY: The NUL-terminated path and ACL live through creation.
                // CREATE_NEW creates only this empty fixture in our temporary directory.
                let raw = unsafe {
                    CreateFileW(
                        path.as_ptr(),
                        FILE_READ_ATTRIBUTES,
                        0,
                        attrs,
                        CREATE_NEW,
                        FILE_ATTRIBUTE_NORMAL,
                        null_mut(),
                    )
                };
                if raw == INVALID_HANDLE_VALUE {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: CreateFileW returned a new owned handle. Close it before validation.
                drop(unsafe { File::from_raw_handle(raw) });
                Ok(())
            },
        )
        .unwrap();
        let error = state.validate_file(name).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let error = state.read_policy(name).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn state_file_rejects_directories_and_non_leaf_names() {
        let parent = private_parent();
        let state = DataDir::open(&parent.path().join("state")).unwrap();
        std::fs::create_dir(state.path().join("directory")).unwrap();
        assert!(state.validate_file("directory").is_err());
        for name in [
            "",
            ".",
            "..",
            "../state",
            r"dir\state",
            r"\state",
            "state.",
            "state ",
            "state:alternate",
            "state\0",
            "nul.sqlite3",
            "COM1",
            "LPT2.log",
        ] {
            let error = state.validate_file(name).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
        }
    }

    #[test]
    fn existing_directory_requires_owner_and_inheritable_private_acl() {
        let parent = private_parent();
        let sid = current_sid().unwrap();
        let path = parent.path().join("no-inheritance");
        let name = wide(path.as_os_str()).unwrap();
        with_acl(&format!("O:{sid}D:P(A;;FA;;;{sid})"), |attrs| {
            // SAFETY: The test path is NUL terminated and the ACL outlives this call.
            checked(unsafe { CreateDirectoryW(name.as_ptr(), attrs) })
        })
        .unwrap();
        assert!(DataDir::open(&path).is_err());
        let state = DataDir::open(&parent.path().join("ok")).unwrap();
        let file = state.pinned.last().unwrap();
        verify_access(Object::Directory(file), &sid).unwrap();
        assert!(verify_access(Object::Directory(file), "S-1-0-0").is_err());
    }

    #[tokio::test]
    async fn both_pipe_ends_reject_a_different_expected_sid() {
        let parent = private_parent();
        let state = DataDir::open(&parent.path().join("state")).unwrap();
        let server = state.server(true).unwrap();
        let client = ClientOptions::new().open(&state.pipe).unwrap();
        server.connect().await.unwrap();
        verify_access(Object::Pipe(&client), &state.sid).unwrap();
        assert!(verify_access(Object::Pipe(&client), "S-1-0-0").is_err());
        let pid = std::process::id();
        assert_eq!(verify_peer(&server, true, &state.sid).unwrap(), pid);
        assert_eq!(verify_peer(&client, false, &state.sid).unwrap(), pid);
        assert!(verify_peer(&server, true, "S-1-0-0").is_err());
        assert!(verify_peer(&client, false, "S-1-0-0").is_err());
    }
}
