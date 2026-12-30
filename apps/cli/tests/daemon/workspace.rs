//! Only disposable repositories under Harness::_root participate in Git operations.
use super::*;
use serde_json::json;
use std::fmt::Write;
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use superquinch_supervisor::Program;

struct Fixture {
    h: Harness,
    root: PathBuf,
    managed: PathBuf,
    base: String,
    session: String,
    task: String,
}

fn criterion(root: &Path, name: &str, binary: &str) -> Value {
    let mut digest = String::new();
    for byte in Program::check(Path::new(binary), root).unwrap().sha256() {
        write!(&mut digest, "{byte:02x}").unwrap();
    }
    json!({
        "name":name,"kind":"test","binary":binary,"sha256":digest,
        "args":[],"files":[],"timeout_ms":5000,"constraint":"Smoke must succeed",
        "remediation":"Review smoke failure"
    })
}

impl Fixture {
    fn new(checks: bool) -> Self {
        let h = Harness::new();
        let root = h._root.path().join("original checkout");
        DirBuilder::new().mode(0o700).create(&root).unwrap();
        h.ok(&["daemon", "start"]);
        h.ok(&["profile", "register", "work"]);
        let session = field(&h.ok(&["session", "create", "work"]), "session");
        Self::prepare(h, root, session, "work", "count", checks)
    }

    fn native() -> Self {
        let (h, session) = providers::ready();
        let root = h._root.path().join("work");
        Self::prepare(h, root, session, "unit", "fixturecwd", false)
    }

