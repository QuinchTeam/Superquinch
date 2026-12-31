use super::*;
use crate::program::{fixture_binary, scratch};

#[test]
fn interactive_settings_accept_only_documented_choices() {
    // Tauri drops the invoking message before the terminal action completes.
    let owned: ClaudeSettings = serde_json::from_value(serde_json::json!({
        "model":"fable", "effort":"max", "subagentModel":"sonnet", "subagentEffort":"medium"
    }))
    .unwrap();
    assert_eq!(owned.model(), Some("fable"));
    assert_eq!(owned.effort(), Some("max"));
    assert_eq!(owned.subagent_model(), Some("sonnet"));
    assert_eq!(owned.subagent_effort(), Some("medium"));
    for value in [
        r#"{"model":"--print"}"#,
        r#"{"model":"opus\n--print"}"#,
        r#"{"model":""}"#,
        r#"{"effort":"maximum"}"#,
        r#"{"subagents":"allow"}"#,
        r#"{"subagentModel":"sonnet --print"}"#,
        r#"{"subagentEffort":"ultracode"}"#,
        r#"{"subagents":"off","subagentModel":"opus"}"#,
        r#"{"subagents":"off","subagentEffort":"low"}"#,
        r#"{"model":"opus","model":"haiku"}"#,
        r#"{"args":["--print"]}"#,
        r#"{"prompt":"test"}"#,
    ] {
        assert!(
            serde_json::from_str::<ClaudeSettings>(value).is_err(),
            "{value}"
        );
    }
    for value in ["{}", r#"{"model":null,"effort":null,"subagents":"auto"}"#] {
        assert_eq!(
            serde_json::from_str::<ClaudeSettings>(value).unwrap(),
            ClaudeSettings::default()
        );
    }
}

