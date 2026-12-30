//! Operator-requested hints only. Nothing here configures a profile, probes an
//! executable or supplies a path to the daemon.
use std::collections::BTreeSet;
use std::env::{self, consts::EXE_SUFFIX};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use superquinch_core::sensitive;
use superquinch_protocol::Harness;

const MAX_ENTRIES: usize = 256;
const MAX_DIRECTORY_BYTES: usize = 2048;
const MAX_CANDIDATES: usize = 8;

#[derive(Serialize)]
struct Inventory {
    checked_directories: usize,
    skipped_entries: usize,
    truncated: bool,
    providers: [Provider; Harness::ALL.len()],
}

#[derive(Serialize)]
struct Provider {
    provider: Harness,
    candidates: Vec<Candidate>,
}

#[derive(Serialize)]
struct Candidate {
    path: PathBuf,
    kind: Kind,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "snake_case")]
enum Kind {
    File,
    #[cfg(unix)]
    Link,
}

pub(super) fn show(mut out: impl Write, json: bool) -> anyhow::Result<()> {
    let path = env::var_os("PATH");
    let inventory = scan(path.iter().flat_map(env::split_paths));
    if json {
        serde_json::to_writer(&mut out, &inventory)?;
        writeln!(out)?;
        return Ok(());
    }
    writeln!(
        out,
        "{} PATH candidates (unverified, no programs launched)",
        super::BRAND
    )?;
    for entry in inventory.providers {
        let name = entry.provider.name();
        if entry.candidates.is_empty() {
            writeln!(out, "{name} · no candidate in checked directories")?;
        }
        for candidate in entry.candidates {
            writeln!(
                out,
                "{name} · {:?} · {}",
                candidate.kind,
                candidate.path.display()
            )?;
        }
    }
    writeln!(
        out,
        "Checked {} directories, skipped {} entries{}",
        inventory.checked_directories,
        inventory.skipped_entries,
        if inventory.truncated {
            " (results truncated)"
        } else {
            ""
        }
    )?;
    if inventory.skipped_entries > 0 {
        writeln!(
            out,
            "Exclusions include duplicates, Git checkouts and linked directories."
        )?;
    }
    writeln!(
        out,
        "Verify the publisher and installation before configuring a trusted profile."
    )?;
    Ok(())
}

fn scan(paths: impl Iterator<Item = PathBuf>) -> Inventory {
    let mut result = Inventory {
        checked_directories: 0,
        skipped_entries: 0,
        truncated: false,
        providers: Harness::ALL.map(|provider| Provider {
            provider,
            candidates: Vec::new(),
        }),
    };
    let mut seen = BTreeSet::new();
    for (index, path) in paths.enumerate() {
        if index == MAX_ENTRIES {
            result.truncated = true;
            break;
        }
        let Some(id) = directory(&path) else {
            result.skipped_entries += 1;
            continue;
        };
        if !seen.insert(id) {
            result.skipped_entries += 1;
            continue;
        }
        // A failed metadata request is not evidence of absence. Count this
        // directory as skipped unless every lookup had a definite result.
        let found = Harness::ALL.map(|h| lookup(&path, h));
        if found.iter().any(Result::is_err) {
            result.skipped_entries += 1;
            continue;
        }
        result.checked_directories += 1;
        for (entry, candidate) in result.providers.iter_mut().zip(found) {
            if let Ok(Some(candidate)) = candidate {
                if entry.candidates.len() == MAX_CANDIDATES {
                    result.truncated = true;
                } else {
                    entry.candidates.push(candidate);
                }
            }
        }
    }
    result
}

fn directory(path: &Path) -> Option<[u64; 2]> {
    let text = path.to_str()?;
    if text.len() > MAX_DIRECTORY_BYTES || sensitive(text) || text.chars().any(ambiguous) {
        return None;
    }
    let id = superquinch_ipc::directory_identity(path).ok()?;
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor.join(".git")) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => (),
            _ => return None,
        }
    }
    Some(id)
}

fn ambiguous(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}'
        )
}

fn lookup(directory: &Path, provider: Harness) -> io::Result<Option<Candidate>> {
    let name = match provider {
        Harness::Codex => "codex",
        Harness::Claude => "claude",
        Harness::Antigravity => "agy",
    };
    let path = directory.join(format!("{name}{EXE_SUFFIX}"));
    let info = match fs::symlink_metadata(&path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    Ok(kind(&info).map(|kind| Candidate { path, kind }))
}

#[cfg(unix)]
fn kind(info: &fs::Metadata) -> Option<Kind> {
    use std::os::unix::fs::MetadataExt;
    if info.is_symlink() {
        Some(Kind::Link)
    } else if info.is_file() && info.mode() & 0o111 != 0 {
        Some(Kind::File)
    } else {
        None
    }
}

#[cfg(windows)]
fn kind(info: &fs::Metadata) -> Option<Kind> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    (info.is_file() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        .then_some(Kind::File)
}
