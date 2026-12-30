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
            "tokio",
            "tracing",
            "tracing-subscriber",
        ],
        dev: &["tempfile"],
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
            "superquinch-mcp" => &["time"],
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
        "xtask" => ("bin", name.clone(), "main.rs"),
        _ => ("lib", name.replace('-', "_"), "lib.rs"),
    };
    let mut primary = 0;
    for target in &package.targets {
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

pub(super) fn check() -> Result<()> {
    let output = super::command(
        "cargo",
        &["metadata", "--format-version", "1", "--no-deps", "--locked"],
    )
    .output()
    .context("cannot run cargo metadata")?;
    ensure!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Metadata =
        serde_json::from_slice(&output.stdout).context("invalid Cargo metadata")?;
    let root = &metadata.workspace_root;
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
        "rustfmt.toml",
        ".gitleaks.toml",
        ".config/nextest.toml",
    ] {
        config(&root.join(file))?;
    }
    for file in ["Cargo.toml", ".cargo/config.toml"] {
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
