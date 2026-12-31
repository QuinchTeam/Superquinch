use super::scratch as tempdir;

use super::*;

const TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(unix)]
#[tokio::test]
async fn explicit_operator_file_is_bounded_and_only_for_bare_claude() {
    let temp = tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let binary = temp.path().join("fixture");
    script(
        &binary,
        r#"#!/bin/sh
test "$ANTHROPIC_API_KEY" = sk-ant-example && test -z "$CLAUDE_CODE_OAUTH_TOKEN" || exit 2
echo ok
"#,
    );
    let program = Program::check(&binary, &workspace).unwrap();
    let path = temp.path().join("anthropic-api-key.txt");
    let auth = || Authentication::ClaudeFile(File::open(&path).unwrap());
    let args = ["--print".into(), "--bare".into()];
    fs::write(&path, "sk-ant-example\r\n").unwrap();
    assert!(matches!(
        program.launch(&[], &[], auth(), TIMEOUT).await,
        Err(Error::Environment)
    ));
    program
        .launch(&args, &[], auth(), TIMEOUT)
        .await
        .unwrap()
        .finish()
        .await
        .unwrap();
    for bad in [
        "something else",
        "sk-ant-one\nsk-ant-two",
        "sk-ant-x\0",
        "",
        &"sk-ant-x".repeat(300),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(matches!(
            program.launch(&args, &[], auth(), TIMEOUT).await,
            Err(Error::Environment)
        ));
    }
}

#[test]
fn rejects_programs_in_another_checkout_or_a_protected_directory_without_git() {
    let tools = tempdir().unwrap();
    let workspace = tempdir().unwrap();
    let exe = fixture_binary(tools.path()).unwrap();
    let allowed = Program::check(&exe, workspace.path());
    assert!(allowed.is_ok());
    let blocked = [tools.path().to_owned()];
    assert!(matches!(
        Program::check_excluding(&exe, workspace.path(), &blocked),
        Err(Error::UntrustedPath)
    ));
    fs::create_dir(tools.path().join(".git")).unwrap();
    assert!(matches!(
        Program::check(&exe, workspace.path()),
        Err(Error::UntrustedPath)
    ));
}

#[test]
fn rejects_missing_or_relative_programs_and_anywhere_in_the_workspace_repository() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let workspace = root.join("work tree café");
    fs::create_dir(&workspace).unwrap();
    fs::write(root.join(".git"), "gitdir: do-not-follow").unwrap();
    let binary = root.join("trusted-name.exe");
    // A project can plant a file anywhere under the enclosing repository.
    fs::write(&binary, b"untrusted").unwrap();
    assert!(matches!(
        Program::check(&binary, &workspace),
        Err(Error::UntrustedPath)
    ));
    assert!(matches!(
        Program::check(Path::new("trusted-name.exe"), &workspace),
        Err(Error::UntrustedPath)
    ));
    assert!(matches!(
        Program::check(&binary, Path::new(".")),
        Err(Error::UntrustedPath)
    ));
    assert!(matches!(
        Program::check(&root.join("missing"), &workspace),
        Err(Error::Launch(io::ErrorKind::NotFound))
    ));
    assert!(matches!(
        Program::check(&workspace.join("../trusted-name.exe"), &workspace),
        Err(Error::UntrustedPath)
    ));
}

