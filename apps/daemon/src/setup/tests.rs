use std::{
    fs,
    path::{Path, PathBuf},
};

use superquinch_core::ProfileId;
use superquinch_ipc::DataDir;
use superquinch_protocol::Harness;
use tempfile::TempDir;

use super::{configured, review};

#[cfg(unix)]
mod accounts;
#[cfg(unix)]
mod login;
#[cfg(unix)]
mod models;

struct Fixture {
    root: TempDir,
    data: DataDir,
    workspace: PathBuf,
}

impl Fixture {
    #[cfg(unix)]
    async fn supervised() -> (Self, tokio::sync::SemaphorePermit<'static>) {
        // Cargo can run all fixture tests in a single process. Leave room for
        // other daemon tests under the supervisor's shared eight-worker cap.
        static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
        let slot = SLOTS.acquire().await.unwrap();
        (Self::new(), slot)
    }

    fn new() -> Self {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let root = builder
            .prefix("sq-setup-")
            .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
            .unwrap();
        let data = DataDir::create_new(&root.path().join("state")).unwrap();
        let workspace = root.path().join("project");
        fs::create_dir(&workspace).unwrap();
        Self {
            root,
            data,
            workspace,
        }
    }

    fn review(&self, binary: &Path) -> Result<super::Review, superquinch_protocol::Fault> {
        review(
            self.data.path(),
            ProfileId::new("work").unwrap(),
            Harness::Codex,
            binary.to_owned(),
            self.workspace.clone(),
            None,
            None,
        )
    }

