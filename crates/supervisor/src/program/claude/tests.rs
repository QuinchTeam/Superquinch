use super::*;
use crate::program::{fixture_binary, scratch};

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
            .interactive_command(home.path(), action)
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
        assert_eq!(
            env[std::ffi::OsStr::new("ANTHROPIC_CONFIG_DIR")],
            Some(profile.join(".config/anthropic").as_os_str())
        );
    }
    assert!(matches!(
        program
            .interactive_command(project.path(), ClaudeAction::SignIn)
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
        .interactive_command(&home, ClaudeAction::Resume)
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