#[tokio::test]
async fn credential_passthrough_and_environment_have_no_generic_escape_hatch() {
    let root = tempdir().unwrap();
    let workspace = root.path().join("work");
    let home = root.path().join("profile");
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&home).unwrap();
    let exe = fixture_binary(root.path()).unwrap();
    let checked = Program::check(&exe, &workspace).unwrap();
    assert_eq!(checked.binary(), exe.canonicalize().unwrap());
    assert_eq!(checked.workspace(), workspace.canonicalize().unwrap());
    assert_eq!(
        &checked.sha256()[..],
        &Sha256::digest(fs::read(&exe).unwrap())[..]
    );
    for name in [
        "PATH",
        "LD_PRELOAD",
        "ANTHROPIC_API_KEY",
        "HTTP_PROXY",
        "NODE_OPTIONS",
    ] {
        assert!(matches!(
            checked
                .launch(&[], &[(name, &home)], Authentication::None, TIMEOUT)
                .await,
            Err(Error::Environment)
        ));
    }
    assert!(matches!(
        checked
            .launch(
                &[],
                &[("HOME", &home), ("HOME", &home)],
                Authentication::None,
                TIMEOUT
            )
            .await,
        Err(Error::Environment)
    ));
    assert!(matches!(
        checked
            .launch(&[], &[("HOME", &workspace)], Authentication::None, TIMEOUT)
            .await,
        Err(Error::UntrustedPath)
    ));
    // Invalid mode is rejected before even looking up the named variable.
    for invalid in [&[][..], &["--bare"][..], &["--print", "--", "--bare"][..]] {
        let args = invalid.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(matches!(
            checked
                .launch(&args, &[], Authentication::ClaudeEnvironment, TIMEOUT)
                .await,
            Err(Error::Environment)
        ));
    }
    for invalid in [
        vec!["bad\0argument".to_owned()],
        vec!["x".repeat(MAX_ARGUMENT_BYTES + 1)],
        vec![String::new(); 257],
    ] {
        assert!(matches!(
            checked
                .launch(&invalid, &[], Authentication::None, TIMEOUT)
                .await,
            Err(Error::InvalidRequest)
        ));
    }
    for invalid in [Duration::ZERO, Duration::MAX] {
        assert!(matches!(
            checked
                .launch(&[], &[], Authentication::None, invalid)
                .await,
            Err(Error::InvalidRequest)
        ));
    }
}

#[cfg(windows)]
#[test]
fn rejects_windows_shell_wrappers_and_windows_path_aliases() {
    let temp = tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    for name in ["shim.cmd", "shim.bat", "shim.COM", "shim"] {
        let path = temp.path().join(name);
        fs::write(&path, b"MZ").unwrap();
        assert!(matches!(
            Program::check(&path, &workspace),
            Err(Error::UntrustedPath)
        ));
    }
    for path in [
        r"\\server\share\file.exe",
        r"\\.\pipe\name.exe",
        r"C:\app.exe:stream.exe",
        r"C:\folder.\app.exe",
    ] {
        assert!(matches!(
            canonical(Path::new(path)),
            Err(Error::UntrustedPath)
        ));
    }
}

#[cfg(unix)]
fn script(file: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(file, body).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_newly_writable_files_or_ancestors_before_each_launch() {
    use std::os::unix::fs::PermissionsExt;
    let tools = tempdir().unwrap();
    let workspace = tempdir().unwrap();
    let file = tools.path().join("fixture");
    script(&file, "#!/bin/sh\nexit 0\n");
    let checked = Program::check(&file, workspace.path()).unwrap();
    for path in [file.as_path(), tools.path()] {
        for mode in [0o720, 0o702] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
            assert!(matches!(checked.probe().await, Err(Error::UntrustedPath)));
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(tools.path().join(".git"), "gitdir: ignored").unwrap();
    assert!(matches!(
        checked
            .launch(&[], &[], Authentication::None, TIMEOUT)
            .await,
        Err(Error::UntrustedPath)
    ));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn private_group_directories_only_allow_native_harnesses() {
    use std::os::unix::fs::PermissionsExt;
    let tools = tempdir().unwrap();
    let workspace = tempdir().unwrap();
    let bin = tools.path().join("bin");
    fs::create_dir(&bin).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o775)).unwrap();
    let file = bin.join("harness");
    fs::copy("/bin/true", &file).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    let check = |path: &Path, excluded: &[PathBuf]| {
        Program::check_harness(path, workspace.path(), excluded)
    };
    let checked = check(&file, &[]).unwrap();
    checked
        .launch(&[], &[], Authentication::None, TIMEOUT)
        .await
        .unwrap()
        .finish()
        .await
        .unwrap();

    assert!(Program::check(&file, workspace.path()).is_err());
    assert!(check(&file, std::slice::from_ref(&bin)).is_err());
    assert!(Program::check_harness(&file, tools.path(), &[]).is_err());
    let wrapper = bin.join("script");
    script(&wrapper, "#!/bin/sh\nexit 0\n");
    assert!(check(&wrapper, &[]).is_err());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(checked.command().await.is_err());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(checked.command().await.is_err());
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o775)).unwrap();
    fs::write(bin.join(".git"), "gitdir: ignored").unwrap();
    assert!(checked.command().await.is_err());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn every_link_and_target_needs_its_own_private_ancestor_on_recheck() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    // Keep the fixture outside a potentially owner-only TMPDIR. Never launch
    // anything from this deliberately shared hierarchy.
    let root = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let workspace = tempdir().unwrap();
    let local = root.path().join("local");
    let share = root.path().join("share");
    for dir in [&local, &share] {
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o775)).unwrap();
    }
    let file = share.join("bin/native");
    fs::copy("/bin/true", &file).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    let alias = local.join("bin/harness");
    symlink("../../share/bin/native", &alias).unwrap();
    let checked = Program::check_harness(&alias, workspace.path(), &[]).unwrap();
    for dir in [&share, &local] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o750)).unwrap();
        assert!(checked.command().await.is_err());
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        checked.command().await.unwrap();
    }
}

