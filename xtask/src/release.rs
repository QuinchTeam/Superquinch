//! Only package or benchmark a binary Cargo reported for this invocation.
//! A target override must never let a stale same-version program stand in.
use std::{
    env,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::{command, desktop, require_success};

const WORKSPACE: &[&str] = &["build", "--workspace", "--all-features"];

pub(super) fn build() -> Result<()> {
    compile(command("cargo", WORKSPACE), "target", "superquinch")?;
    compile(
        desktop::cargo_command(WORKSPACE)?,
        "target/desktop",
        "superquinch-desktop",
    )
}

pub(super) fn benchmark_cli() -> Result<()> {
    compile(
        command("cargo", &["build", "--package", "superquinch-cli"]),
        "target",
        "superquinch",
    )
}

fn compile(mut cargo: Command, target_dir: &str, binary: &str) -> Result<()> {
    let target = env::current_dir()?.join(target_dir);
    let name = format!("{binary}{}", env::consts::EXE_SUFFIX);
    let expected = target.join("release").join(name);
    eprintln!(
        "> Require native release executable at {}",
        expected.display()
    );
    let output = cargo
        .args([
            "--locked",
            "--release",
            "--message-format=json-render-diagnostics",
            "--target-dir",
        ])
        .arg(target)
        .stderr(Stdio::inherit())
        .output()
        .context("cannot build release artifact")?;
    require_success("cargo build", output.status)?;
    verify(&output.stdout, binary, &expected)
}

fn verify(messages: &[u8], binary: &str, expected: &Path) -> Result<()> {
    let mut found = false;
    for line in messages.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let msg: Value = serde_json::from_slice(line).context("unexpected Cargo build output")?;
        if msg["reason"] == "compiler-artifact" && msg["target"]["name"] == binary {
            let path = msg["executable"]
                .as_str()
                .context("missing release executable")?;
            ensure!(
                !found && Path::new(path) == expected,
                "unexpected {binary} output. Use the native target without build.target overrides"
            );
            found = true;
        }
    }
    ensure!(found, "Cargo did not produce {binary} for this invocation");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accept_the_current_build_at_the_expected_path() {
        let expected = Path::new("target/release/cli");
        let report = br#"{"reason":"compiler-artifact","target":{"name":"cli"},"executable":"target/release/cli"}"#;
        assert!(verify(report, "cli", expected).is_ok());
        assert!(verify(report, "cli", Path::new("target/cross/release/cli")).is_err());
        assert!(verify(report, "desktop", expected).is_err());
        assert!(verify(b"", "cli", expected).is_err());
        assert!(verify(b"broken", "cli", expected).is_err());
        let repeated = [report.as_slice(), b"\n", report].concat();
        assert!(verify(&repeated, "cli", expected).is_err());
    }
}
