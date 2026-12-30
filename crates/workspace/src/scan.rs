//! Physical checkout evidence. Git's clean bit can miss ignored files, empty
//! directories, stat-cache collisions and changes hidden by index flags.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};
use rustix::process::geteuid;
use sha2::{Digest, Sha256};

use crate::{Error, claims};

pub(super) const MAX_ENTRIES: usize = 8192;
pub(super) const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_FILE: u64 = 16 * 1024 * 1024;

fn open(parent: &File, name: &std::ffi::OsStr, extra: OFlags) -> Result<File, Error> {
    // Refuse to open devices and named pipes found in the checkout.
    if !extra.contains(OFlags::DIRECTORY) {
        let info =
            statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| Error::UnsafePath)?;
        if !matches!(
            FileType::from_raw_mode(info.st_mode),
            FileType::RegularFile | FileType::Directory
        ) {
            return Err(Error::UnsafePath);
        }
    }
    let flags = OFlags::RDONLY
        | OFlags::NOFOLLOW
        | OFlags::CLOEXEC
        | OFlags::NONBLOCK
        | OFlags::NOCTTY
        | extra;
    openat(parent, name, flags, Mode::empty())
        .map(File::from)
        .map_err(|_| Error::UnsafePath)
}

fn directory(path: &Path) -> Result<File, Error> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(Error::UnsafePath);
    }
    let mut current = File::open("/").map_err(|_| Error::Io)?;
    let mut enclosed = false;
    for item in path.components() {
        match item {
            Component::RootDir => (),
            Component::Normal(name) => {
                current = open(&current, name, OFlags::DIRECTORY)?;
                let info = current.metadata().map_err(|_| Error::Io)?;
                // A sticky directory protects owned children under /tmp. Below
                // a private ancestor, group-writable children remain private.
                if (info.uid() != 0 && info.uid() != geteuid().as_raw())
                    || (!enclosed && info.mode() & 0o022 != 0 && info.mode() & 0o1000 == 0)
                {
                    return Err(Error::UnsafePath);
                }
                enclosed |= info.mode() & 0o077 == 0;
            }
            _ => return Err(Error::UnsafePath),
        }
    }
    Ok(current)
}

pub(super) fn identity(path: &Path) -> Result<[u64; 2], Error> {
    let info = directory(path)?.metadata().map_err(|_| Error::Io)?;
    if info.uid() != geteuid().as_raw() {
        return Err(Error::UnsafePath);
    }
    Ok([info.dev(), info.ino()])
}

pub(super) fn present(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => Err(Error::UnsafePath),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Error::Io),
    }
}

pub(super) fn read(path: &Path, max: u64) -> Result<Vec<u8>, Error> {
    let parent = directory(path.parent().ok_or(Error::UnsafePath)?)?;
    let file = open(
        &parent,
        path.file_name().ok_or(Error::UnsafePath)?,
        OFlags::empty(),
    )?;
    let info = file.metadata().map_err(|_| Error::Io)?;
    if !info.is_file() || info.nlink() != 1 || info.uid() != geteuid().as_raw() {
        return Err(Error::UnsafePath);
    }
    if info.len() > max {
        return Err(Error::Limit);
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() as u64 != info.len() {
        return Err(Error::IdentityChanged);
    }
    Ok(bytes)
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub(super) fingerprint: String,
    pub(super) files: BTreeMap<String, bool>,
    pub(super) empty: Vec<String>,
}

#[derive(Default)]
struct Scan {
    digest: Sha256,
    files: BTreeMap<String, bool>,
    empty: Vec<String>,
    paths: BTreeSet<String>,
    bytes: u64,
}

impl Scan {
    fn field(&mut self, bytes: &[u8]) {
        self.digest.update((bytes.len() as u64).to_le_bytes());
        self.digest.update(bytes);
    }

    fn walk(&mut self, dir: &File, prefix: &str, depth: usize) -> Result<(), Error> {
        if depth > 32 {
            return Err(Error::Limit);
        }
        let mut names = Vec::new();
        for entry in Dir::read_from(dir).map_err(|_| Error::Io)? {
            let entry = entry.map_err(|_| Error::Io)?;
            let name = entry.file_name().to_str().map_err(|_| Error::UnsafePath)?;
            if matches!(name, "." | "..") || (depth == 0 && name == ".git") {
                continue;
            }
            if self.paths.len() + names.len() >= MAX_ENTRIES {
                return Err(Error::Limit);
            }
            names.push(name.to_owned());
        }
        if names.is_empty() && depth > 0 {
            self.empty.push(prefix.to_owned());
        }
        names.sort_unstable();
        for name in names {
            let path = format!("{prefix}{name}");
            if self.paths.len() >= MAX_ENTRIES {
                return Err(Error::Limit);
            }
            if !self.paths.insert(claims::normalize(&path)?) {
                return Err(Error::Conflict);
            }
            let file = open(dir, name.as_ref(), OFlags::empty())?;
            let meta = file.metadata().map_err(|_| Error::Io)?;
            if meta.uid() != geteuid().as_raw() || meta.mode() & 0o7000 != 0 {
                return Err(Error::UnsafePath);
            }
            self.field(path.as_bytes());
            self.field(&meta.mode().to_le_bytes());
            if meta.is_dir() {
                self.walk(&file, &format!("{path}/"), depth + 1)?;
            } else if meta.is_file() && meta.nlink() == 1 {
                if meta.len() > MAX_FILE || self.bytes + meta.len() > MAX_BYTES {
                    return Err(Error::Limit);
                }
                self.bytes += meta.len();
                self.field(&meta.len().to_le_bytes());
                let mut source = file.take(meta.len() + 1);
                let mut buf = [0; 16 * 1024];
                loop {
                    let n = source.read(&mut buf).map_err(|_| Error::Io)?;
                    if n == 0 {
                        break;
                    }
                    self.digest.update(&buf[..n]);
                }
                if source.limit() != 1 {
                    return Err(Error::IdentityChanged);
                }
                self.files.insert(path, meta.mode() & 0o100 != 0);
            } else {
                return Err(Error::UnsafePath);
            }
        }
        Ok(())
    }
}

pub(super) async fn snapshot(path: &Path, admin: &Path, head: &str) -> Result<Snapshot, Error> {
    let (path, admin, head) = (path.to_owned(), admin.to_owned(), head.to_owned());
    tokio::task::spawn_blocking(move || {
        let mut scan = Scan::default();
        scan.field(b"superquinch-workspace-v1");
        for root in [&path, &admin] {
            for value in identity(root)? {
                scan.field(&value.to_le_bytes());
            }
        }
        scan.field(head.as_bytes());
        scan.field(&read(&admin.join("HEAD"), 4096)?);
        scan.field(&read(&admin.join("index"), MAX_FILE)?);
        scan.walk(&directory(&path)?, "", 0)?;
        let mut fingerprint = String::with_capacity(64);
        for byte in scan.digest.finalize() {
            write!(&mut fingerprint, "{byte:02x}").map_err(|_| Error::Io)?;
        }
        Ok(Snapshot {
            fingerprint,
            files: scan.files,
            empty: scan.empty,
        })
    })
    .await
    .map_err(|_| Error::Io)?
}
