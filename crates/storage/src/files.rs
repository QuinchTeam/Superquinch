use std::{
    fs::{self, Metadata, OpenOptions},
    io::ErrorKind,
    path::{Component, Path},
};

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

use crate::Error;

// The daemon authenticates the directory owner, ancestry and platform ACL.
// SQLite opens files by path, so an untrusted writer in that directory could
// race any pathname check. Never accept a repository-controlled directory.
pub(super) fn prepare(path: &Path) -> Result<(), Error> {
    if !check(path, true)? {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        options.mode(0o600);
        options.open(path).map_err(|_| Error::Database)?;
    }
    Ok(())
}

pub(super) fn existing(path: &Path, allow_sidecars: bool) -> Result<(), Error> {
    if !check(path, allow_sidecars)? {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

fn check(path: &Path, allow_sidecars: bool) -> Result<bool, Error> {
    if !path.is_absolute()
        || path.to_str().is_none()
        || path.components().any(|p| p == Component::ParentDir)
    {
        return Err(Error::UnsafePath);
    }
    let parent = path.parent().ok_or(Error::UnsafePath)?;
    let directory = fs::symlink_metadata(parent).map_err(|_| Error::UnsafePath)?;
    if !directory.is_dir() || is_link(&directory) {
        return Err(Error::UnsafePath);
    }
    #[cfg(unix)]
    if directory.mode() & 0o077 != 0 {
        return Err(Error::UnsafePath);
    }

    let exists = check_file(path, &directory)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if check_file(Path::new(&sidecar), &directory)? && (!exists || !allow_sidecars) {
            // Never attach a stray journal or WAL to a fresh database.
            return Err(Error::UnsafePath);
        }
    }
    Ok(exists)
}

fn check_file(path: &Path, directory: &Metadata) -> Result<bool, Error> {
    let file = match fs::symlink_metadata(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(Error::UnsafePath),
    };
    if !file.is_file() || is_link(&file) {
        return Err(Error::UnsafePath);
    }
    #[cfg(unix)]
    if file.uid() != directory.uid() || file.nlink() != 1 || file.mode() & 0o077 != 0 {
        return Err(Error::UnsafePath);
    }
    #[cfg(not(unix))]
    let _ = directory;
    Ok(true)
}

#[cfg(windows)]
fn is_link(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(metadata: &Metadata) -> bool {
    metadata.is_symlink()
}
