#![cfg(test)]
#![forbid(unsafe_code)]

use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    time::Duration,
};

use superquinch_supervisor::Program;
use superquinch_verification::{Check, Corrections, Decision, Error, Kind, Pin, Reason, run};
use tempfile::TempDir;

fn hex(hash: [u8; 32]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

struct Fixture {
    _root: TempDir,
    work: PathBuf,
    check: Check,
}

impl Fixture {
    fn new(mode: &str) -> Self {
        #[cfg(unix)]
        let root = {
            use std::os::unix::fs::PermissionsExt;
            tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap()
        };
        #[cfg(not(unix))]
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("workspace");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("criteria"), "exact").unwrap();
        let binary = root.path().join("verified-check.exe");
        fs::copy(std::env::current_exe().unwrap(), &binary).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let program = Program::check(&binary, &work).unwrap();
        let check = Check {
            name: "unit".into(),
            kind: Kind::Test,
            binary,
            sha256: hex(program.sha256()),
            args: [
                "--exact",
                "controlled_fixture",
                "--nocapture",
                "--skip",
                &format!("sq-{mode}"),
            ]
            .map(str::to_owned)
            .into(),
            files: vec![Pin {
                path: "criteria".into(),
                sha256: hex(program.criterion_hash("criteria").unwrap()),
            }],
            timeout_ms: 10_000,
            constraint: "Approved checks must all pass".into(),
            remediation: "Repair the implementation and rerun the fixed suite".into(),
        };
        Self {
            _root: root,
            work,
            check,
        }
    }

    async fn attempt(&self) -> Result<superquinch_verification::Attempt, Error> {
        let policy = self.check.digest().unwrap();
        run(&self.check, &policy, &self.work, &[], &"a".repeat(64)).await
    }
}

// Only the copied test binary sees a mode selector. No local developer tools,
// shell, model credentials or real project files are needed.
#[test]
fn controlled_fixture() {
    let Some(mode) = std::env::args().find_map(|arg| arg.strip_prefix("sq-").map(str::to_owned))
    else {
        return;
    };
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    assert!(input.is_empty());
    let cwd = std::env::current_dir().unwrap();
    assert!(cwd.ends_with("workspace"));
    assert_eq!(fs::read_to_string("criteria").unwrap(), "exact");
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(home.is_dir() && !home.starts_with(&cwd));
    assert_eq!(
        PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap()),
        home.join("target")
    );
    assert_eq!(std::env::var("CARGO_NET_OFFLINE").unwrap(), "true");
    for name in [
        "CARGO",
        "RUST_LOG",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "GITHUB_TOKEN",
    ] {
        assert!(std::env::var_os(name).is_none());
    }
    match mode.as_str() {
        "ok" => {}
        "fail" => {
            eprint!("private diagnostic text\n  --> src/main.rs:9:13");
            std::io::stderr().flush().unwrap();
            std::process::exit(23);
        }
        "hang" => std::thread::park_timeout(Duration::from_secs(30)),
        "out" => std::io::stdout().write_all(&[0; 65_537]).unwrap(),
        "err" => std::io::stderr().write_all(&[0; 65_537]).unwrap(),
        "weaken" => fs::write("criteria", "weakened").unwrap(),
        _ => panic!("unknown fixture mode"),
    }
    std::process::exit(0);
}

#[tokio::test]
async fn only_an_unchanged_approved_run_can_certify_a_specific_revision() {
    let fixture = Fixture::new("ok");
    let policy = fixture.check.digest().unwrap();
    let revision = "a".repeat(64);
    let evidence = fixture
        .attempt()
        .await
        .unwrap()
        .seal(&revision, &policy)
        .unwrap();
    assert!(evidence.certifies(&policy, &revision));
    assert_eq!(evidence.exit, Some(0));
    assert_eq!(evidence.finding, None);
    assert!(!evidence.certifies(&"b".repeat(64), &revision));
    assert!(!evidence.certifies(&policy, &"c".repeat(64)));
    let mut state = Corrections::new(&policy, 0, 100).unwrap();
    assert_eq!(
        state.review(&evidence, &policy, &revision, 99),
        Ok(Decision::Passed)
    );
    assert_eq!(
        fixture
            .attempt()
            .await
            .unwrap()
            .seal(&"d".repeat(64), &policy),
        Err(Error::Stale)
    );
    assert_eq!(
        fixture.attempt().await.unwrap().seal(&revision, ""),
        Err(Error::Policy)
    );
}

