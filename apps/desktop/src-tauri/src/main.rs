#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod connections;
use std::{ffi::OsString, path::PathBuf, process::ExitCode};
use superquinch_dashboard::{
    Action, ChatAction, ChatReceipt, Conversations, Dashboard, Patch, Snapshot,
};
use superquinch_desktop_host::Host;
use tauri::{
    Builder, Runtime, State, Url, WebviewWindowBuilder,
    webview::{NewWindowResponse, PermissionResponse},
};

#[tauri::command]
async fn chat_read(
    dashboard: State<'_, Dashboard>,
    lead: Option<String>,
    before: Option<u16>,
) -> Result<Conversations, String> {
    dashboard.desktop_conversations(lead, before).await
}

#[tauri::command]
async fn chat_act(
    dashboard: State<'_, Dashboard>,
    host: State<'_, Host>,
    action: ChatAction,
    selection: Option<String>,
) -> Result<ChatReceipt, String> {
    let scope = if matches!(action, ChatAction::Post { lead: None, .. }) {
        Some(host.chat_scope(selection).await?)
    } else if selection.is_some() {
        return Err("Choose a project only when creating a session.".into());
    } else {
        None
    };
    dashboard.desktop_action(action, scope).await
}

#[tauri::command]
async fn dashboard_read(
    dashboard: State<'_, Dashboard>,
    selected: Option<String>,
) -> Result<Snapshot, String> {
    dashboard.read(selected).await
}

#[tauri::command]
async fn dashboard_act(dashboard: State<'_, Dashboard>, action: Action) -> Result<String, String> {
    dashboard.act(action).await
}

#[tauri::command]
async fn dashboard_diff(
    dashboard: State<'_, Dashboard>,
    session: String,
    task: String,
) -> Result<Patch, String> {
    dashboard.diff(session, task).await
}

// The webview cannot choose the daemon data directory, even when reconnecting.
fn directory(mut args: impl Iterator<Item = OsString>) -> Result<Option<PathBuf>, &'static str> {
    let Some(flag) = args.next() else {
        return Ok(None);
    };
    if flag == "--data-dir"
        && let Some(path) = args.next().map(PathBuf::from)
        && path.is_absolute()
        && args.next().is_none()
    {
        return Ok(Some(path));
    }
    Err("usage: superquinch-desktop [--data-dir ABSOLUTE_PATH]")
}

fn bundled_page(url: &Url) -> bool {
    let (scheme, host) = if cfg!(windows) {
        ("http", "tauri.localhost")
    } else {
        ("tauri", "localhost")
    };
    url.scheme() == scheme
        && url.host_str() == Some(host)
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && matches!(url.path(), "" | "/" | "/index.html")
}

fn application<R: Runtime>(builder: Builder<R>, path: Option<PathBuf>) -> Builder<R> {
    builder
        .manage(Dashboard::new(path.clone()))
        .manage(Host::new(path))
        .invoke_handler(tauri::generate_handler![
            dashboard_read,
            dashboard_act,
            dashboard_diff,
            chat_read,
            chat_act,
            connections::service_start,
            connections::service_stop,
            connections::service_upgrade,
            connections::desktop_appearance,
            connections::harness_scan,
            connections::harness_configured,
            connections::harness_models,
            connections::harness_pick,
            connections::project_pick,
            connections::project_name,
            connections::claude_open,
            connections::harness_review,
            connections::harness_connect,
            connections::harness_login,
            connections::harness_challenge,
            connections::harness_open_device,
            connections::harness_cancel
        ])
        .setup(|app| {
            WebviewWindowBuilder::new(app, "main", Default::default())
                .title(option_env!("SUPERQUINCH_BRAND").unwrap_or("Superquinch"))
                .inner_size(1300.0, 840.0)
                .min_inner_size(800.0, 560.0)
                .on_navigation(bundled_page)
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_permission_request(|_, _| PermissionResponse::Deny)
                .on_download(|_, _| false)
                .incognito(true)
                .devtools(false)
                .disable_drag_drop_handler()
                .build()?;
            Ok(())
        })
}

fn desktop_context() -> tauri::Context<tauri::Wry> {
    let context = tauri::generate_context!();
    // GTK 3 derives Wayland's app_id and X11's WM_CLASS from the program name.
    // Tauri's enableGTKAppId would claim one D-Bus name across all data directories.
    #[cfg(target_os = "linux")]
    glib::set_program_name(Some(context.config().identifier.as_str()));
    context
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let raw = std::env::args_os().skip(1).collect::<Vec<_>>();
    if let Some(status) = superquinch_desktop_host::headless(&raw) {
        return Ok(status);
    }

    let mut args = raw.into_iter().peekable();
    if args.len() == 1
        && args.peek().map(OsString::as_os_str) == Some(std::ffi::OsStr::new("--version"))
    {
        println!("superquinch-desktop {}", env!("CARGO_PKG_VERSION"));
        return Ok(ExitCode::SUCCESS);
    }
    let path = directory(args)?;
    let context = desktop_context();
    application(Builder::default(), path).run(context)?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
