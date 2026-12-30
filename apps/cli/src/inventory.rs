//! CLI rendering for the shared, passive installation inventory.
use std::io::Write;

use superquinch_client::inventory::scan_path;

pub(super) fn show(mut out: impl Write, json: bool) -> anyhow::Result<()> {
    let inventory = scan_path();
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