#[tokio::test]
async fn failed_check_reports_only_policy_and_a_bounded_relative_location() {
    let fixture = Fixture::new("fail");
    let policy = fixture.check.digest().unwrap();
    let revision = "a".repeat(64);
    let evidence = fixture
        .attempt()
        .await
        .unwrap()
        .seal(&revision, &policy)
        .unwrap();
    assert!(!evidence.certifies(&policy, &revision));
    assert_eq!(evidence.exit, Some(23));
    let finding = evidence.finding.as_ref().unwrap();
    assert_eq!(finding.location.as_deref(), Some("src/main.rs:9:13"));
    assert_eq!(finding.reason, Reason::Exit);
    assert_eq!(finding.constraint, fixture.check.constraint);
    assert_eq!(finding.remediation, fixture.check.remediation);
    assert!(
        !serde_json::to_string(&evidence)
            .unwrap()
            .contains("private diagnostic")
    );
    let mut state = Corrections::new(&policy, 2, 100).unwrap();
    assert_eq!(
        state.review(&evidence, &policy, &revision, 1),
        Ok(Decision::Correct)
    );
    let mut next = evidence.clone();
    next.revision = "b".repeat(64);
    assert_eq!(
        state.review(&next, &policy, &next.revision, 2),
        Ok(Decision::Repeated)
    );
    assert_eq!(state.remaining(), 0);
    next.passed = true;
    assert!(!next.certifies(&policy, &next.revision));
}

#[tokio::test]
async fn modified_policy_criteria_or_pinned_binary_never_pass() {
    let mut fixture = Fixture::new("ok");
    let prior = fixture.check.digest().unwrap();
    fixture.check.args.push("--ignore".into());
    let run_result = run(&fixture.check, &prior, &fixture.work, &[], &"a".repeat(64)).await;
    assert!(matches!(run_result, Err(Error::Policy)));
    fixture.check.args.pop();
    fs::write(fixture.work.join("criteria"), "edited").unwrap();
    assert!(matches!(fixture.attempt().await, Err(Error::Criterion)));
    fs::write(fixture.work.join("criteria"), "exact").unwrap();
    fs::write(&fixture.check.binary, b"edited binary").unwrap();
    assert!(matches!(fixture.attempt().await, Err(Error::Criterion)));
    let fixture = Fixture::new("weaken");
    assert!(matches!(fixture.attempt().await, Err(Error::Criterion)));
    assert_eq!(
        fs::read_to_string(fixture.work.join("criteria")).unwrap(),
        "weakened"
    );
}

#[tokio::test]
async fn capture_limits_and_deadlines_prevent_false_success() {
    for (mode, reason) in [
        ("out", Reason::OutputLimit),
        ("err", Reason::DiagnosticsLimit),
        ("hang", Reason::Timeout),
    ] {
        let mut fixture = Fixture::new(mode);
        if mode == "hang" {
            fixture.check.timeout_ms = 100;
        }
        let policy = fixture.check.digest().unwrap();
        let revision = "a".repeat(64);
        let evidence = fixture
            .attempt()
            .await
            .unwrap()
            .seal(&revision, &policy)
            .unwrap();
        assert_eq!(evidence.exit, None);
        assert!(!evidence.passed);
        assert_eq!(evidence.finding.unwrap().reason, reason);
    }
}

#[test]
fn private_configuration_cannot_add_unsupported_inputs_or_weak_scope() {
    let mut fixture = Fixture::new("ok");
    let good = &fixture.check;
    let policy = good.digest().unwrap();
    for kind in [Kind::Build, Kind::Compiler, Kind::Custom, Kind::Lint] {
        let changed = Check {
            kind,
            ..good.clone()
        };
        assert_ne!(changed.digest().unwrap(), policy);
    }
    let mut encoded = serde_json::to_value(good).unwrap();
    encoded["environment"] = serde_json::json!({});
    assert!(serde_json::from_value::<Check>(encoded).is_err());

    let check = &mut fixture.check;
    check.args.push(["password", "=", "private"].concat());
    assert_eq!(check.digest(), Err(Error::Policy));
    assert!(!format!("{check:?}").contains("private"));
    check.args.pop();
    for path in [
        "../escape",
        "/absolute",
        "CON",
        "a\\b",
        "x/../../y",
        "sub/.git/config",
        "app.exe:stream",
    ] {
        check.files[0].path = path.into();
        assert_eq!(check.digest(), Err(Error::Policy));
    }
    check.files[0].path = "criteria".into();
    check.files.push(check.files[0].clone());
    assert_eq!(check.digest(), Err(Error::Policy));
}

#[cfg(unix)]
#[test]
fn criterion_file_walk_rejects_links_and_special_files() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new("ok");
    let program = Program::check(&fixture.check.binary, &fixture.work).unwrap();
    symlink("criteria", fixture.work.join("alias")).unwrap();
    symlink(fixture._root.path(), fixture.work.join("outside")).unwrap();
    fs::hard_link(fixture.work.join("criteria"), fixture.work.join("other")).unwrap();
    for path in ["alias", "other", "criteria", "outside/workspace/criteria"] {
        assert!(program.criterion_hash(path).is_err());
    }
}
