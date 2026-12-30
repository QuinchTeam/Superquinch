//! Inventory is metadata only. Do not depend on an actual installation or PATH.
use std::env::{consts::EXE_SUFFIX, join_paths};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

fn sandbox() -> TempDir {
    #[cfg(target_os = "macos")]
    let root = tempfile::tempdir_in("/private/tmp").unwrap();
    #[cfg(not(target_os = "macos"))]
    let root = tempfile::tempdir().unwrap();
    root
}

fn candidate(dir: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{name}{EXE_SUFFIX}"));
    fs::write(&path, b"#!/bin/sh\n: > launched\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    path
}

fn inventory(root: &Path, paths: &[&Path]) -> Command {
    let mut command = super::binary();
    command
        .current_dir(root)
        .env_clear()
        .env("PATH", join_paths(paths).unwrap())
        .args(["providers", "--installed"]);
    command
}

fn query(root: &Path, paths: &[&Path]) -> Value {
    let output = inventory(root, paths).arg("--json").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn reports_unverified_metadata_in_path_order_without_running_any_candidate() {
    let temp = sandbox();
    let root = temp.path();
    let first = root.join("Tools café");
    let second = root.join("Other");
    let codex = candidate(&first, "codex");
    let also_codex = candidate(&second, "codex");
    let claude = candidate(&second, "claude");
    let agy = candidate(&first, "agy");
    candidate(&second, "antigravity");
    let path = [first.as_path(), second.as_path(), first.as_path()];
    assert_eq!(
        query(root, &path),
        json!({
            "checked_directories":2, "skipped_entries":1, "truncated":false,
            "providers":[
                {"provider":"codex","candidates":[
                    {"path":codex, "kind":"file"}, {"path":also_codex, "kind":"file"}
                ]},
                {"provider":"claude","candidates":[{"path":claude,"kind":"file"}]},
                {"provider":"antigravity","candidates":[{"path":agy,"kind":"file"}]}
            ]
        })
    );
    let output = inventory(root, &path).output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("unverified"));
    assert!(text.contains(agy.to_str().unwrap()));
    assert!(!root.join("launched").exists());
    assert!(!first.join("launched").exists());
    assert!(!second.join("launched").exists());
}

#[test]
fn skips_ambiguous_and_project_directories_without_echoing_names() {
    let temp = sandbox();
    let root = temp.path();
    let project = root.join("project");
    let in_project = project.join("bin");
    let secret = root.join("password=never-show");
    let bidi = root.join("spoof\u{202e}");
    let missing = root.join("missing");
    let bins = root.join("bins");
    for dir in [root, &in_project, &secret, &bidi] {
        candidate(dir, "claude");
    }
    fs::write(project.join(".git"), b"gitdir: not consulted").unwrap();
    fs::create_dir_all(bins.join(format!("agy{EXE_SUFFIX}"))).unwrap();
    fs::write(bins.join("codex.cmd"), b"@echo off").unwrap();
    fs::write(bins.join("claude.ps1"), b"").unwrap();
    candidate(&bins, "antigravity");
    #[cfg(unix)]
    fs::write(bins.join("codex"), b"not executable").unwrap();

    let traversal = project.join("..");
    let paths = [
        Path::new(""),
        Path::new("."),
        Path::new("project/bin"),
        &traversal,
        &in_project,
        &secret,
        &bidi,
        &missing,
        &bins,
    ];
    let result = query(root, &paths);
    assert_eq!(result["checked_directories"], 1);
    assert_eq!(result["skipped_entries"], paths.len() - 1);
    assert!(
        result["providers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["candidates"] == json!([]))
    );
    assert!(!missing.exists());
    let plain = inventory(root, &paths).output().unwrap();
    let text = String::from_utf8(plain.stdout).unwrap();
    assert!(text.contains("no candidate"));
    for forbidden in ["never-show", "spoof", "project"] {
        assert!(!text.contains(forbidden) && !result.to_string().contains(forbidden));
    }
}

#[cfg(unix)]
#[test]
fn reports_leaf_links_without_resolving_targets_and_skips_invalid_paths() {
    use std::ffi::OsStr;
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    let temp = sandbox();
    let root = temp.path();
    let bins = root.join("bin");
    let alias = root.join("alias");
    let raw = root.join(OsStr::from_bytes(b"invalid-\xff"));
    let control = root.join("control-\x1b");
    // APFS rejects the byte sequence at mkdir. Exercise it in PATH on
    // every Unix platform, and put a real candidate there on Linux.
    #[cfg(target_os = "linux")]
    candidate(&raw, "claude");
    candidate(&control, "claude");
    fs::create_dir(&bins).unwrap();
    symlink(&bins, &alias).unwrap();
    let link = bins.join("codex");
    symlink(root.join("absent"), &link).unwrap();
    let result = query(root, &[&alias, &raw, &control, &bins]);
    assert_eq!(result["checked_directories"], 1);
    assert_eq!(result["skipped_entries"], 3);
    assert_eq!(
        result["providers"][0]["candidates"],
        json!([{"path":link,"kind":"link"}])
    );
    assert!(!result.to_string().contains("absent"));
}

#[test]
fn bounds_results_and_path_entries_and_reports_truncation() {
    let temp = sandbox();
    let root = temp.path();
    let dirs: Vec<_> = (0..10).map(|n| root.join(n.to_string())).collect();
    for dir in &dirs {
        candidate(dir, "agy");
    }
    let paths: Vec<_> = dirs.iter().map(PathBuf::as_path).collect();
    let result = query(root, &paths);
    assert_eq!(
        result["providers"][2]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert_eq!(result["truncated"], true);
    let mut paths = vec![Path::new("."); 256];
    paths.push(&dirs[0]);
    let result = query(root, &paths);
    assert_eq!(result["skipped_entries"], 256);
    assert_eq!(result["checked_directories"], 0);
    assert_eq!(result["truncated"], true);
}

#[test]
fn unset_path_never_falls_back_to_working_directory() {
    let temp = sandbox();
    let root = temp.path();
    candidate(root, "codex");
    let output = inventory(root, &[])
        .env_remove("PATH")
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["checked_directories"], 0);
    assert_eq!(result["skipped_entries"], 0);
    assert_eq!(result["truncated"], false);
    assert_eq!(result["providers"][0]["candidates"], json!([]));
}

#[test]
fn does_not_accept_daemon_state_or_retry_keys() {
    for args in [
        ["--data-dir", "somewhere"],
        ["--key", "b747265d-a4a7-4c29-9942-655b9892b8d5"],
    ] {
        let output = super::run(&["providers", "--installed", "--json", args[0], args[1]]);
        assert!(!output.status.success());
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("does not use")
        );
    }
}
