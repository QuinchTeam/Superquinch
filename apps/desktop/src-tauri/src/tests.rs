use super::{application, bundled_page, directory};
use serde_json::{Value, json};
use superquinch_dashboard::Dashboard;
use tauri::{
    Manager, Url, WebviewWindow, WebviewWindowBuilder,
    ipc::{CallbackFn, InvokeBody},
    test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
    webview::InvokeRequest,
};

const LOCAL: &str = if cfg!(windows) {
    "http://tauri.localhost/"
} else {
    "tauri://localhost/"
};

#[cfg(target_os = "linux")]
#[test]
fn linux_windows_match_the_launcher_without_claiming_a_unique_bus_name() {
    let context = super::desktop_context();
    let config = context.config();
    assert_eq!(config.identifier, "org.quinchteam.superquinch");
    assert_eq!(
        glib::program_name().as_deref(),
        Some(config.identifier.as_str())
    );
    assert!(!config.app.enable_gtk_app_id);

    let launcher = include_str!("../../linux/org.quinchteam.superquinch.desktop");
    for field in [
        "Icon=org.quinchteam.superquinch",
        "StartupWMClass=Org.quinchteam.superquinch",
    ] {
        assert!(launcher.lines().any(|line| line == field), "{field}");
    }

    let icon = context.default_window_icon().unwrap();
    assert_eq!((icon.width(), icon.height()), (256, 256));
    let (pixels, remainder) = icon.rgba().as_chunks::<4>();
    assert!(remainder.is_empty() && pixels.iter().any(|pixel| pixel[3] != 0));
}

#[test]
fn data_directory_is_one_optional_absolute_native_argument() {
    let path = std::env::current_dir().unwrap();
    assert_eq!(directory(std::iter::empty()).unwrap(), None);
    assert_eq!(
        directory(["--data-dir".into(), path.clone().into_os_string()].into_iter()).unwrap(),
        Some(path.clone())
    );
    for invalid in [
        vec!["--data-dir"],
        vec!["--data-dir", "relative"],
        vec!["--data-dir", ""],
        vec!["--url", LOCAL],
        vec!["--allow-all"],
    ] {
        assert!(directory(invalid.into_iter().map(Into::into)).is_err());
    }
    assert!(
        directory(["--data-dir".into(), path.into_os_string(), "--extra".into()].into_iter())
            .is_err()
    );
}

#[test]
fn only_the_bundled_index_can_navigate() {
    for path in ["", "index.html", "#sessions", "index.html#events"] {
        assert!(bundled_page(
            &Url::parse(&format!("{LOCAL}{path}")).unwrap()
        ));
    }
    for external in [
        "http://127.0.0.1:5173/",
        "https://tauri.localhost/",
        "http://tauri.localhost:9000/",
        "http://tauri.localhost.example/",
        "http://user@tauri.localhost/",
        "tauri://user@localhost/",
        "tauri://localhost:9000/",
        "tauri://localhost.example/",
        "data:text/plain,external",
        "file:///index.html",
        "about:blank",
    ] {
        assert!(!bundled_page(&Url::parse(external).unwrap()), "{external}");
    }
    for path in ["another.html", "index.html?url=example", "assets/app.js"] {
        assert!(!bundled_page(
            &Url::parse(&format!("{LOCAL}{path}")).unwrap()
        ));
    }
}

fn rejection(window: &WebviewWindow<MockRuntime>, url: &str, command: &str, body: Value) -> String {
    let result = get_ipc_response(
        window,
        InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: url.parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
    );
    let Err(error) = result else {
        panic!("unexpected success for {command} at {url}");
    };
    error.as_str().unwrap().to_owned()
}

fn shell() -> tauri::App<MockRuntime> {
    // Force an invalid data directory so this cannot connect to the user's daemon.
    application(mock_builder(), Some(Default::default()))
        .build(tauri::generate_context!())
        .unwrap()
}