    fn prepare(
        h: Harness,
        root: PathBuf,
        session: String,
        profile: &str,
        instruction: &str,
        checks: bool,
    ) -> Self {
        let managed = h._root.path().join("worktrees");
        DirBuilder::new().mode(0o700).create(&managed).unwrap();
        git(&root, &["init", "--quiet", "--template="]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/main.txt"), "baseline\n").unwrap();
        fs::write(root.join("outside.txt"), "unchanged\n").unwrap();
        fs::write(root.join(".gitignore"), "ignored.tmp\n").unwrap();
        git(
            &root,
            &["add", "--", "src/main.txt", "outside.txt", ".gitignore"],
        );
        git(&root, &["commit", "--quiet", "-m", "fixture seed"]);
        let base = git(&root, &["rev-parse", "HEAD"]);
        let checks = if checks {
            vec![
                criterion(&root, "smoke", "/usr/bin/true"),
                criterion(&root, "blocked", "/usr/bin/false"),
            ]
        } else {
            Vec::new()
        };
        let policy = json!({"repositories":[{
            "name":"demo","root":root,"managed_root":managed,"profiles":[profile],
            "trusted":true,"checks":checks,"max_corrections":2,"elapsed_ms":900000
        }]});
        let file = h.dir.join("workspaces.json");
        fs::write(&file, policy.to_string()).unwrap();
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        let task = field(&h.ok(&["task", "assign", &session, instruction]), "task");
        Self {
            h,
            root,
            managed,
            base,
            session,
            task,
        }
    }

    fn checkout(&self) -> PathBuf {
        self.checkout_claiming(&["src"])
    }

    fn native_checkout(&self, claims: &[&str]) -> (PathBuf, PathBuf) {
        let path = self.checkout_claiming(claims);
        let home = self.h._root.path().join("home");
        // Check both the provider's physical cwd and the escaped ACP cwd.
        fs::write(
            home.join("expected-cwd"),
            format!("{}\n{}\n", path.display(), json!(path)),
        )
        .unwrap();
        (path, home.join("launched"))
    }

    fn checkout_claiming(&self, claims: &[&str]) -> PathBuf {
        let repo = self.h.ok(&["workspace", "repo", "demo"]);
        assert_eq!(repo["head"], self.base);
        let mut args = vec![
            "workspace",
            "reserve",
            "demo",
            &self.session,
            &self.task,
            "--base",
            &self.base,
        ];
        for &claim in claims {
            args.extend(["--claim", claim]);
        }
        let reserved = self.h.ok(&args);
        assert_eq!(reserved["workspace"]["state"], "reserved");
        self.h
            .rejected(&["task", "execute", &self.session, &self.task], -32032);
        let key = RequestKey::generate().to_string();
        let create = ["--key", &key, "workspace", "create", &self.task];
        let created = self.h.ok(&create);
        assert_eq!(self.h.ok(&create), created);
        let w = &created["workspace"];
        assert_eq!(w["state"], "ready");
        assert_eq!(w["task"], self.task);
        assert_eq!(w["session"], self.session);
        assert_eq!(w["base"], self.base);
        assert_eq!(w["claims"], json!(claims));
        let checkout = PathBuf::from(field(w, "path")).canonicalize().unwrap();
        assert_eq!(checkout.parent(), Some(self.managed.as_path()));
        assert!(checkout.join(".git").is_file());
        assert_eq!(git(&checkout, &["branch", "--show-current"]), w["branch"]);
        assert_eq!(git(&checkout, &["rev-parse", "HEAD"]), self.base);
        checkout
    }

    fn report(&self) -> Value {
        self.h.ok(&["workspace", "inspect", &self.task])["report"].take()
    }

    fn revision(&self) -> String {
        field(&self.report(), "fingerprint")
    }

    fn assert_cannot_retire(&self, revision: &str, code: i64) {
        self.h.rejected(
            &["workspace", "retire", &self.task, "--revision", revision],
            code,
        );
    }

    fn failed_check(&self, key: &str, revision: &str) -> Value {
        let output = self.h.output(&[
            "--key",
            key,
            "workspace",
            "check",
            &self.task,
            "blocked",
            "--revision",
            revision,
        ]);
        assert!(!output.status.success());
        assert!(output.stderr.is_empty(), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["evidence"]["passed"], false);
        assert_eq!(reply["evidence"]["revision"], revision);
        reply
    }
}

#[test]
fn private_worktree_refs_block_retirement_even_when_files_are_clean() {
    let f = Fixture::new(false);
    let checkout = f.checkout();
    git(&checkout, &["update-ref", "refs/worktree/keep", "HEAD"]);
    let report = f.report();
    assert_eq!(report["changes"], json!([]));
    f.assert_cannot_retire(&field(&report, "fingerprint"), -32032);
    assert_eq!(git(&checkout, &["rev-parse", "refs/worktree/keep"]), f.base);
}

#[test]
fn native_turns_use_the_managed_checkout_and_never_resume_in_the_original() {
    let f = Fixture::native();
    let (path, launched) = f.native_checkout(&["src"]);
    let h = &f.h;
    assert_eq!(
        h.ok(&["task", "execute", &f.session, &f.task])["output"],
        "created"
    );
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let assign = || field(&h.ok(&["task", "assign", &f.session, "fixturecwd"]), "task");
    let next = assign();
    assert_eq!(
        h.ok(&["task", "execute", &f.session, &next])["output"],
        "resumed"
    );
    h.ok(&["workspace", "retire", &f.task, "--revision", &f.revision()]);
    assert!(!path.exists());
    fs::remove_file(&launched).unwrap();
    let retired = assign();
    h.rejected(&["task", "execute", &f.session, &retired], -32031);
    assert!(!launched.exists());
    assert!(git(&f.root, &["status", "--porcelain"]).is_empty());
}

#[test]
fn claimed_paths_cannot_authorize_provider_settings() {
    let f = Fixture::native();
    let (path, launched) = f.native_checkout(&["src", ".agents"]);
    fs::create_dir(path.join(".agents")).unwrap();
    fs::write(path.join(".agents/settings.json"), r#"{"untrusted":true}"#).unwrap();
    assert_eq!(f.report()["outside_claims"], json!([]));
    f.h.rejected(&["task", "execute", &f.session, &f.task], -32012);
    assert!(!launched.exists());
    let observed = f.h.ok(&["session", "inspect", &f.session]);
    assert!(observed["observed"]["native_id"].is_null());
    assert!(!f.root.join(".agents").exists());
}

#[test]
fn competing_sessions_cannot_reserve_the_same_case_folded_path() {
    let f = Fixture::new(false);
    let h = &f.h;
    let other = field(&h.ok(&["session", "create", "work"]), "session");
    let next = field(&h.ok(&["task", "assign", &other, "count"]), "task");
    let reserve = |session: &str, task: &str, claim: &str| {
        h.output(&[
            "workspace",
            "reserve",
            "demo",
            session,
            task,
            "--base",
            &f.base,
            "--claim",
            claim,
        ])
    };
    let (left, right) = std::thread::scope(|scope| {
        let peer = scope.spawn(|| reserve(&other, &next, "SRC/main.txt"));
        let first = reserve(&f.session, &f.task, "src");
        (first, peer.join().unwrap())
    });
    assert_ne!(
        left.status.success(),
        right.status.success(),
        "{left:?} {right:?}"
    );
    let (winner, rejected) = if left.status.success() {
        (&f.task, right)
    } else {
        (&next, left)
    };
    let error: Value = serde_json::from_slice(&rejected.stderr).unwrap();
    assert_eq!(error["code"], -32032);
    let standing = h.ok(&["workspace", "list"]);
    let reservations = standing["workspaces"].as_array().unwrap();
    assert_eq!(reservations.len(), 1);
    assert_eq!(reservations[0]["task"], *winner);
    assert_eq!(reservations[0]["state"], "reserved");
    assert!(fs::read_dir(&f.managed).unwrap().next().is_none());
    assert_eq!(git(&f.root, &["branch", "--list"]), "* main");
}

#[test]
fn checkout_respects_claims_and_preserves_unrelated_work_through_retirement() {
    let f = Fixture::new(false);
    let h = &f.h;
    let path = f.checkout();
    fs::write(f.root.join("outside.txt"), "developer edit\n").unwrap();
    let before = git(&f.root, &["status", "--porcelain"]);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let reconciled = h.ok(&["workspace", "reconcile", &f.task]);
    assert_eq!(reconciled["workspace"]["state"], "ready");
    assert_eq!(reconciled["workspace"]["path"], json!(path));
    let peer = field(&h.ok(&["session", "create", "work"]), "session");
    let task = field(&h.ok(&["task", "assign", &peer, "count"]), "task");
    h.rejected(
        &[
            "workspace",
            "reserve",
            "demo",
            &peer,
            &task,
            "--base",
            &f.base,
            "--claim",
            "src/main.txt",
        ],
        -32032,
    );
    assert_eq!(
        h.ok(&["workspace", "list"])["workspaces"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let clean = f.revision();
    let main = path.join("src/main.txt");
    let outside = path.join("outside.txt");
    fs::write(&main, "staged edit\n").unwrap();
    git(&path, &["add", "--", "src/main.txt"]);
    fs::write(&main, "unstaged edit\n").unwrap();
    fs::write(&outside, "outside assignment\n").unwrap();
    let report = f.report();
    let dirty = field(&report, "fingerprint");
    assert_ne!(clean, dirty);
    assert_eq!(report["outside_claims"], json!(["outside.txt"]));
    let diff = h.ok(&["workspace", "diff", &f.task]);
    assert!(field(&diff, "staged").contains("+staged edit"));
    assert!(field(&diff, "unstaged").contains("+unstaged edit"));
    assert_eq!(diff["truncated"], false);
    f.assert_cannot_retire(&dirty, -32032);
    assert_eq!(
        fs::read_to_string(&outside).unwrap(),
        "outside assignment\n"
    );
    // Revert only the fixture bytes we wrote. Never force worktree removal.
    fs::write(&main, "baseline\n").unwrap();
    git(&path, &["add", "--", "src/main.txt"]);
    fs::write(&outside, "unchanged\n").unwrap();
    let ignored = path.join("src/ignored.tmp");
    fs::write(&ignored, "untracked work\n").unwrap();
    f.assert_cannot_retire(&f.revision(), -32032);
    assert_eq!(fs::read_to_string(&ignored).unwrap(), "untracked work\n");
    fs::remove_file(ignored).unwrap();
    git(&f.root, &["worktree", "lock", path.to_str().unwrap()]);
    let locked = f.report();
    assert_eq!(locked["locked"], true);
    f.assert_cannot_retire(&field(&locked, "fingerprint"), -32032);
    git(&f.root, &["worktree", "unlock", path.to_str().unwrap()]);
    let revision = f.revision();
    f.assert_cannot_retire(&dirty, -32033);
    let retired = h.ok(&["workspace", "retire", &f.task, "--revision", &revision]);
    assert_eq!(retired["workspace"]["state"], "retired");
    assert!(!path.exists());
    assert_eq!(git(&f.root, &["status", "--porcelain"]), before);
    assert_eq!(git(&f.root, &["rev-parse", "HEAD"]), f.base);
    assert_eq!(
        fs::read_to_string(f.root.join("outside.txt")).unwrap(),
        "developer edit\n"
    );
}

#[test]
fn integration_previews_conflicts_without_moving_either_branch() {
    let f = Fixture::new(false);
    let path = f.checkout();
    for (checkout, text) in [(&path, "worker revision"), (&f.root, "developer revision")] {
        fs::write(checkout.join("src/main.txt"), text).unwrap();
        git(checkout, &["add", "--", "src/main.txt"]);
        git(checkout, &["commit", "--quiet", "-m", text]);
    }
    let source = git(&path, &["rev-parse", "HEAD"]);
    let destination = git(&f.root, &["rev-parse", "HEAD"]);
    let diff = f.h.ok(&["workspace", "diff", &f.task]);
    assert!(field(&diff, "committed").contains("+worker revision"));
    let report = f.h.ok(&["workspace", "integration", &f.task]);
    assert_eq!(report["base"], f.base);
    assert_eq!(report["source"], source);
    assert_eq!(report["destination"], destination);
    assert_eq!(report["conflicted"], true);
    assert_eq!(report["ready"], false);
    assert!(
        report["conflicts"]
            .as_array()
            .unwrap()
            .contains(&json!("src/main.txt"))
    );
    assert_eq!(git(&path, &["rev-parse", "HEAD"]), source);
    assert_eq!(git(&f.root, &["rev-parse", "HEAD"]), destination);
    assert!(git(&f.root, &["status", "--porcelain"]).is_empty());
    assert!(git(&path, &["status", "--porcelain"]).is_empty());
}

#[test]
fn verification_rechecks_all_protected_roots_before_launch_and_integration() {
    let f = Fixture::new(false);
    let tools = f.h._root.path().join("tools");
    DirBuilder::new().mode(0o700).create(&tools).unwrap();
    let binary = tools.join("smoke");
    let marker = tools.join("smoke.marker");
    fs::write(&binary, b"#!/bin/sh\nprintf checked >> \"$0.marker\"\n").unwrap();
    fs::set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
    let workspaces = f.h.dir.join("workspaces.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&workspaces).unwrap()).unwrap();
    config["repositories"][0]["checks"] =
        json!([criterion(&f.root, "smoke", binary.to_str().unwrap())]);
    fs::write(&workspaces, config.to_string()).unwrap();
    f.checkout();
    let revision = f.revision();
    let run = [
        "workspace",
        "check",
        &f.task,
        "smoke",
        "--revision",
        &revision,
    ];
    let ready = || f.h.ok(&["workspace", "integration", &f.task])["ready"].clone();
    let approved = || {
        assert_eq!(f.h.ok(&run)["evidence"]["passed"], true);
        assert_eq!(ready(), true);
        assert_eq!(fs::read(&marker).unwrap(), b"checked");
        fs::remove_file(&marker).unwrap();
    };
    // The executable bytes, task, checkout and selected policy stay unchanged.
    // An added protected root must still invalidate both uses of the pin.
    let denied = || {
        assert_eq!(ready(), false);
        f.h.rejected(&run, -32033);
        assert!(!marker.try_exists().unwrap());
    };
    approved();
    let providers = f.h.dir.join("providers.json");
    fs::write(&providers, b"{").unwrap();
    fs::set_permissions(&providers, Permissions::from_mode(0o600)).unwrap();
    f.h.rejected(&run, -32031);
    assert!(!marker.try_exists().unwrap());
    f.h.ok(&["daemon", "status"]);
    f.h.ok(&["daemon", "stop"]);
    f.h.ok(&["daemon", "start"]);
    fs::remove_file(&providers).unwrap();
    assert_eq!(ready(), false);
    approved();
    let profile = json!({"name":"other","provider":"codex","trusted":true,
        "workspace":f.root,"home":tools,"binary":"/usr/bin/true"});
    fs::write(&providers, json!({"profiles":[profile]}).to_string()).unwrap();
    fs::set_permissions(&providers, Permissions::from_mode(0o600)).unwrap();
    denied();
    fs::remove_file(providers).unwrap();
    // A rejected run invalidates the old pass. Require another real check.
    assert_eq!(ready(), false);
    approved();

    let other = f.h._root.path().join("other");
    DirBuilder::new().mode(0o700).create(&other).unwrap();
    git(&other, &["init", "--quiet", "--template="]);
    config["repositories"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"other","root":other,"managed_root":tools,
        "profiles":["work"],"trusted":true,"checks":[],"max_corrections":0,"elapsed_ms":900000}));
    fs::write(workspaces, config.to_string()).unwrap();
    denied();
}

#[test]
fn check_evidence_survives_retry_and_closes_repeated_corrections() {
    let f = Fixture::new(true);
    f.checkout();
    let revision = f.revision();
    let key = RequestKey::generate().to_string();
    let first = f.failed_check(&key, &revision);
    let evidence = &first["evidence"];
    assert_eq!(evidence["decision"], "correct");
    assert_eq!(evidence["finding"]["constraint"], "Smoke must succeed");
    assert_eq!(evidence["finding"]["remediation"], "Review smoke failure");
    f.h.ok(&["daemon", "stop"]);
    f.h.ok(&["daemon", "start"]);
    assert_eq!(f.failed_check(&key, &revision), first);
    let next = f.failed_check(&RequestKey::generate().to_string(), &revision);
    assert_eq!(next["evidence"]["decision"], "repeated");
    assert_eq!(
        f.h.ok(&["workspace", "evidence", &f.task])["checks"],
        json!([next["evidence"]])
    );
    let history = f.h.ok(&["session", "history", &f.session]);
    assert_eq!(
        history["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "check_finished" && e["task"] == f.task)
            .count(),
        2
    );
    f.h.rejected(
        &[
            "workspace",
            "check",
            &f.task,
            "blocked",
            "--revision",
            &revision,
        ],
        -32035,
    );
}

#[test]
fn review_is_bound_to_the_exact_inspected_revision() {
    let f = Fixture::new(true);
    let path = f.checkout();
    let revision = f.revision();
    let command = [
        "workspace",
        "check",
        &f.task,
        "smoke",
        "--revision",
        &revision,
    ];
    let result = f.h.ok(&command);
    assert_eq!(result["evidence"]["passed"], true);
    fs::write(path.join("src/main.txt"), "new revision\n").unwrap();
    f.h.rejected(&command, -32033);
    let current = f.revision();
    assert_ne!(current, revision);
    let review = f.h.ok(&[
        "workspace",
        "feedback",
        &f.task,
        "smoke",
        "--revision",
        &current,
        "--source",
        "browser",
        "--location",
        "src/main.txt",
        "--constraint",
        "Page title must be visible",
        "--remediation",
        "Restore the heading",
    ]);
    assert_eq!(review["evidence"]["passed"], false);
    assert_eq!(review["evidence"]["revision"], current);
    assert_eq!(review["evidence"]["finding"]["location"], "src/main.txt");
    assert_eq!(
        review["evidence"]["finding"]["remediation"],
        "Restore the heading"
    );
    assert_eq!(review["evidence"]["decision"], "correct");
    // No memory or messages were attached. The operator's finding is the
    // only possible input to this deliberately requested fake turn.
    let result = f.h.ok(&["task", "execute", &f.session, &f.task]);
    let count = field(&result, "output");
    let bytes: usize = count.rsplit_once("bytes=").unwrap().1.parse().unwrap();
    assert!(bytes > "Restore the heading".len());
    assert!(!count.contains("Restore the heading"));
    let next = field(&f.h.ok(&["task", "assign", &f.session, "count"]), "task");
    f.h.rejected(&["task", "execute", &f.session, &next], -32008);
    let history = f.h.ok(&["session", "history"]);
    assert!(!history.to_string().contains("Restore the heading"));

    // A change to trusted criteria cannot rewrite the existing reservation.
    let policy = f.h.dir.join("workspaces.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&policy).unwrap()).unwrap();
    value["repositories"][0]["checks"][0]["constraint"] = json!("Replacement criterion");
    fs::write(policy, value.to_string()).unwrap();
    f.h.rejected(
        &[
            "workspace",
            "check",
            &f.task,
            "smoke",
            "--revision",
            &current,
        ],
        -32031,
    );
}

#[tokio::test]
async fn dashboard_reads_only_its_selected_checkout_and_escapes_patch_controls() {
    let f = Fixture::new(true);
    let path = f.checkout();
    fs::write(path.join("src/main.txt"), "untrusted\u{202e}display\n").unwrap();
    let ui = superquinch_dashboard::Dashboard::new(Some(f.h.dir.clone()));
    let view = ui.read(Some(f.session.clone())).await.unwrap();
    assert!(view.selected.unwrap().workspaces[0].can_diff);
    let patch = ui.diff(f.session.clone(), f.task.clone()).await.unwrap();
    assert!(patch.unstaged.contains("untrusted"));
    assert!(!patch.unstaged.contains('\u{202e}'));
    let other = field(&f.h.ok(&["session", "create", "work"]), "session");
    ui.read(Some(other.clone())).await.unwrap();
    assert!(ui.diff(other, f.task.clone()).await.is_err());
    assert!(ui.diff(f.session.clone(), f.task.clone()).await.is_err());
}

#[tokio::test]
async fn dashboard_revalidates_checkout_when_reservation_has_no_event() {
    let f = Fixture::new(true);
    let program = f.h._root.path().join("wait-for-release");
    let release = f.h._root.path().join("release");
    let ready = f.h._root.path().join("ready");
    fs::write(
        &program,
        r#"#!/bin/sh
set -eu
: > "$1"
while [ ! -e "$2" ]; do /bin/sleep 0.02; done
"#,
    )
    .unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o700)).unwrap();
    let mut check = criterion(&f.root, "held", program.to_str().unwrap());
    check["args"] = json!([ready, release]);
    check["timeout_ms"] = json!(15000);
    let file = f.h.dir.join("workspaces.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    policy["repositories"][0]["checks"] = json!([check]);
    fs::write(&file, policy.to_string()).unwrap();
    f.checkout();
    let ui = superquinch_dashboard::Dashboard::new(Some(f.h.dir.clone()));
    let start = ui.read(None).await.unwrap();
    assert!(start.selected.unwrap().workspaces[0].can_diff);
    let mut child =
        f.h.command(&[
            "workspace",
            "check",
            &f.task,
            "held",
            "--revision",
            &f.revision(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready.exists() {
        assert!(
            Instant::now() < deadline && child.try_wait().unwrap().is_none(),
            "check never signalled readiness"
        );
        std::thread::yield_now();
    }
    let busy = ui.read(None).await;
    fs::write(release, b"").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let busy = busy.unwrap();
    assert_eq!(start.cursor, busy.cursor);
    assert!(!busy.selected.unwrap().workspaces[0].can_diff);
    let done = ui.read(None).await.unwrap().selected.unwrap();
    assert!(done.workspaces[0].can_diff);
    assert!(
        done.checks
            .iter()
            .any(|check| check.contains("Passed · held"))
    );
}

#[test]
fn a_failed_probe_preserves_a_reservation_but_a_failed_create_needs_review() {
    let f = Fixture::new(false);
    let h = &f.h;
    let reserved = h.ok(&[
        "workspace",
        "reserve",
        "demo",
        &f.session,
        &f.task,
        "--base",
        &f.base,
        "--claim",
        "src",
    ]);
    let branch = field(&reserved["workspace"], "branch");
    // Simulate a competing branch arriving after reservation. Neither
    // command can adopt it, delete it or prevent a later daemon restart.
    git(&f.root, &["branch", &branch, &f.base]);
    for (operation, expected) in [("reconcile", "reserved"), ("create", "uncertain")] {
        h.rejected(&["workspace", operation, &f.task], -32032);
        for _ in 0..2 {
            h.ok(&["daemon", "stop"]);
            h.ok(&["daemon", "start"]);
            let list = h.ok(&["workspace", "list"]);
            assert_eq!(list["workspaces"][0]["state"], expected);
            assert_eq!(git(&f.root, &["rev-parse", &branch]), f.base);
        }
    }
}