    #[cfg(unix)]
    fn script(&self, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let binary = self.root.path().join(name);
        fs::write(&binary, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        binary
    }
}

#[test]
fn unsafe_policy_is_never_replaced_or_exposed() {
    let f = Fixture::new();
    assert!(configured(f.data.path()).unwrap().is_empty());
    let path = f.data.path().join("providers.json");
    let content = br#"{"profiles":[],"extra":"private"}"#;
    fs::write(&path, content).unwrap();
    assert!(configured(f.data.path()).is_err());
    assert!(f.review(&f.root.path().join("missing")).is_err());
    assert_eq!(fs::read(path).unwrap(), content);
}

#[cfg(unix)]
#[tokio::test]
async fn only_confirmed_installation_is_probed_and_published() {
    let (f, _slot) = Fixture::supervised().await;
    let binary = f.script(
        "codex",
        r#"
test "$1" = "--version"
touch "$0-ran"
echo 'codex-cli 0.169.0'"#,
    );
    let proposal = f.review(&binary).unwrap();
    assert!(proposal.create_home);
    assert!(!proposal.existing);
    assert!(!proposal.home.exists());
    assert!(!f.root.path().join("codex-ran").exists());
    assert!(!f.data.path().join("providers.json").exists());
    let result = proposal.connect().await.unwrap();
    assert_eq!(result.version, "0.169.0");
    assert_eq!(result.sha256, proposal.sha256);
    assert!(f.root.path().join("codex-ran").is_file());
    DataDir::existing(&proposal.home).unwrap();
    let policy = f.data.read_policy("providers.json").unwrap();
    let rows = configured(f.data.path()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sha256.as_deref(), Some(proposal.sha256.as_str()));
    assert!(!rows[0].approvals);
    let reuse = f.review(&binary).unwrap();
    assert!(reuse.existing);
    assert!(!reuse.create_home);
    assert_eq!(reuse.home, proposal.home);
    reuse.connect().await.unwrap();
    assert_eq!(f.data.read_policy("providers.json").unwrap(), policy);
}

#[cfg(unix)]
#[tokio::test]
async fn refuse_replacements_and_conflicting_writers_before_probing() {
    let (f, _slot) = Fixture::supervised().await;
    let binary = f.script(
        "codex",
        r#"touch "$0-ran"
echo 'codex-cli 0.169.0'"#,
    );
    let stale = f.review(&binary).unwrap();
    fs::rename(&f.workspace, f.root.path().join("old")).unwrap();
    fs::create_dir(&f.workspace).unwrap();
    assert!(stale.connect().await.is_err());
    let stale = f.review(&binary).unwrap();
    DataDir::create_new(&stale.home).unwrap();
    assert!(stale.connect().await.is_err());
    let stale = f.review(&binary).unwrap();
    f.script(
        "codex",
        r#"touch "$0-ran"
echo 'codex-cli 0.169.0'
exit 0"#,
    );
    assert!(stale.connect().await.is_err());
    let stale = f.review(&binary).unwrap();
    let lock = f.data.open_private("providers.lock").unwrap();
    lock.try_lock().unwrap();
    assert!(stale.connect().await.is_err());
    drop(lock);
    let path = f.data.path().join("providers.json");
    private_file(&path, br#"{"profiles":[]}"#);
    assert!(stale.connect().await.is_err());
    assert_eq!(fs::read(path).unwrap(), br#"{"profiles":[]}"#);
    assert!(!f.root.path().join("codex-ran").exists());
}

#[cfg(unix)]
fn private_file(path: &Path, content: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn preserve_unrelated_entries_and_approved_unpinned_settings() {
    let (f, _slot) = Fixture::supervised().await;
    let codex = f.script("codex", "echo 'codex-cli 0.169.0'");
    let claude = f.script("claude", "echo '2.1.353 (Claude Code)'");
    let home = DataDir::create_new(&f.root.path().join("dedicated")).unwrap();
    let profile = serde_json::json!({
        "name":"work","provider":"codex","binary":codex,"home":home.path(),
        "workspace":f.workspace,"trusted":true,"approvals":true
    });
    let path = f.data.path().join("providers.json");
    private_file(
        &path,
        &serde_json::to_vec(&serde_json::json!({"profiles":[profile]})).unwrap(),
    );
    let proposal = f.review(&codex).unwrap();
    assert!(proposal.existing && proposal.approvals && !proposal.create_home);
    proposal.connect().await.unwrap();
    let approved = crate::policy::Profile::load(f.data.path(), &proposal.name)
        .unwrap()
        .binding()
        .unwrap();
    let next = review(
        f.data.path(),
        ProfileId::new("other").unwrap(),
        Harness::Claude,
        claude,
        f.workspace.clone(),
        None,
        None,
    )
    .unwrap();
    next.connect().await.unwrap();
    let policy: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut expected = profile;
    expected["sha256"] = serde_json::json!(proposal.sha256);
    assert_eq!(policy["profiles"][0], expected);
    assert_eq!(policy["profiles"][1]["name"], "other");
    assert!(
        approved
            == crate::policy::Profile::load(f.data.path(), &proposal.name)
                .unwrap()
                .binding()
                .unwrap()
    );
    assert!(f.review(&next.binary).is_err());
    f.script("codex", "echo changed");
    assert!(f.review(&codex).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn mismatched_version_or_probe_policy_change_never_publishes() {
    let (f, _slot) = Fixture::supervised().await;
    let binary = f.script("codex", "echo 'codex-cli 0.168.0'");
    let stale = f.review(&binary).unwrap();
    assert_eq!(stale.connect().await.err().unwrap().code, -32013);
    assert!(!stale.home.exists());
    assert!(configured(f.data.path()).unwrap().is_empty());
    f.script(
        "codex",
        r#"
umask 077
echo '{"profiles":[]}' > "$(dirname "$0")/state/providers.json"
echo 'codex-cli 0.169.0'"#,
    );
    let stale = f.review(&binary).unwrap();
    assert!(stale.connect().await.is_err());
    assert!(configured(f.data.path()).unwrap().is_empty());
    assert!(!stale.home.exists());
}

#[cfg(unix)]
#[test]
fn refuse_repo_links_automatic_settings_and_unsafe_home_overrides() {
    let f = Fixture::new();
    let binary = f.script("codex", "exit 1");
    let home = f.root.path().join("home");
    DataDir::create_new(&home).unwrap();
    let check = |path: &Path| {
        review(
            f.data.path(),
            ProfileId::new("work").unwrap(),
            Harness::Codex,
            binary.clone(),
            f.workspace.clone(),
            Some(path.to_owned()),
            None,
        )
    };
    assert!(check(&home).is_ok());
    assert!(check(f.data.path()).is_err());
    let ambient = f.root.path().join(".codex");
    DataDir::create_new(&ambient).unwrap();
    assert!(check(&ambient).is_err());
    assert!(check(&f.root.path().join("missing")).is_err());
    let link = f.root.path().join("link");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    assert!(check(&link).is_err());
    fs::write(home.join("config.toml"), "ignored").unwrap();
    assert!(check(&home).is_err());
    fs::create_dir(f.workspace.join(".agents")).unwrap();
    assert!(f.review(&binary).is_err());
    std::os::unix::fs::symlink(&binary, f.data.path().join("providers.json")).unwrap();
    assert!(configured(f.data.path()).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn claude_binds_only_the_selected_file_and_never_reads_it_during_setup() {
    let (f, _slot) = Fixture::supervised().await;
    let binary = f.script(
        "claude",
        r#"
test "$1" = "--version"
touch "$0-ran"
echo '2.1.353 (Claude Code)'"#,
    );
    let private = DataDir::create_new(&f.root.path().join("operator")).unwrap();
    let path = private.path().join("anthropic-api-key.txt");
    // Intentionally unusable as a credential. Only the turn launcher may
    // validate the body. Setup must never expose it to the UI or the store.
    let body = b"fixture-only\nnot-one-line\n";
    private_file(&path, body);
    let select = |provider, key| {
        review(
            f.data.path(),
            ProfileId::new("claude").unwrap(),
            provider,
            binary.clone(),
            f.workspace.clone(),
            None,
            key,
        )
    };
    assert!(select(Harness::Codex, Some(path.clone())).is_err());
    let wrong = private.path().join("unexpected");
    private_file(&wrong, body);
    assert!(select(Harness::Claude, Some(wrong)).is_err());
    let conflicting = f.data.path().join("anthropic-api-key.txt");
    private_file(&conflicting, body);
    assert!(select(Harness::Claude, Some(conflicting)).is_err());
    let stale = select(Harness::Claude, Some(path.clone())).unwrap();
    fs::rename(&path, private.path().join("old")).unwrap();
    private_file(&path, body);
    assert!(stale.connect().await.is_err());
    assert!(!f.root.path().join("claude-ran").exists());
    let proposal = select(Harness::Claude, Some(path.clone())).unwrap();
    assert!(
        !serde_json::to_string(&proposal)
            .unwrap()
            .contains("fixture-only")
    );
    proposal.connect().await.unwrap();
    assert!(f.root.path().join("claude-ran").is_file());
    assert!(crate::policy::Profile::tool_exclusions(f.data.path(), private.path()).is_err());
    assert!(crate::policy::Profile::tool_exclusions(f.data.path(), &f.workspace).is_ok());
    let saved = select(Harness::Claude, None).unwrap();
    assert_eq!(saved.claude_key_file.as_ref(), Some(&path));
    let policy = String::from_utf8(f.data.read_policy("providers.json").unwrap()).unwrap();
    assert!(!policy.contains("fixture-only"));
    let other = DataDir::create_new(&f.root.path().join("other-operator")).unwrap();
    let replacement = other.path().join("anthropic-api-key.txt");
    private_file(&replacement, body);
    assert!(select(Harness::Claude, Some(replacement)).is_err());
    let (_cancel, rx) = tokio::sync::oneshot::channel();
    assert!(proposal.login(rx, |_| panic!()).await.is_err());
}