#[test]
fn embedded_page_has_only_local_ipc_and_no_remote_asset_sources() {
    let app = shell();
    assert!(app.config().build.dev_url.is_none());
    assert!(!app.config().app.with_global_tauri);
    assert!(app.config().app.security.freeze_prototype);
    assert!(app.config().app.windows.is_empty());
    let index = app
        .asset_resolver()
        .get_for_scheme("index.html".into(), false)
        .unwrap();
    let csp = index.csp_header().unwrap();
    let directives = csp.split(';').map(str::trim).collect::<Vec<_>>();
    for policy in [
        "default-src 'none'",
        "frame-src 'none'",
        "form-action 'none'",
        "base-uri 'none'",
        "connect-src ipc: http://ipc.localhost",
    ] {
        assert!(directives.contains(&policy), "{csp}");
    }
    for directive in directives {
        if directive == "connect-src ipc: http://ipc.localhost" {
            continue;
        }
        for source in directive.split_whitespace().skip(1) {
            assert!(
                matches!(source, "'none'" | "'self'")
                    || source.starts_with("'sha")
                    || source.starts_with("'nonce-"),
                "unexpected CSP source: {source}"
            );
        }
    }
}

#[test]
fn generated_capabilities_enforce_webview_origin_and_command_before_parsing() {
    // Malformed arguments must reach typed deserialization only in the trusted view.
    let app = shell();
    let main = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let other = WebviewWindowBuilder::new(&app, "other", Default::default())
        .build()
        .unwrap();
    // A well-typed request must propagate the actual dashboard error.
    let expected = tauri::async_runtime::block_on(app.state::<Dashboard>().read(None)).unwrap_err();
    assert_eq!(
        rejection(&main, LOCAL, "dashboard_read", json!({"selected":null})),
        expected
    );
    for (command, body) in [
        ("dashboard_read", json!({"selected": 3})),
        ("dashboard_act", json!({"action": {"kind": "execute"}})),
        (
            "dashboard_act",
            json!({"action": {"kind": "arm", "session":"s", "dataDir": "other"}}),
        ),
        ("dashboard_diff", json!({"session": false, "task": "t"})),
        ("service_upgrade", json!({})),
        ("service_stop", json!({"pid":1})),
        ("chat_read", json!({"lead":false})),
        ("chat_act", json!({"action":{"kind":"execute"}})),
        ("desktop_appearance", json!({"theme":false})),
        (
            "harness_models",
            json!({"profile":false,"provider":"codex"}),
        ),
        ("harness_review", json!({"proposal":{"trusted":true}})),
        ("project_name", json!({"scope":"not a grant"})),
        (
            "claude_open",
            json!({"name":"example","operation":"execute"}),
        ),
        ("harness_connect", json!({"id":true})),
        ("harness_login", json!({"id":null})),
        ("harness_open_device", json!({"id":0})),
        ("harness_challenge", json!({})),
        ("harness_cancel", json!({})),
    ] {
        let parsed = rejection(&main, LOCAL, command, body.clone());
        assert!(parsed.contains("invalid args"), "{command}: {parsed}");
        for (view, origin) in [(&other, LOCAL), (&main, "https://example.invalid/")] {
            let blocked = rejection(view, origin, command, body.clone());
            assert!(blocked.contains("not allowed"), "{command}: {blocked}");
        }
    }
    for command in [
        "harness_scan",
        "harness_configured",
        "service_start",
        "harness_pick",
        "project_pick",
    ] {
        for (view, origin) in [(&other, LOCAL), (&main, "https://example.invalid/")] {
            let blocked = rejection(view, origin, command, json!({}));
            assert!(blocked.contains("not allowed"), "{command}: {blocked}");
        }
    }
    for command in [
        "daemon_request",
        "plugin:fs|read_file",
        "plugin:shell|execute",
        "plugin:webview|create_webview_window",
        "plugin:window|create",
        "plugin:event|listen",
        "plugin:opener|open_url",
        "plugin:app|version",
    ] {
        let blocked = rejection(&main, LOCAL, command, json!({}));
        assert!(blocked.contains("not allowed"), "{command}: {blocked}");
    }
}
