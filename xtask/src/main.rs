//! Shared entry point for developer and CI quality gates.
#![forbid(unsafe_code)]
mod desktop;
mod policy;
mod release;
mod source;

use std::path::Path;
use std::process::{Command, ExitStatus};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(bin_name = "cargo xtask", about = "Run repository quality gates")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Clone, Copy, Subcommand)]
enum Task {
    /// Fetch both Cargo lockfiles and install the frozen frontend graph.
    Setup,
    /// Format the entire workspace in place.
    Fmt,
    /// Check formatting and run Clippy on all targets.
    Lint,
    /// Check all targets and features with the Rust compiler.
    Typecheck,
    /// Run Nextest and then documentation tests.
    Test,
    /// Compile every production target in release mode.
    Build,
    /// Check architecture, configuration, dependency policy and secrets.
    Check,
    /// Run every deterministic local gate.
    Verify {
        /// Test the native installation in a disposable directory without creating a ZIP.
        #[arg(long, conflicts_with = "package")]
        test_install: bool,
        /// Build and exercise the native ZIP with the just-verified binaries.
        #[arg(long)]
        package: bool,
    },
    /// Query RustSec and the npm registry. Requires network access.
    Audit,
    /// Collect local coverage and show uncovered lines without imposing a percentage target.
    Coverage,
    /// Exercise a newly built CLI with a bounded, fake-only local workload.
    Benchmark,
    /// Build and rehearse the native portable package without publishing.
    Package,
    /// Check developer tool availability and versions.
    Doctor,
}

fn main() -> Result<()> {
    let task = Cli::parse().task;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("xtask must be under the workspace root")?;
    std::env::set_current_dir(root).context("cannot enter workspace root")?;
    task.run(&mut false)?;
    eprintln!("All requested checks passed.");
    Ok(())
}

impl Task {
    fn run(self, assets_built: &mut bool) -> Result<()> {
        use desktop::{both, pnpm};
        // Tauri embeds dist at compile time, including in test builds. Never
        // trust an old dist. Build once per invocation, after required checks.
        let mut assets = || -> Result<()> {
            if !*assets_built {
                pnpm(&["run", "build"])?;
                *assets_built = true;
            }
            Ok(())
        };
        match self {
            Self::Setup => {
                both(&["fetch", "--locked"])?;
                pnpm(&["install", "--frozen-lockfile", "--ignore-scripts"])
            }
            Self::Fmt => {
                both(&["fmt", "--all"])?;
                pnpm(&["run", "format"])
            }
            Self::Lint => {
                both(&["fmt", "--all", "--", "--check"])?;
                pnpm(&["run", "lint"])?;
                assets()?;
                both(&[
                    "clippy",
                    "--workspace",
                    "--locked",
                    "--all-targets",
                    "--all-features",
                    "--",
                    "-D",
                    "warnings",
                ])
            }
            Self::Typecheck => {
                // Check the domain without features unified from applications and dev tools.
                run(
                    "cargo",
                    &["check", "--locked", "--lib", "-p", "superquinch-core"],
                )?;
                pnpm(&["run", "typecheck"])?;
                assets()?;
                both(&[
                    "check",
                    "--workspace",
                    "--all-targets",
                    "--all-features",
                    "--locked",
                ])
            }
            Self::Test => {
                for script in [
                    "tools/test_benchmark.py",
                    "tools/test_notices.py",
                    "tools/registry/test_prepare.py",
                    "tools/test_distribution.py",
                    "tools/test_release.py",
                ] {
                    python(&[script])?;
                }
                pnpm(&["run", "test"])?;
                assets()?;
                both(&[
                    "nextest",
                    "run",
                    "--workspace",
                    "--all-targets",
                    "--all-features",
                    "--locked",
                ])?;
                run(
                    "cargo",
                    &["test", "--workspace", "--doc", "--all-features", "--locked"],
                )
            }
            Self::Build => {
                assets()?;
                release::build()
            }
            Self::Check => {
                policy::check()?;
                pnpm(&[
                    "install",
                    "--offline",
                    "--frozen-lockfile",
                    "--ignore-scripts",
                ])?;
                both(&[
                    "deny",
                    "--locked",
                    "--offline",
                    "check",
                    "bans",
                    "licenses",
                    "sources",
                ])?;
                run(
                    "gitleaks",
                    &[
                        "dir",
                        "--config",
                        ".gitleaks.toml",
                        "--redact",
                        "--no-banner",
                        "--ignore-gitleaks-allow",
                        ".",
                    ],
                )
            }
            Self::Verify {
                package,
                test_install,
            } => {
                for gate in [
                    Self::Check,
                    Self::Lint,
                    Self::Typecheck,
                    Self::Test,
                    Self::Build,
                ] {
                    gate.run(assets_built)?;
                }
                if package {
                    python(&["tools/package.py"])?;
                } else if test_install {
                    python(&["tools/package.py", "--test-install"])?;
                }
                Ok(())
            }
            Self::Audit => {
                let args = &["audit", "--format", "terminal", "--deny", "yanked"];
                rust_audit(command("cargo", args))?;
                rust_audit(desktop::cargo_command(args)?)?;
                pnpm(&["audit"])
            }
            Self::Coverage => run(
                "cargo",
                &[
                    "llvm-cov",
                    "--workspace",
                    "--all-features",
                    "--all-targets",
                    "--locked",
                    "--show-missing-lines",
                ],
            ),
            Self::Benchmark => {
                release::benchmark_cli()?;
                let binary = std::env::current_dir()?
                    .join("target/release")
                    .join(format!("superquinch{}", std::env::consts::EXE_SUFFIX));
                let cli = binary.to_str().context("benchmark requires a UTF-8 path")?;
                python(&["tools/benchmark.py", "--binary", cli])?;
                python(&["tools/upgrade.py", "--previous", cli, "--candidate", cli])
            }
            Self::Package => {
                Self::Build.run(assets_built)?;
                python(&["tools/package.py"])
            }
            Self::Doctor => {
                python(&["--version"])?;
                for tool in [
                    "rustc",
                    "cargo",
                    "rustfmt",
                    "cargo-clippy",
                    "cargo-nextest",
                    "cargo-deny",
                ] {
                    run(tool, &["--version"])?;
                }
                run("gitleaks", &["version"])?;
                run("node", &["--version"])?;
                pnpm(&["--version"])
            }
        }
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "Only repository tooling may launch the fixed commands above"
)]
fn command(program: &str, args: &[&str]) -> Command {
    eprintln!("> {program} {}", args.join(" "));
    let mut command = Command::new(program);
    command.args(args);
    command
}

