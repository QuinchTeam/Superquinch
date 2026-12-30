#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::{ffi::OsString, path::PathBuf};

use superquinch_dashboard::{Action, Dashboard, Patch, Snapshot};
use tauri::{
    Builder, Runtime, State, Url, WebviewWindowBuilder,
    webview::{NewWindowResponse, PermissionResponse},
};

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

fn application<R: Runtime>(builder: Builder<R>, dashboard: Dashboard) -> Builder<R> {
    builder
        .manage(dashboard)
        .invoke_handler(tauri::generate_handler![
            dashboard_read,
            dashboard_act,
            dashboard_diff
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.len() == 1
        && args.peek().map(OsString::as_os_str) == Some(std::ffi::OsStr::new("--version"))
    {
        println!("superquinch-desktop {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let path = directory(args)?;
    application(Builder::default(), Dashboard::new(path)).run(tauri::generate_context!())?;
    Ok(())
}

#[cfg(test)]
mod tests;
