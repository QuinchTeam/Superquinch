//! The native shell has its own lockfile. Keep webview dependencies out of
//! CLI-only builds while checking both workspaces with the same gates.
use std::{path::Path, process::Command};

use anyhow::{Context, Result};

use super::{command, require_success};

pub(super) const SHELL: &str = "apps/desktop/src-tauri";

pub(super) fn pnpm(args: &[&str]) -> Result<()> {
    let program = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };
    let status = command(program, args)
        .current_dir("apps/desktop")
        .status()
        .context("cannot run pnpm. Enable Corepack and run cargo xtask setup")?;
    require_success("pnpm", status)
}

pub(super) fn cargo_command(args: &[&str]) -> Result<Command> {
    eprintln!("In {SHELL}");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("missing root")?;
    let mut process = command("cargo", args);
    process
        .current_dir(SHELL)
        .env("CARGO_TARGET_DIR", root.join("target/desktop"));
    // Optional user-owned Debian development headers on machines without
    // system development packages. Explicit SDK settings take precedence.
    #[cfg(target_os = "linux")]
    {
        let sdk = root.join("target/desktop-sdk");
        if sdk.join("lib/pkgconfig").is_dir() && std::env::var_os("PKG_CONFIG_PATH").is_none() {
            let headers = std::env::join_paths([
                sdk.join("include"),
                sdk.join(format!("include/{}-linux-gnu", std::env::consts::ARCH)),
            ])?;
            process
                .env(
                    "PKG_CONFIG_PATH",
                    std::env::join_paths([sdk.join("lib/pkgconfig"), sdk.join("share/pkgconfig")])?,
                )
                .env("LIBRARY_PATH", sdk.join("lib"))
                .env("C_INCLUDE_PATH", &headers)
                .env("CPLUS_INCLUDE_PATH", headers);
        }
    }
    Ok(process)
}

pub(super) fn cargo(args: &[&str]) -> Result<()> {
    let status = cargo_command(args)?
        .status()
        .context("cannot run native desktop gate")?;
    require_success("desktop cargo", status)
}

pub(super) fn both(args: &[&str]) -> Result<()> {
    super::run("cargo", args)?;
    cargo(args)
}