fn require_success(program: &str, status: ExitStatus) -> Result<()> {
    ensure!(status.success(), "{program} failed ({status})");
    Ok(())
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let status = command(program, args)
        .status()
        .with_context(|| format!("cannot run {program}. See CONTRIBUTING.md for tool setup"))?;
    require_success(program, status)
}

fn rust_audit(mut audit: Command) -> Result<()> {
    let output = audit
        .env("NO_COLOR", "1")
        .stdout(std::process::Stdio::inherit())
        .output()
        .context("cannot run cargo audit. See CONTRIBUTING.md for tool setup")?;
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    eprint!("{diagnostics}");
    require_success("cargo audit", output.status)?;
    require_complete_audit(&diagnostics)
}

// cargo-audit 0.23 can exit successfully after failing a registry lookup.
// JSON mode omits the index failure warning. Keep these terminal diagnostics
// under test when updating the pin. A lock wait alone is not a failed lookup.
fn require_complete_audit(diagnostics: &str) -> Result<()> {
    ensure!(
        diagnostics.contains("Updating crates.io index")
            && diagnostics.contains("Scanning Cargo.lock")
            && !diagnostics.contains("couldn't update crates.io index")
            && !diagnostics.contains("couldn't open crates.io index")
            && !diagnostics.contains("couldn't check if the package is yanked"),
        "Incomplete cargo audit. Check registry access and the pinned cargo-audit version, then rerun cargo xtask audit"
    );
    Ok(())
}

fn python(args: &[&str]) -> Result<()> {
    // Ignore user site configuration and never leave generated bytecode.
    let mut options = vec!["-I", "-B"];
    options.extend_from_slice(args);
    run(if cfg!(windows) { "python" } else { "python3" }, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn propagates_command_failure() {
        let output = command("cargo", &["--invalid-superquinch-test-flag"])
            .output()
            .unwrap();
        assert!(require_success("cargo", output.status).is_err());
    }

    #[test]
    fn incomplete_registry_checks_fail_even_after_a_successful_exit() {
        let full = "    Updating crates.io index\n    Scanning Cargo.lock for vulnerabilities\n";
        assert!(require_complete_audit(full).is_ok());
        assert!(require_complete_audit(&format!("warning: directory is locked\n{full}")).is_ok());
        for diagnostic in [
            "error: couldn't check if the package is yanked: registry: timeout",
            "warning: couldn't update crates.io index: error",
            "warning: couldn't open crates.io index: error",
        ] {
            assert!(require_complete_audit(&format!("{full}{diagnostic}")).is_err());
        }
        assert!(require_complete_audit("    Scanning Cargo.lock").is_err());
        assert!(require_complete_audit("    Updating crates.io index").is_err());
    }

    #[test]
    fn missing_tool_fails_closed() {
        assert!(run("superquinch-deliberately-missing-tool", &[]).is_err());
    }
}