#[tokio::test]
async fn interactive_settings_bind_only_to_the_selected_new_or_resumed_session() {
    let tools = scratch().unwrap();
    let project = scratch().unwrap();
    let home = scratch().unwrap();
    let exe = fixture_binary(tools.path()).unwrap();
    let program = Program::check(&exe, project.path()).unwrap();
    let options: ClaudeSettings = serde_json::from_str(
        r#"{"model":"opus","effort":"xhigh","subagents":"auto","subagentModel":"haiku","subagentEffort":"low"}"#,
    ).unwrap();
    for action in [ClaudeAction::New, ClaudeAction::Resume] {
        let command = program
            .interactive_command(home.path(), action, options)
            .await
            .unwrap();
        let command = command.as_std();
        let mut args = vec!["--model", "opus", "--effort", "xhigh"];
        if action == ClaudeAction::Resume {
            args.push("--resume");
        }
        assert!(command.get_args().eq(args.iter().map(std::ffi::OsStr::new)));
        let env = command
            .get_envs()
            .collect::<std::collections::HashMap<_, _>>();
        for (key, value) in [
            ("CLAUDE_CODE_SUBAGENT_MODEL", "haiku"),
            ("CLAUDE_CODE_SUBAGENT_EFFORT", "low"),
        ] {
            assert_eq!(
                env[std::ffi::OsStr::new(key)],
                Some(std::ffi::OsStr::new(value))
            );
        }
        assert!(!env.contains_key(std::ffi::OsStr::new("CLAUDE_CODE_SUBAGENT_MODEL_FORCE")));
    }
    assert!(matches!(
        program
            .interactive_command(home.path(), ClaudeAction::SignIn, options)
            .await,
        Err(Error::InvalidRequest)
    ));
    let disabled = serde_json::from_str(r#"{"subagents":"off"}"#).unwrap();
    let command = program
        .interactive_command(home.path(), ClaudeAction::New, disabled)
        .await
        .unwrap();
    assert!(
        command
            .as_std()
            .get_args()
            .eq(["--disallowedTools", "Agent"])
    );
    assert!(command.as_std().get_envs().any(|(k, v)| {
        k == "CLAUDE_CODE_DISABLE_WORKFLOWS" && v == Some(std::ffi::OsStr::new("1"))
    }));
}

#[test]
fn only_an_unambiguous_local_claude_login_is_eligible() {
    let home = Path::new("profile");
    let valid = serde_json::json!({
        "loggedIn": true, "authMethod": "claude.ai", "configDirectory": home,
        "apiProvider": "firstParty", "apiKeySource": "none",
        "unknown": ["extra provider metadata"]
    });
    let report = valid.to_string();
    assert_eq!(signed_in(report.as_bytes(), Some(0), home), Ok(true));
    for (field, value) in [
        ("authMethod", "api_key"),
        ("authMethod", "api_key_helper"),
        ("authMethod", "oauth_token"),
        ("authMethod", "third_party"),
        ("authMethod", "unknown"),
        ("apiProvider", "gateway"),
        ("apiKeySource", "/login managed key"),
    ] {
        let mut wrong = valid.clone();
        wrong[field] = value.into();
        assert_eq!(
            signed_in(wrong.to_string().as_bytes(), Some(0), home),
            Ok(false)
        );
    }
    for invalid in [
        "{}".to_owned(),
        format!("{report}{report}"),
        report.replace("profile", "other"),
        report.replace("profile", "profile/"),
        report.replacen('{', r#"{"authMethod":"api_key","#, 1),
        report.replace("true", "false"),
    ] {
        assert_eq!(
            signed_in(invalid.as_bytes(), Some(0), home),
            Err(Error::InvalidResponse)
        );
    }
    assert_eq!(
        signed_in(report.as_bytes(), Some(1), home),
        Err(Error::InvalidResponse)
    );
    assert_eq!(
        signed_in(report.as_bytes(), Some(2), home),
        Err(Error::Exited(Some(2)))
    );
    assert_eq!(
        signed_in(report.as_bytes(), None, home),
        Err(Error::Exited(None))
    );
}

#[tokio::test]
async fn terminal_actions_bind_only_the_pinned_program_and_intended_directory() {
    let tools = scratch().unwrap();
    let project = scratch().unwrap();
    let home = scratch().unwrap();
    let exe = fixture_binary(tools.path()).unwrap();
    let program = Program::check(&exe, project.path()).unwrap();
    let profile = home.path().canonicalize().unwrap();
    for (action, args, cwd) in [
        (
            ClaudeAction::SignIn,
            &["auth", "login"][..],
            profile.as_path(),
        ),
        (ClaudeAction::New, &[], program.workspace()),
        (ClaudeAction::Resume, &["--resume"], program.workspace()),
    ] {
        let command = program
            .interactive_command(home.path(), action, ClaudeSettings::default())
            .await
            .unwrap();
        let command = command.as_std();
        assert_eq!(command.get_program(), program.binary());
        assert!(command.get_args().eq(args.iter().map(std::ffi::OsStr::new)));
        assert_eq!(command.get_current_dir(), Some(cwd));
        let env = command
            .get_envs()
            .collect::<std::collections::HashMap<_, _>>();
        for key in ["HOME", "CLAUDE_CONFIG_DIR"] {
            assert_eq!(env[std::ffi::OsStr::new(key)], Some(profile.as_os_str()));
        }
        for key in [
            "CLAUDE_CODE_SUBAGENT_MODEL",
            "CLAUDE_CODE_SUBAGENT_EFFORT",
            "CLAUDE_CODE_DISABLE_WORKFLOWS",
        ] {
            assert!(!env.contains_key(std::ffi::OsStr::new(key)));
        }
        assert_eq!(
            env[std::ffi::OsStr::new("ANTHROPIC_CONFIG_DIR")],
            Some(profile.join(".config/anthropic").as_os_str())
        );
    }
    assert!(matches!(
        program
            .interactive_command(
                project.path(),
                ClaudeAction::SignIn,
                ClaudeSettings::default()
            )
            .await,
        Err(Error::UntrustedPath)
    ));
    assert_eq!(
        program.claude_signed_in(tools.path()).await,
        Err(Error::UntrustedPath)
    );
    std::fs::write(&exe, b"changed").unwrap();
    assert_eq!(
        program.open_claude(home.path(), ClaudeAction::New).await,
        Err(Error::UntrustedPath)
    );
    assert_eq!(
        program.claude_signed_in(home.path()).await,
        Err(Error::UntrustedPath)
    );
}

#[cfg(unix)]
fn fixture(tools: &Path, project: &Path, body: &str) -> Program {
    use std::os::unix::fs::PermissionsExt;
    let file = tools.join("fixture program");
    std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
    Program::check(&file, project).unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn explicit_status_is_bounded_and_uses_a_separate_home_for_each_account() {
    let tools = scratch().unwrap();
    let project = scratch().unwrap();
    let personal = scratch().unwrap();
    let work = scratch().unwrap();
    let program = fixture(
        tools.path(),
        project.path(),
        r#"
test "$#" = 2 && test "$1" = auth && test "$2" = status || exit 3
test "$HOME" = "$PWD" && test "$CLAUDE_CONFIG_DIR" = "$PWD" || exit 4
test "$ANTHROPIC_CONFIG_DIR" = "$PWD/.config/anthropic" || exit 5
if read -r anything; then exit 6; fi
echo 'discard this diagnostic' >&2
if test -f "$PWD/ready"; then
    printf '{\n "loggedIn": true, "authMethod": "claude.ai", "configDirectory":"%s"\n}' "$PWD"
else
    printf '{"loggedIn":false,"authMethod":"none","configDirectory":"%s"}' "$PWD"
    exit 1
fi
"#,
    );
    std::fs::write(personal.path().join("ready"), "").unwrap();
    assert_eq!(program.claude_signed_in(personal.path()).await, Ok(true));
    assert_eq!(program.claude_signed_in(work.path()).await, Ok(false));
    let noisy = fixture(tools.path(), project.path(), "printf '%70000s' x");
    assert_eq!(
        noisy.claude_signed_in(work.path()).await,
        Err(Error::OutputLimit)
    );
    let noisy = fixture(tools.path(), project.path(), "printf '%70000s' x >&2");
    assert_eq!(
        noisy.claude_signed_in(work.path()).await,
        Err(Error::DiagnosticsLimit)
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn terminal_server_environment_and_working_directory_never_choose_the_login() {
    let tools = scratch().unwrap();
    let dir = scratch().unwrap();
    let work = dir.path().join("project $HOME ; ' quotes");
    let home = dir.path().join("profile = café");
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&home).unwrap();
    let program = fixture(
        tools.path(),
        &work,
        r#"
test "$#" = 1 && test "$1" = --resume || exit 2
test "$CLAUDE_CONFIG_DIR" = "$HOME" && test "$ANTHROPIC_CONFIG_DIR" = "$HOME/.config/anthropic" || exit 3
test -z "$ANTHROPIC_API_KEY$ANTHROPIC_AUTH_TOKEN$ANTHROPIC_BASE_URL$CLAUDE_CODE_OAUTH_TOKEN$BROWSER" || exit 4
test "$PATH" = /usr/bin:/bin || exit 5
printf '%s' "$PWD" > "$HOME/observed"
"#,
    );
    let command = program
        .interactive_command(&home, ClaudeAction::Resume, ClaudeSettings::default())
        .await
        .unwrap();
    // A local executable stands in for a terminal server. No actual display,
    // user login, provider, terminal or network access belongs in this suite.
    let mut terminal = crate::clean_command("/usr/bin/env").unwrap();
    terminal.arg("--");
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "BROWSER",
    ] {
        terminal.env(key, "synthetic");
    }
    let status = linux::wrap(command, terminal)
        .unwrap()
        .status()
        .await
        .unwrap();
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(home.join("observed")).unwrap(),
        work.to_str().unwrap()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_missing_desktop_session_cannot_claim_a_ptyxis_launch() {
    let x11 = |name: &str| (name == "DISPLAY").then(|| ":42".to_owned());
    let ptyxis = |path: &str| path == "/usr/bin/ptyxis";
    assert!(linux::select(x11, ptyxis, true).is_err());
    let options = |path: &str| ptyxis(path) || path == "/usr/bin/xterm";
    let terminal = linux::select(x11, options, true).unwrap();
    assert_eq!(terminal.as_std().get_program(), "/usr/bin/xterm");
    let terminal = linux::select(x11, options, false).unwrap();
    assert_eq!(terminal.as_std().get_program(), "/usr/bin/ptyxis");
    assert!(
        terminal
            .as_std()
            .get_envs()
            .any(|(key, value)| key == "GDK_BACKEND" && value == Some(std::ffi::OsStr::new("x11")))
    );
    let desktop = |name: &str| match name {
        "XDG_RUNTIME_DIR" => Some(format!("/run/user/{}", rustix::process::geteuid().as_raw())),
        "WAYLAND_DISPLAY" => Some("wayland-0".into()),
        _ => None,
    };
    assert!(linux::select(desktop, ptyxis, true).is_ok());
    assert!(linux::select(desktop, |p| p == "/usr/bin/xterm", false).is_err());
}
