use super::*;
use crate::policy::Profile;
use crate::setup::{NativeClaude, project, review_account};

#[cfg(target_os = "linux")]
#[test]
fn review_accepts_personal_native_installs_without_changing_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let fixture = Fixture::new();
    let local = fixture.root.path().join(".local");
    let bin = local.join("bin");
    let share = local.join("share");
    let versions = share.join("claude/versions");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&versions).unwrap();
    for path in [&local, &share] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for path in [&bin, &share.join("claude"), &versions] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o775)).unwrap();
    }

    // Review inspects the installation without starting it.
    let claude = versions.join("2.1.353");
    let agy = bin.join("agy");
    for path in [&claude, &agy] {
        fs::copy("/bin/true", path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    symlink(&claude, bin.join("claude")).unwrap();
    for (provider, name, binary, target) in [
        (
            Harness::Claude,
            "claude-personal",
            bin.join("claude"),
            claude,
        ),
        (Harness::Antigravity, "google", agy.clone(), agy),
    ] {
        let review = review_account(
            fixture.data.path(),
            ProfileId::new(name).unwrap(),
            provider,
            binary,
        )
        .unwrap();
        assert_eq!(review.resolved_binary, target);
    }
    for path in [&bin, &share.join("claude"), &versions] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o775
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn review_explains_unsafe_installation_permissions_without_leaking_paths() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let bin = fixture.root.path().join("unsafe-bin");
    fs::create_dir(&bin).unwrap();
    let file = bin.join("claude");
    fs::copy("/bin/true", &file).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o777)).unwrap();
    let error = review_account(
        fixture.data.path(),
        ProfileId::new("claude-personal").unwrap(),
        Harness::Claude,
        file,
    )
    .err()
    .unwrap();
    assert_eq!(error.code, -32012);
    assert!(error.message.contains("installation folder"));
    assert!(!error.message.contains("unsafe-bin"));
}

#[tokio::test]
async fn separate_personal_and_work_sign_ins_never_enter_automated_chat() {
    let (fixture, _slot) = Fixture::supervised().await;
    let binary = fixture.script(
        "claude",
        r#"
case "$*" in
    --version) echo '2.1.353 (Claude Code)' ;;
    'auth status')
        test "$PWD" = "$HOME" && test "$HOME" = "$CLAUDE_CONFIG_DIR" || exit 2
        if test -e "$HOME/session"; then
            printf '{"loggedIn":true,"authMethod":"claude.ai","configDirectory":"%s"}' "$HOME"
        else
            printf '{"loggedIn":false,"authMethod":"none","configDirectory":"%s"}' "$HOME"
            exit 1
        fi ;;
    *) exit 2 ;;
esac"#,
    );
    let data = fixture.data.path();
    let personal = ProfileId::new("claude-personal").unwrap();
    let work = ProfileId::new("claude-work").unwrap();
    for name in [&personal, &work] {
        let review = review_account(data, name.clone(), Harness::Claude, binary.clone()).unwrap();
        review.connect().await.unwrap();
        assert!(Profile::load(data, name).is_err());
    }
    let saved = configured(data).unwrap();
    assert_eq!(saved.len(), 2);
    assert!(
        saved
            .iter()
            .all(|p| p.direct && p.claude_key_file.is_none())
    );
    assert_ne!(saved[0].home, saved[1].home);
    assert_ne!(saved[0].workspace, saved[1].workspace);
    let wire = serde_json::to_value(&saved).unwrap();
    assert!(
        wire.as_array()
            .unwrap()
            .iter()
            .all(|v| v.get("home").is_none()
                && v.get("workspace").is_none()
                && v.get("claude_key_file").is_none())
    );
    let home = &saved.iter().find(|p| p.name == personal).unwrap().home;
    fs::write(home.join("session"), []).unwrap();
    let status = |name: &ProfileId| NativeClaude::prepare(data, name, None).unwrap();
    assert!(status(&personal).check().await.unwrap());
    assert!(!status(&work).check().await.unwrap());
    let scope = project::grant(data, Some(&fixture.workspace)).unwrap();
    let isolated = project::grant(data, None).unwrap();
    assert!(project::Selection::from_chat(data, &isolated).is_err());
    let folder = project::Selection::from_chat(data, &scope).unwrap();
    let approved = NativeClaude::prepare(data, &work, Some(folder)).unwrap();
    assert_eq!(approved.folder(), Some(fixture.workspace.as_path()));
    let stale = status(&personal);
    fs::rename(home, fixture.root.path().join("moved")).unwrap();
    DataDir::create_new(home).unwrap();
    assert!(stale.check().await.is_err());
}

#[tokio::test]
async fn dropped_reviews_only_drop_their_original_empty_directories() {
    let (fixture, _slot) = Fixture::supervised().await;
    let binary = fixture.script("claude", "exit 1");
    let data = fixture.data.path();
    let proposal = review_account(
        data,
        ProfileId::new("claude").unwrap(),
        Harness::Claude,
        binary,
    )
    .unwrap();
    let (base, home) = (proposal.workspace.clone(), proposal.home.clone());
    assert!(base.exists() && home.exists());
    fs::write(home.join("keep"), []).unwrap();
    assert!(proposal.connect().await.is_err());
    drop(proposal);
    assert!(!base.exists());
    assert!(home.join("keep").exists());
    assert!(configured(data).unwrap().is_empty());
}

#[tokio::test]
async fn desktop_connection_needs_no_project_and_can_work_in_two_unrelated_folders() {
    let (fixture, _slot) = Fixture::supervised().await;
    let binary = fixture.script("codex", "echo 'codex-cli 0.169.0'");
    let data = fixture.data.path();
    // A user's own top-level settings must not be mistaken for project settings.
    fs::create_dir(fixture.root.path().join(".codex")).unwrap();
    let label = ProfileId::new("personal").unwrap();
    let proposal = review_account(data, label.clone(), Harness::Codex, binary).unwrap();
    let presentation = serde_json::to_value(&proposal).unwrap();
    for field in ["home", "workspace", "create_home", "claude_key_file"] {
        assert!(presentation.get(field).is_none(), "{field}");
    }
    proposal.connect().await.unwrap();
    let original = Profile::load(data, &label).unwrap();
    let binding = original.binding().unwrap();
    let empty = project::grant(data, None).unwrap();
    let dir = project::resolve(data, &empty).unwrap();
    let general = original.clone().in_chat(data, dir.clone()).unwrap();
    assert_eq!(general.workspace, dir);
    assert_ne!(dir, original.workspace);
    assert_ne!(dir, original.home);
    for repo in ["one", "two"] {
        let path = fixture.workspace.join(repo);
        fs::create_dir_all(path.join(".git")).unwrap();
        let grant = project::grant(data, Some(&path)).unwrap();
        let scoped = original
            .clone()
            .in_chat(data, project::resolve(data, &grant).unwrap())
            .unwrap();
        assert_eq!(scoped.workspace, path);
        assert_eq!(scoped.home, original.home);
        assert!(scoped.binding().unwrap() != binding);
        fs::create_dir(path.join(".agents")).unwrap();
        assert!(original.clone().in_chat(data, path).is_err());
    }
    assert!(
        original
            .clone()
            .in_chat(data, original.home.clone())
            .is_err()
    );
    assert!(Profile::load(data, &label).unwrap().binding().unwrap() == binding);
}
