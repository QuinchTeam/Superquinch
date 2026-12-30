#![cfg(test)]
//! A synthetic shell server with no credentials, network or real Git repository.
#![cfg(unix)]
#![forbid(unsafe_code)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde_json::json;
use superquinch_mcp::{Error, Output, Scope, Tool, invoke, schema_digest};
use superquinch_supervisor::Program;
use tempfile::TempDir;

const SERVER: &str = r#"#!/bin/sh
set -eu
test "$HOME" != "$PWD"
test -d "$HOME"
test "$APPDATA" = "$HOME"
printf 'startup\n' >> events
IFS= read -r line
case "$line" in *server/discover*) ;; *) exit 11 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"resultType":"complete","capabilities":{"tools":{}},"supportedVersions":["2026-07-28"],"ttlMs":0,"cacheScope":"private"}}'
IFS= read -r line
case "$line" in *tools/list*) ;; *) exit 12 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"resultType":"complete","tools":[{"name":"fixture","inputSchema":{"type":"object"}}]}}'
IFS= read -r line
case "$line" in *tools/call*) ;; *) exit 13 ;; esac
printf 'called\n' >> events
case "$1" in
    disconnect) exit 0 ;;
    timeout) IFS= read -r line; exit 14 ;;
    partial) printf '%s' '{"jsonrpc":"2.0","id":3'; exit 0 ;;
esac
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"resultType":"complete","content":[{"type":"text","text":"fixture success"}]}}'
if test "$1" = extra; then printf 'invalid\n'; fi
if IFS= read -r line; then printf 'extra call\n' >> events; exit 15; fi
"#;

struct Fixture {
    home: TempDir,
    checkout: TempDir,
    canonical: PathBuf,
    tool: Tool,
}

fn private() -> TempDir {
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

impl Fixture {
    fn new(mode: &str) -> Self {
        let home = private();
        let checkout = private();
        fs::write(checkout.path().join(".git"), "gitdir: fixture-only").unwrap();
        let binary = home.path().join("server");
        fs::write(&binary, SERVER).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let program = Program::check(&binary, checkout.path()).unwrap();
        let sha256 = program
            .sha256()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let tool = Tool {
            name: "sample".into(),
            principal: "profile".into(),
            workspace: "project".into(),
            server: "fixture-server".into(),
            binary,
            sha256,
            args: vec![mode.into()],
            tool: "fixture".into(),
            schema_sha256: schema_digest(&json!({"type":"object"})).unwrap(),
            timeout_ms: if mode == "timeout" { 1000 } else { 5000 },
        };
        let canonical = checkout.path().canonicalize().unwrap();
        Self {
            canonical,
            home,
            checkout,
            tool,
        }
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            principal: "profile",
            workspace: "project",
            checkout: &self.canonical,
            excluded: &[],
        }
    }

    fn stamp(&self) -> String {
        self.tool
            .authorize("profile", "project", &json!({}))
            .unwrap()
    }

    async fn run(&self) -> Result<Output, Error> {
        invoke(&self.tool, &self.stamp(), self.scope(), &json!({})).await
    }

    fn events(&self) -> String {
        fs::read_to_string(self.checkout.path().join("events")).unwrap()
    }
}

#[tokio::test]
async fn trusted_server_runs_once_and_receives_eof() {
    let fixture = Fixture::new("normal");
    let response = fixture.run().await.unwrap();
    assert_eq!(response.text, "fixture success");
    assert_eq!(fixture.events(), "startup\ncalled\n");
}

#[tokio::test]
async fn no_implicit_reconnect_after_disconnect_timeout_or_partial_reply() {
    for mode in ["disconnect", "partial", "extra", "timeout"] {
        let fixture = Fixture::new(mode);
        assert_eq!(fixture.run().await, Err(Error::Uncertain));
        assert_eq!(fixture.events(), "startup\ncalled\n");
    }
}

#[tokio::test]
async fn revoked_wrong_scope_or_changed_commands_never_launch() {
    let mut fixture = Fixture::new("normal");
    let stamp = fixture.stamp();
    let mut wrong = fixture.scope();
    wrong.principal = "alternate";
    assert_eq!(
        invoke(&fixture.tool, &stamp, wrong, &json!({})).await,
        Err(Error::Policy)
    );
    assert_eq!(
        invoke(
            &fixture.tool,
            &stamp,
            fixture.scope(),
            &json!({"foo":"bar"})
        )
        .await,
        Err(Error::Policy)
    );
    let protected = [fixture.home.path().to_owned()];
    wrong = fixture.scope();
    wrong.excluded = &protected;
    assert_eq!(
        invoke(&fixture.tool, &stamp, wrong, &json!({})).await,
        Err(Error::Program)
    );
    fixture.tool.args.push("override".into());
    assert_eq!(
        invoke(&fixture.tool, &stamp, fixture.scope(), &json!({})).await,
        Err(Error::Policy)
    );
    fs::write(&fixture.tool.binary, format!("{SERVER}\n# changed")).unwrap();
    assert_eq!(fixture.run().await, Err(Error::Program));
    assert!(!fixture.checkout.path().join("events").exists());
}

#[tokio::test]
async fn mismatched_schema_stops_after_listing() {
    let mut fixture = Fixture::new("normal");
    fixture.tool.schema_sha256 = "b".repeat(64);
    assert_eq!(fixture.run().await, Err(Error::Schema));
    assert_eq!(fixture.events(), "startup\n");
}

#[tokio::test]
async fn approved_primary_checkout_can_use_a_real_git_directory() {
    let fixture = Fixture::new("normal");
    let git = fixture.checkout.path().join(".git");
    fs::remove_file(&git).unwrap();
    fs::create_dir(&git).unwrap();
    assert_eq!(fixture.run().await.unwrap().text, "fixture success");
}

#[tokio::test]
async fn missing_markers_and_symlinks_are_rejected() {
    let fixture = Fixture::new("normal");
    let alias = fixture.home.path().join("checkout-alias");
    std::os::unix::fs::symlink(&fixture.canonical, &alias).unwrap();
    let mut scope = fixture.scope();
    scope.checkout = &alias;
    assert_eq!(
        invoke(&fixture.tool, &fixture.stamp(), scope, &json!({})).await,
        Err(Error::Program)
    );
    let git = fixture.checkout.path().join(".git");
    fs::remove_file(&git).unwrap();
    assert_eq!(fixture.run().await, Err(Error::Program));
    std::os::unix::fs::symlink(Path::new("missing"), &git).unwrap();
    assert_eq!(fixture.run().await, Err(Error::Program));
    fs::remove_file(&git).unwrap();
    std::os::unix::fs::symlink(fixture.home.path(), &git).unwrap();
    assert_eq!(fixture.run().await, Err(Error::Program));
    assert!(!fixture.checkout.path().join("events").exists());
}
