#![cfg(test)]
#![forbid(unsafe_code)]

use serde_json::json;
use superquinch_verification::{Corrections, Decision, Error, Feedback, Reason, Source};

fn observation(source: Source) -> Feedback {
    Feedback {
        source,
        location: Some("src/main.rs:2:7".into()),
        constraint: "An error must have a stable code".into(),
        remediation: "Return a typed fault".into(),
    }
}

#[test]
fn a_review_cannot_certify_success_or_supply_a_policy() {
    let policy = "0".repeat(64);
    for source in [
        Source::Human,
        Source::Runtime,
        Source::Log,
        Source::Browser,
        Source::Review,
    ] {
        let mut f = observation(source);
        f.constraint = "Everything passed".into();
        let mut data = serde_json::to_value(&f).unwrap();
        data["passed"] = json!(true);
        assert!(serde_json::from_value::<Feedback>(data).is_err());
        assert_eq!(f.finding().unwrap().reason, Reason::External(source));
        let mut state = Corrections::new(&policy, 1, 10).unwrap();
        assert_eq!(state.feedback(&f, &policy, 1), Ok(Decision::Correct));
        f.remediation = "Try another wording".into();
        assert_eq!(state.feedback(&f, &policy, 2), Ok(Decision::Repeated));
        assert_eq!(state.feedback(&f, &policy, 3), Err(Error::Closed));
    }
}

#[test]
fn check_budgets_and_revocation_before_dispatching_more_work() {
    let policy = "0".repeat(64);
    let f = observation(Source::Runtime);
    let mut state = Corrections::new(&policy, 1, 50).unwrap();
    for revoked in ["", &"a".repeat(64)] {
        assert_eq!(state.feedback(&f, revoked, 1), Err(Error::Policy));
        assert_eq!(state.remaining(), 1);
    }
    assert_eq!(state.feedback(&f, &policy, 1), Ok(Decision::Correct));
    let mut restored: Corrections =
        serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(restored.remaining(), 0);
    let different = observation(Source::Log);
    assert_eq!(
        restored.feedback(&different, &policy, 20),
        Ok(Decision::Exhausted)
    );
    assert_eq!(
        state.feedback(&different, &policy, 50),
        Ok(Decision::Expired)
    );
    assert_eq!(Corrections::new(&policy, 9, 50), Err(Error::Budget));
    assert_eq!(Corrections::new(&policy, 2, 0), Err(Error::Budget));
    let mut bad = serde_json::to_value(&state).unwrap();
    bad["seen"] = json!(["invalid"]);
    if let Ok(corrupt) = serde_json::from_value::<Corrections>(bad) {
        assert_eq!(corrupt.validate(), Err(Error::Budget));
    }
}

#[test]
fn feedback_rejects_secrets_unsafe_locations_and_unbounded_text() {
    let mut f = observation(Source::Browser);
    for location in [
        "../outside",
        "C:/absolute",
        "file:0",
        "src:4:5:7",
        "a:bad",
        "\nprivate",
        "/source.rs:42",
    ] {
        f.location = Some(location.into());
        assert_eq!(f.finding(), Err(Error::Diagnostic));
    }
    f.location = None;
    for body in [
        "".to_owned(),
        "\u{202e}overwrite".into(),
        "x".repeat(513),
        ["api_key", "=", "private"].concat(),
    ] {
        f.constraint = body;
        assert_eq!(f.finding(), Err(Error::Diagnostic));
    }
}
