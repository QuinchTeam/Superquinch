//! Local commands only. No generic RPC, filesystem, browser or shell access.
//! Keep the chooser, trust prompt and provider login outside the transcript.
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
use superquinch_desktop_host::{
    ChatScope, Choice, ClaudeIntent, ClaudeSettings, Configured, Connected, Host, Inventory,
    LoginPrompt, Preview, Proposal,
};
use tauri::State;

#[tauri::command]
pub(super) async fn service_start(host: State<'_, Host>) -> Result<u32, String> {
    host.start().await
}

#[tauri::command]
pub(super) async fn service_stop(
    host: State<'_, Host>,
    pid: u32,
    cursor: u64,
) -> Result<bool, String> {
    if !confirm("Stop the local service?", format!("Stop the idle service (PID {pid}) for all local clients? Saved sessions and history remain on this device. Closing the window alone keeps the service running.")).await {
        return Ok(false);
    }
    host.stop_idle(pid, cursor).await.map(|()| true)
}

#[tauri::command]
pub(super) async fn service_upgrade(host: State<'_, Host>, pid: u32) -> Result<u32, String> {
    let details = format!(
        "Replace the older service (PID {pid}) with this desktop version?\n\nKeep all other clients idle. A final status check cannot prevent new work arriving during shutdown. Already scheduled work could resume. Your existing profiles and history stay in the same store. Older versions may not read new data."
    );
    if !confirm("Restart the local service?", details).await {
        return Err("Service restart cancelled.".into());
    }
    host.upgrade(pid).await
}

#[tauri::command]
pub(super) async fn desktop_appearance(
    host: State<'_, Host>,
    theme: Option<String>,
) -> Result<&'static str, String> {
    host.appearance(theme)
}

#[tauri::command]
pub(super) async fn harness_scan() -> Result<Inventory, String> {
    tauri::async_runtime::spawn_blocking(superquinch_desktop_host::scan_path)
        .await
        .map_err(|_| "Could not check local installations.".into())
}

#[tauri::command]
pub(super) async fn harness_configured(host: State<'_, Host>) -> Result<Vec<Configured>, String> {
    host.configured().await
}

#[tauri::command]
pub(super) async fn harness_models(
    host: State<'_, Host>,
    profile: String,
    provider: superquinch_desktop_host::Harness,
) -> Result<Option<Vec<superquinch_desktop_host::ModelChoice>>, String> {
    let notice = "Superquinch will open an empty session in the account's starting folder and \
                  request its closure. Antigravity may retain the session in history. No prompt \
                  or project files are sent by Superquinch.";
    if provider == superquinch_desktop_host::Harness::Antigravity
        && !confirm("Load Antigravity models?", notice.into()).await
    {
        return Ok(None);
    }
    host.harness_models(profile, provider).await.map(Some)
}

#[tauri::command]
pub(super) async fn harness_pick() -> Result<Option<String>, String> {
    let Some(file) = AsyncFileDialog::new()
        .set_title("Choose the trusted harness executable")
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file
        .path()
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or("Select a UTF-8 path.")?;
    Ok(Some(path.to_owned()))
}

#[tauri::command]
pub(super) async fn project_pick(host: State<'_, Host>) -> Result<Option<Choice>, String> {
    let Some(file) = AsyncFileDialog::new()
        .set_title("Choose a trusted folder for this session")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    host.choose(file.path().to_owned()).await.map(Some)
}

#[tauri::command]
pub(super) async fn project_name(
    host: State<'_, Host>,
    scope: ChatScope,
) -> Result<Option<std::path::PathBuf>, String> {
    host.project_name(scope).await
}

#[tauri::command]
pub(super) async fn claude_open(
    host: State<'_, Host>,
    name: String,
    operation: ClaudeIntent,
    selection: Option<String>,
    lead: Option<String>,
    settings: Option<ClaudeSettings>,
) -> Result<Option<bool>, String> {
    let launch = host
        .prepare_claude_with_settings(name, operation, selection, lead, settings)
        .await?;
    if !confirm("Claude Code", launch.confirmation()).await {
        return Err("Claude Code action cancelled.".into());
    }
    launch.execute().await
}

#[tauri::command]
pub(super) async fn harness_review(
    host: State<'_, Host>,
    proposal: Proposal,
) -> Result<Preview, String> {
    host.review(proposal).await
}

async fn confirm(title: &str, details: String) -> bool {
    AsyncMessageDialog::new()
        .set_level(MessageLevel::Warning)
        .set_title(title)
        .set_description(details)
        .set_buttons(MessageButtons::OkCancel)
        .show()
        .await
        == MessageDialogResult::Ok
}

#[tauri::command]
pub(super) async fn harness_connect(
    host: State<'_, Host>,
    id: String,
) -> Result<Connected, String> {
    if !confirm("Trust this harness?", host.confirmation(&id)?).await {
        return Err("Connection cancelled.".into());
    }
    host.connect(&id).await
}

#[tauri::command]
pub(super) async fn harness_login(
    host: State<'_, Host>,
    id: String,
    attempt: u32,
) -> Result<(), String> {
    host.login(&id, attempt).await
}

#[tauri::command]
pub(super) async fn harness_challenge(
    host: State<'_, Host>,
    id: String,
    attempt: u32,
) -> Result<Option<LoginPrompt>, String> {
    host.challenge(&id, attempt)
}

#[tauri::command]
pub(super) async fn harness_open_device(
    host: State<'_, Host>,
    id: String,
    attempt: u32,
) -> Result<(), String> {
    const DEVICE: &str = "https://auth.openai.com/codex/device";
    if !host.challenge(&id, attempt)?.is_some_and(|challenge| {
        challenge.url.as_deref() == Some(DEVICE) && challenge.code.is_some()
    }) {
        return Err("Device code expired.".into());
    }
    // Only this literal URL can leave the app. Never append the private code.
    open::that_detached(DEVICE).map_err(|_| "Open the displayed address in your browser.".into())
}

#[tauri::command]
pub(super) async fn harness_cancel(
    host: State<'_, Host>,
    id: String,
    attempt: u32,
) -> Result<(), String> {
    host.cancel_login(&id, attempt)
}
