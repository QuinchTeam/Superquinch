#![forbid(unsafe_code)]

fn main() -> tauri_build::Result<()> {
    // Explicitly opt application commands into Tauri's capability checks.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "dashboard_read",
        "dashboard_act",
        "dashboard_diff",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
}
