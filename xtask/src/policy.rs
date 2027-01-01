//! Inspect declared dependencies, including optional, target-specific and dev edges.
//! Cargo, rustc and Clippy own symbol resolution and cycle/type checks.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

struct Rule {
    name: &'static str,
    dir: &'static str,
    normal: &'static [&'static str],
    dev: &'static [&'static str],
}

const RULES: &[Rule] = &[
    Rule {
        name: "superquinch-desktop",
        dir: super::desktop::SHELL,
        normal: &[
            "tauri",
            "glib",
            "rfd",
            "open",
            "superquinch-dashboard",
            "superquinch-desktop-host",
        ],
        dev: &["serde_json", "tauri"],
    },
    Rule {
        name: "superquinch-desktop-host",
        dir: "apps/desktop-host",
        normal: &[
            "serde",
            "superquinch-client",
            "superquinch-core",
            "superquinch-daemon",
            "superquinch-ipc",
            "superquinch-protocol",
            "superquinch-supervisor",
            "tempfile",
            "tokio",
        ],
        dev: &["serde_json"],
    },
    Rule {
        name: "superquinch-tui",
        dir: "apps/tui",
        normal: &["ratatui", "superquinch-dashboard", "tokio"],
        dev: &[],
    },
    Rule {
        name: "superquinch-client",
        dir: "crates/client",
        normal: &[
            "superquinch-core",
            "windows-sys",
            "serde",
            "serde_json",
            "superquinch-ipc",
            "superquinch-protocol",
            "tokio",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-dashboard",
        dir: "crates/dashboard",
        normal: &[
            "serde",
            "serde_json",
            "superquinch-client",
            "superquinch-core",
            "superquinch-ipc",
            "superquinch-protocol",
            "tokio",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-acp",
        dir: "crates/acp",
        normal: &[
            "superquinch-core",
            "superquinch-protocol",
            "serde",
            "serde_json",
            "tokio",
            "thiserror",
        ],
        dev: &["tokio"],
    },
    Rule {
        name: "superquinch-mcp",
        dir: "crates/mcp",
        normal: &[
            "serde",
            "serde_json",
            "sha2",
            "superquinch-core",
            "superquinch-protocol",
            "superquinch-supervisor",
            "tempfile",
            "thiserror",
            "tokio",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-workspace",
        dir: "crates/workspace",
        normal: &[
            "serde",
            "serde_json",
            "sha2",
            "thiserror",
            "unicase",
            "unicode-normalization",
            "rustix",
            "uuid",
            "tempfile",
            "process-wrap",
            "tokio",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-verification",
        dir: "crates/verification",
        normal: &[
            "superquinch-core",
            "superquinch-supervisor",
            "serde",
            "serde_json",
            "sha2",
            "thiserror",
            "tokio",
        ],
        dev: &["tempfile"],
    },
    Rule {
        name: "superquinch-context",
        dir: "crates/context",
        normal: &["serde", "serde_json", "superquinch-core", "thiserror"],
        dev: &["proptest"],
    },
    Rule {
        name: "superquinch-scheduler",
        dir: "crates/scheduler",
        normal: &["serde", "superquinch-core", "thiserror"],
        dev: &["proptest", "serde_json"],
    },
    Rule {
        name: "superquinch-harness",
        dir: "crates/harness",
        normal: &["serde", "serde_json", "thiserror"],
        dev: &[],
    },
    Rule {
        name: "superquinch-codex",
        dir: "adapters/codex",
        normal: &["serde_json", "superquinch-harness"],
        dev: &[],
    },
    Rule {
        name: "superquinch-claude",
        dir: "adapters/claude",
        normal: &["serde_json", "superquinch-harness"],
        dev: &[],
    },
    Rule {
        name: "superquinch-antigravity",
        dir: "adapters/antigravity",
        normal: &["serde_json", "superquinch-harness"],
        dev: &[],
    },
    Rule {
        name: "superquinch-core",
        dir: "crates/core",
        normal: &["serde", "thiserror"],
        dev: &["proptest"],
    },
    Rule {
        name: "superquinch-orchestrator",
        dir: "crates/orchestrator",
        normal: &["superquinch-core", "serde", "thiserror", "tokio"],
        dev: &["proptest", "serde_json", "superquinch-fake"],
    },
    Rule {
        name: "superquinch-ipc",
        dir: "crates/ipc",
        normal: &["rustix", "tokio", "windows-sys"],
        dev: &["tempfile"],
    },
    Rule {
        name: "superquinch-protocol",
        dir: "crates/protocol",
        normal: &[
            "serde",
            "serde_json",
            "superquinch-core",
            "superquinch-harness",
            "superquinch-scheduler",
            "superquinch-context",
            "tokio",
            "uuid",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-storage",
        dir: "crates/storage",
        normal: &["sqlx", "thiserror"],
        dev: &["tempfile", "tokio"],
    },
    Rule {
        name: "superquinch-supervisor",
        dir: "crates/supervisor",
        normal: &[
            "process-wrap",
            "tempfile",
            "sha2",
            "rustix",
            "serde",
            "serde_json",
            "thiserror",
            "tokio",
            "windows-sys",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-daemon",
        dir: "apps/daemon",
        normal: &[
            "anyhow",
            "serde",
            "serde_json",
            "sha2",
            "superquinch-core",
            "superquinch-harness",
            "superquinch-codex",
            "superquinch-claude",
            "superquinch-antigravity",
            "superquinch-fake",
            "superquinch-ipc",
            "superquinch-orchestrator",
            "superquinch-protocol",
            "superquinch-storage",
            "superquinch-mcp",
            "superquinch-workspace",
            "superquinch-verification",
            "superquinch-scheduler",
            "superquinch-context",
            "superquinch-supervisor",
            "tempfile",
            "tokio",
            "tracing",
            "tracing-subscriber",
        ],
        dev: &[],
    },
    Rule {
        name: "superquinch-fake",
        dir: "adapters/fake",
        normal: &["superquinch-core"],
        dev: &[],
    },
    Rule {
        name: "superquinch-cli",
        dir: "apps/cli",
        normal: &[
            "anyhow",
            "clap",
            "rustix",
            "windows-sys",
            "superquinch-core",
            "superquinch-acp",
            "superquinch-client",
            "superquinch-dashboard",
            "superquinch-tui",
            "superquinch-daemon",
            "superquinch-fake",
            "superquinch-ipc",
            "superquinch-orchestrator",
            "superquinch-protocol",
            "superquinch-supervisor",
            "serde",
            "serde_json",
            "tokio",
        ],
        dev: &["tempfile"],
    },
    Rule {
        name: "xtask",
        dir: "xtask",
        normal: &[
            "anyhow",
            "clap",
            "serde",
            "serde_json",
            "sha2",
            "syn",
            "toml",
        ],
        dev: &[],
    },
];

#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    kind: Vec<String>,
    name: String,
    src_path: PathBuf,
    test: bool,
    doctest: bool,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    features: Vec<String>,
    kind: Option<String>,
    path: Option<PathBuf>,
    source: Option<String>,
}

fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.name == name)
}

fn check_edge(root: &Path, owner: &Rule, dep: &Dependency) -> Result<()> {
    // 'name' is the underlying package, even for renamed dependencies.
    let allowed = match dep.kind.as_deref() {
        None | Some("normal") => owner.normal,
        Some("dev") => owner.dev,
        Some("build") if owner.name == "superquinch-desktop" => &["tauri-build"],
        Some(other) => bail!(
            "{} has forbidden {other} dependency {}",
            owner.name,
            dep.name
        ),
    };
    ensure!(
        allowed.contains(&dep.name.as_str()),
        "{} cannot use {} as a {:?} dependency",
        owner.name,
        dep.name,
        dep.kind.as_deref().unwrap_or("normal")
    );
    if dep.name == "tokio" {
        let io: &[&str] = match owner.name {
            "superquinch-ipc" => &["io-util", "net", "time"],
            "superquinch-supervisor" | "superquinch-workspace" => &["io-util", "process", "time"],
            "superquinch-protocol" => &["io-util"],
            "superquinch-daemon" => &["io-util", "signal", "time"],
            "superquinch-acp" if dep.kind.as_deref() == Some("dev") => &["test-util"],
            "superquinch-acp" => &["io-util", "time"],
            "superquinch-cli" => &["io-util", "io-std", "time"],
            "superquinch-client" => &["io-util", "time"],
            "superquinch-desktop-host"
            | "superquinch-tui"
            | "superquinch-mcp"
            | "superquinch-dashboard" => &["time"],
            _ => &[],
        };
        for feature in &dep.features {
            ensure!(
                matches!(feature.as_str(), "macros" | "rt" | "sync")
                    || io.contains(&feature.as_str()),
                "{} cannot request tokio/{feature}",
                owner.name
            );
        }
    }
    if let Some(local) = rule(&dep.name) {
        ensure!(
            dep.path.as_deref() == Some(root.join(local.dir).as_path()) && dep.source.is_none(),
            "{} must use the workspace copy of {}",
            owner.name,
            dep.name
        );
    } else {
        ensure!(
            dep.path.is_none()
                && dep.source.as_deref()
                    == Some("registry+https://github.com/rust-lang/crates.io-index"),
            "{} must use {} from crates.io",
            owner.name,
            dep.name
        );
    }
    Ok(())
}

fn config(path: &Path) -> Result<toml::Value> {
    let text =
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("invalid TOML in {}", path.display()))
}

fn check_package(root: &Path, package: &Package) -> Result<()> {
    let name = &package.name;
    let owner = rule(name).with_context(|| format!("add an architecture rule for {name}"))?;
    let dir = root.join(owner.dir);
    ensure!(
        package.manifest_path == dir.join("Cargo.toml"),
        "{name} must live in {}",
        owner.dir
    );
    let manifest = config(&package.manifest_path)?;
    ensure!(
        manifest
            .get("lints")
            .and_then(|l| l.get("workspace"))
            .and_then(toml::Value::as_bool)
            == Some(true),
        "{name} must inherit workspace lints"
    );
    ensure!(
        manifest
            .get("package")
            .and_then(|p| p.get("autotests"))
            .and_then(toml::Value::as_bool)
            != Some(false),
        "{name} must keep automatic integration test discovery enabled"
    );
    let (kind, target_name, entry) = match name.as_str() {
        "superquinch-cli" => ("bin", "superquinch".to_owned(), "main.rs"),
        "xtask" | "superquinch-desktop" => ("bin", name.clone(), "main.rs"),
        _ => ("lib", name.replace('-', "_"), "lib.rs"),
    };
    let mut primary = 0;
    let mut builders = 0;
    for target in &package.targets {
        if name == "superquinch-desktop"
            && target.kind == ["custom-build"]
            && target.name == "build-script-build"
            && target.src_path == dir.join("build.rs")
        {
            builders += 1;
            continue;
        }
        check_test_flags(target)?;
        if target.kind == ["test"] && target.src_path.starts_with(dir.join("tests")) {
            continue;
        }
        ensure!(
            target.kind == [kind]
                && target.name == target_name
                && target.src_path == dir.join("src").join(entry),
            "unapproved target {} in {name}",
            target.name
        );
        primary += 1;
    }
    ensure!(
        builders == usize::from(name == "superquinch-desktop"),
        "unexpected build scripts for {name}"
    );
    ensure!(primary == 1, "{name} needs exactly one {kind} target");
    for dep in &package.dependencies {
        check_edge(root, owner, dep)?;
    }
    Ok(())
}

fn check_test_flags(target: &Target) -> Result<()> {
    ensure!(target.test, "{} has tests disabled", target.name);
    ensure!(
        target.kind != ["lib"] || target.doctest,
        "{} has doctests disabled",
        target.name
    );
    Ok(())
}

fn check_tree(root: &Path, dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() {
            if dir == root && (entry.file_name() == ".git" || entry.file_name() == "target") {
                continue;
            }
            if [
                "node_modules",
                "dist",
                "coverage",
                "src-tauri/target",
                "src-tauri/gen",
                "src-tauri/permissions/autogenerated",
            ]
            .iter()
            .any(|generated| path == root.join("apps/desktop").join(generated))
            {
                continue;
            }
            ensure!(
                entry.file_name() != ".cargo" || dir == root,
                "nested Cargo configuration in {}",
                dir.display()
            );
            check_tree(root, &path)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            super::source::check(root, &path)?;
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
        {
            ensure!(
                dir == root.join("crates/storage/migrations") && ty.is_file(),
                "{}: SQL belongs only in storage migrations",
                path.display()
            );
        } else if entry.file_name() == "Cargo.toml" && dir != root {
            ensure!(
                RULES.iter().any(|r| dir == root.join(r.dir)),
                "unregistered package at {}",
                dir.display()
            );
        }
    }
    Ok(())
}

fn metadata(dir: &Path) -> Result<Metadata> {
    let output = super::command(
        "cargo",
        &["metadata", "--format-version", "1", "--no-deps", "--locked"],
    )
    .current_dir(dir)
    .output()
    .context("cannot run cargo metadata")?;
    ensure!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).context("invalid Cargo metadata")
}

fn check_desktop(root: &Path) -> Result<()> {
    let shell = root.join(super::desktop::SHELL);
    let manifest = config(&shell.join("Cargo.toml"))?;
    let workspace = config(&root.join("Cargo.toml"))?;
    ensure!(
        workspace["workspace"]["lints"] == manifest["workspace"]["lints"],
        "desktop must share Rust lint policy"
    );
    for key in ["edition", "rust-version", "license", "version", "publish"] {
        ensure!(
            workspace["workspace"]["package"][key] == manifest["package"][key],
            "desktop {key} does not match workspace"
        );
    }
    let app = root.join("apps/desktop");
    let frontend: serde_json::Value = serde_json::from_slice(&fs::read(app.join("package.json"))?)?;
    ensure!(
        frontend["private"] == true
            && frontend["name"] == "superquinch-desktop"
            && frontend["version"].as_str() == manifest["package"]["version"].as_str(),
        "desktop package identity mismatch"
    );
    let exact =
        |s: &str| s.split('.').count() == 3 && s.split('.').all(|n| n.parse::<u32>().is_ok());
    ensure!(
        frontend["packageManager"]
            .as_str()
            .and_then(|s| s.strip_prefix("pnpm@"))
            .is_some_and(exact)
            && app.join("pnpm-lock.yaml").is_file(),
        "pin pnpm and commit a frozen lockfile"
    );
    for table in ["dependencies", "devDependencies"] {
        for (package, version) in frontend[table]
            .as_object()
            .context("missing frontend dependency list")?
        {
            ensure!(
                version.as_str().is_some_and(exact),
                "pin an exact frontend version for {package}"
            );
            if table == "dependencies" {
                ensure!(
                    matches!(package.as_str(), "@tauri-apps/api" | "svelte" | "marked"),
                    "unreviewed desktop runtime dependency {package}"
                );
            }
        }
    }
    for task in ["lint", "typecheck", "format", "test", "build"] {
        ensure!(
            frontend["scripts"][task]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "missing desktop {task} script"
        );
    }
    Ok(())
}

pub(super) fn check() -> Result<()> {
    let mut metadata_root = metadata(Path::new(env!("CARGO_MANIFEST_DIR")))?;
    let root = &metadata_root.workspace_root;
    let shell = metadata(&root.join(super::desktop::SHELL))?;
    ensure!(
        shell.workspace_root == root.join(super::desktop::SHELL)
            && shell.packages.len() == 1
            && shell.packages[0].name == "superquinch-desktop",
        "desktop must remain a single-package workspace"
    );
    metadata_root.packages.extend(shell.packages);
    let metadata = &metadata_root;
    check_desktop(root)?;
    let names: BTreeSet<_> = metadata.packages.iter().map(|p| p.name.as_str()).collect();
    for package in &metadata.packages {
        check_package(root, package)?;
    }
    for expected in RULES {
        ensure!(
            names.contains(expected.name),
            "missing workspace member {}",
            expected.name
        );
    }
    for file in [
        "clippy.toml",
        "deny.toml",
        "apps/desktop/src-tauri/deny.toml",
        "rustfmt.toml",
        ".gitleaks.toml",
        ".config/nextest.toml",
    ] {
        config(&root.join(file))?;
    }
    for file in [
        "Cargo.toml",
        ".cargo/config.toml",
        "apps/desktop/src-tauri/Cargo.toml",
    ] {
        let settings = config(&root.join(file))?;
        for key in ["patch", "replace", "paths", "source"] {
            ensure!(
                settings.get(key).is_none(),
                "{file} contains an unreviewed dependency override [{key}]"
            );
        }
    }
    let toolchain = config(&root.join("rust-toolchain.toml"))?;
    let channel = toolchain
        .get("toolchain")
        .and_then(|t| t.get("channel"))
        .and_then(toml::Value::as_str)
        .context("pin the Rust toolchain")?;
    ensure!(
        channel.split('.').count() == 3 && channel.split('.').all(|n| n.parse::<u32>().is_ok()),
        "pin an exact stable Rust version"
    );
    check_tree(root, root)?;
    super::source::migrations(root)?;
    eprintln!(
        "Architecture, targets, configuration and SQL policy passed ({} packages).",
        names.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_obeys_architecture() {
        check().unwrap();
    }

    #[test]
    fn provider_is_dev_only_in_engine_and_forbidden_in_domain() {
        let root = Path::new("workspace");
        let mut fake = Dependency {
            features: vec![],
            name: "superquinch-fake".into(),
            kind: None,
            path: Some(root.join("adapters/fake")),
            source: None,
        };
        let engine = rule("superquinch-orchestrator").unwrap();
        assert!(check_edge(root, engine, &fake).is_err());
        fake.kind = Some("dev".into());
        assert!(check_edge(root, engine, &fake).is_ok());
        assert!(check_edge(root, rule("superquinch-core").unwrap(), &fake).is_err());
        fake.path = Some(root.join("unapproved"));
        assert!(check_edge(root, engine, &fake).is_err());
    }

    #[test]
    fn denies_build_and_database_dependencies() {
        let root = Path::new("workspace");
        let mut dep = Dependency {
            features: vec![],
            name: "tokio".into(),
            kind: None,
            path: None,
            source: Some("registry+https://github.com/rust-lang/crates.io-index".into()),
        };
        let cli = rule("superquinch-cli").unwrap();
        assert!(check_edge(root, cli, &dep).is_ok());
        dep.features.push("process".into());
        assert!(check_edge(root, cli, &dep).is_err());
        assert!(check_edge(root, rule("superquinch-supervisor").unwrap(), &dep).is_ok());
        dep.features.clear();
        dep.kind = Some("build".into());
        assert!(check_edge(root, cli, &dep).is_err());
        dep.kind = None;
        dep.name = "sqlx".into();
        assert!(check_edge(root, cli, &dep).is_err());
        let shell = rule("superquinch-desktop").unwrap();
        assert!(check_edge(root, shell, &dep).is_err());
        dep.kind = Some("build".into());
        assert!(check_edge(root, shell, &dep).is_err());
        dep.name = "tauri-build".into();
        assert!(check_edge(root, shell, &dep).is_ok());
        assert!(check_edge(root, cli, &dep).is_err());
        dep.kind = None;
        dep.name = "superquinch-client".into();
        dep.path = Some(root.join("crates/client"));
        dep.source = None;
        assert!(check_edge(root, shell, &dep).is_err());
    }

    #[test]
    fn cannot_disable_library_tests_or_doctests() {
        let mut target = Target {
            kind: vec!["lib".into()],
            name: "domain".into(),
            src_path: "src/lib.rs".into(),
            test: true,
            doctest: true,
        };
        assert!(check_test_flags(&target).is_ok());
        target.doctest = false;
        assert!(check_test_flags(&target).is_err());
        target.doctest = true;
        target.test = false;
        assert!(check_test_flags(&target).is_err());
    }
}