#[cfg(unix)]
#[test]
fn rejects_script_interpreters_and_indirect_aliases_from_other_projects() {
    use std::os::unix::fs::symlink;
    let tools = tempdir().unwrap();
    let other = tempdir().unwrap();
    let workspace = tempdir().unwrap();
    let alias = other.path().join("alias");
    symlink("/bin/sh", &alias).unwrap();
    symlink(&alias, tools.path().join("node")).unwrap();
    let wrapper = tools.path().join("wrapper");
    script(&wrapper, "#!/usr/bin/env node\nexit 1\n");
    assert!(Program::check(&wrapper, workspace.path()).is_ok());
    let blocked = [other.path().to_owned()];
    assert!(matches!(
        Program::check_excluding(&wrapper, workspace.path(), &blocked),
        Err(Error::UntrustedPath)
    ));
    fs::write(other.path().join(".git"), "gitdir: ignored").unwrap();
    for file in [&wrapper, &alias] {
        assert!(matches!(
            Program::check(file, workspace.path()),
            Err(Error::UntrustedPath)
        ));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn only_explicit_print_mode_receives_the_synthetic_api_environment() {
    const TEST: &str =
        "program::tests::only_explicit_print_mode_receives_the_synthetic_api_environment";
    const NESTED: &str = "sq-explicit-environment-fixture";
    if !std::env::args().any(|arg| arg == NESTED) {
        // Re-enter with a cleared environment and non-secret fixture values.
        // Never observe or mutate the test runner's real environment.
        let mut command = crate::executable().unwrap();
        command
            .args(["--exact", TEST, "--nocapture", "--skip", NESTED])
            .env("ANTHROPIC_API_KEY", "offline")
            .env("ANTHROPIC_BASE_URL", "discard")
            .env("CLAUDE_CODE_OAUTH_TOKEN", "discard");
        let process =
            LineProcess::spawn(command, TIMEOUT, WORKERS.try_acquire().unwrap(), None).unwrap();
        process.finish().await.unwrap();
        return;
    }
    let temp = tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let binary = temp.path().join("fixture");
    script(
        &binary,
        r#"#!/bin/sh
test -z "$CLAUDE_CODE_OAUTH_TOKEN" && test -z "$ANTHROPIC_BASE_URL" || exit 2
if test "$1" = --print; then
    test "$CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC" = 1 && test "$ANTHROPIC_API_KEY" = offline || exit 3
else
    test -z "$ANTHROPIC_API_KEY" || exit 4
fi
echo ok
"#,
    );
    let program = Program::check(&binary, &workspace).unwrap();
    assert_eq!(program.probe().await.unwrap(), "ok");
    let plain = program
        .launch(&[], &[], Authentication::None, TIMEOUT)
        .await
        .unwrap();
    plain.finish().await.unwrap();
    let args = ["--print".into(), "--bare".into()];
    let explicit = program
        .launch(&args, &[], Authentication::ClaudeEnvironment, TIMEOUT)
        .await
        .unwrap();
    explicit.finish().await.unwrap();
}

#[cfg(unix)]
#[test]
fn rejects_symlink_aliases_in_either_direction_and_unsupported_interpreters() {
    use std::os::unix::fs::symlink;
    let temp = tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    script(&workspace.join("local"), "#!/bin/sh\nexit 1\n");
    let alias = temp.path().join("alias");
    symlink(workspace.join("local"), &alias).unwrap();
    let inside = workspace.join("inside");
    symlink("/bin/sh", &inside).unwrap();
    let entering = temp.path().join("enter");
    symlink(&workspace, &entering).unwrap();
    symlink("/bin", workspace.join("leave")).unwrap();
    // Both final paths are outside the workspace. Its intermediate alias
    // still controls which installed program this command would discover.
    let crossing = entering.join("leave/sh");
    for file in [&alias, &inside, &crossing] {
        assert!(matches!(
            Program::check(file, &workspace),
            Err(Error::UntrustedPath)
        ));
    }
    let candidate = temp.path().join("tool");
    for body in [
        "#!/usr/bin/env sh\n",
        "echo missing-shebang\n",
        "#!/bin/sh -c\n",
    ] {
        script(&candidate, body);
        assert!(matches!(
            Program::check(&candidate, &workspace),
            Err(Error::UntrustedPath)
        ));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn explicit_probe_uses_scratch_home_and_rejects_extra_output_or_replacements() {
    let temp = tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let binary = temp.path().join("fixture");
    // Neither credentials nor repository PATH entries participate in a probe.
    script(&workspace.join("fixture"), "#!/bin/sh\nexit 42\n");
    script(
        &binary,
        r#"#!/bin/sh
test "$1" = --version && test "$#" = 1 || exit 2
test "$HOME" = "$PWD" && test "$CODEX_HOME" = "$HOME" || exit 3
test "$PATH" = '/usr/bin:/bin' && test -z "$ANTHROPIC_API_KEY" || exit 4
printf 'fixture 1.0'
"#,
    );
    let checked = Program::check(&binary, &workspace).unwrap();
    assert_eq!(checked.probe().await.unwrap(), "fixture 1.0");
    script(&binary, "#!/bin/sh\nprintf 'one\\ntwo\\n'\n");
    assert_eq!(checked.probe().await, Err(Error::UntrustedPath));
    let updated = Program::check(&binary, &workspace).unwrap();
    assert_ne!(checked.sha256(), updated.sha256());
    assert_eq!(updated.probe().await, Err(Error::InvalidResponse));
    script(&binary, "#!/bin/sh\nprintf 'version\\n'\nexit 17\n");
    let current = Program::check(&binary, &workspace).unwrap();
    assert_eq!(current.probe().await, Err(Error::Exited(Some(17))));
    fs::rename(&workspace, temp.path().join("old")).unwrap();
    fs::create_dir(&workspace).unwrap();
    assert!(matches!(
        current
            .launch(&[], &[], Authentication::None, TIMEOUT)
            .await,
        Err(Error::UntrustedPath)
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn pins_the_adjacent_interpreter_even_for_symlinked_launcher_scripts() {
    use std::os::unix::fs::symlink;
    let temp = tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let launcher = temp.path().join("launcher");
    let payload = temp.path().join("script");
    script(&payload, "#!/usr/bin/env node\nexit 1\n");
    symlink(&payload, &launcher).unwrap();
    assert!(Program::check(&launcher, &workspace).is_err());
    let node = temp.path().join("node");
    symlink("/bin/sh", &node).unwrap();
    let checked = Program::check(&launcher, &workspace).unwrap();
    assert_eq!(checked.binary(), payload.canonicalize().unwrap());
    fs::remove_file(&node).unwrap();
    symlink("/usr/bin/env", &node).unwrap();
    assert!(matches!(
        checked
            .launch(&[], &[], Authentication::None, TIMEOUT)
            .await,
        Err(Error::UntrustedPath)
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn browser_login_only_receives_local_display_hints() {
    let mut command = clean_command("/usr/bin/unused").unwrap();
    let dir = format!("/run/user/{}", rustix::process::geteuid().as_raw());
    login_display(&mut command, |key| {
        Some(match key {
            "DISPLAY" => ":1.0".into(),
            "WAYLAND_DISPLAY" => "wayland-0".into(),
            "XDG_RUNTIME_DIR" => dir.clone(),
            _ => panic!("unexpected environment read"),
        })
    });
    let saved = command.as_std().get_envs().collect::<Vec<_>>();
    assert_eq!(saved.len(), 3);
    for display in ["host:1", ":1:2", ":", ":.2", ":2.shell"] {
        let mut command = clean_command("/usr/bin/unused").unwrap();
        login_display(&mut command, |key| {
            Some(
                if key == "DISPLAY" {
                    display
                } else {
                    "/elsewhere"
                }
                .into(),
            )
        });
        assert_eq!(command.as_std().get_envs().count(), 0);
    }
}
