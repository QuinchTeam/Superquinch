#![forbid(unsafe_code)]

fn main() -> tauri_build::Result<()> {
    // Explicitly opt application commands into Tauri's capability checks.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "dashboard_read",
        "dashboard_act",
        "dashboard_diff",
        "chat_read",
        "chat_act",
        "service_start",
        "service_stop",
        "service_upgrade",
        "desktop_appearance",
        "harness_scan",
        "harness_configured",
        "harness_models",
        "harness_pick",
        "project_pick",
        "project_name",
        "claude_open",
        "harness_review",
        "harness_connect",
        "harness_login",
        "harness_challenge",
        "harness_open_device",
        "harness_cancel",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
}
