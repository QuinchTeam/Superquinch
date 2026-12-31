use super::*;
use tokio::sync::oneshot;

const CODEX: &str = r#"
if [ "$1" = "--version" ]; then echo 'codex-cli 0.169.0'; exit; fi
test "$1" = "app-server"
test "$HOME" = "$CODEX_HOME"
test "$PWD" = "$(dirname "$0")/project"
case "$*" in *'cli_auth_credentials_store="file"'*) ;; *) exit 1 ;; esac
case "$*" in *'--strict-config'*) ;; *) exit 1 ;; esac
read -r request
case "$request" in *'"initialize"'*) ;; *) exit 1 ;; esac
echo '{"id":1,"result":{"userAgent":"fixture"}}'
echo '{"method":"remoteControl/status/changed","params":{"status":"disabled","serverName":"private","installationId":"private","environmentId":null}}'
read -r request
case "$request" in *'"initialized"'*) ;; *) exit 1 ;; esac
read -r request
case "$request" in *'"account/read"'*'"refreshToken":false'*) ;; *) exit 1 ;; esac
"#;
const CHALLENGE: &str = r#"
echo '{"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}'
read -r request
case "$request" in *'"account/login/start"'*'"chatgptDeviceCode"'*) ;; *) exit 1 ;; esac
echo '{"id":3,"result":{"type":"chatgptDeviceCode","loginId":"pending","verificationUrl":"https://auth.openai.com/codex/device","userCode":"ABCD-1234"}}'
"#;
const COMPLETE: &str = r#"
echo '{"method":"account/login/completed","params":{"loginId":"pending","success":true,"error":null}}'
echo '{"method":"account/updated","params":{"authMode":"chatgpt"}}'
read -r request
case "$request" in *'"account/read"'*'"refreshToken":false'*) ;; *) exit 1 ;; esac
echo '{"id":4,"result":{"account":{"type":"chatgpt","email":"private"},"requiresOpenaiAuth":true}}'
"#;

#[tokio::test]
async fn confirmed_codex_login_only_reveals_the_approved_prompt() {
    let (f, _slot) = Fixture::supervised().await;
    let binary = f.script("codex", &[CODEX, CHALLENGE, COMPLETE].concat());
    let proposal = f.review(&binary).unwrap();
    let (_cancel, rx) = oneshot::channel();
    assert!(proposal.login(rx, |_| panic!()).await.is_err());
    proposal.connect().await.unwrap();
    let policy = f.data.read_policy("providers.json").unwrap();
    let (_cancel, rx) = oneshot::channel();
    let mut prompted = false;
    proposal
        .clone()
        .login(rx, |pending| {
            prompted = true;
            assert_eq!(
                serde_json::to_value(pending).unwrap(),
                serde_json::json!({
                    "url":"https://auth.openai.com/codex/device","code":"ABCD-1234"
                })
            );
        })
        .await
        .unwrap();
    assert!(prompted);
    assert_eq!(f.data.read_policy("providers.json").unwrap(), policy);
}

#[tokio::test]
async fn codex_keeps_existing_identity_and_rejects_changed_binding() {
    let (f, _slot) = Fixture::supervised().await;
    let already = r#"
echo '{"id":2,"result":{"account":{"type":"chatgpt","email":"private"},"requiresOpenaiAuth":true}}'
if read -r unwanted; then touch "$0-switched"; exit 1; fi
"#;
    let binary = f.script("codex", &[CODEX, already].concat());
    let proposal = f.review(&binary).unwrap();
    proposal.connect().await.unwrap();
    let (_cancel, rx) = oneshot::channel();
    proposal.login(rx, |_| panic!()).await.unwrap();
    assert!(!f.root.path().join("codex-switched").exists());
    fs::rename(&proposal.home, f.root.path().join("old-home")).unwrap();
    DataDir::create_new(&proposal.home).unwrap();
    let (_cancel, rx) = oneshot::channel();
    assert!(proposal.login(rx, |_| panic!()).await.is_err());
}

#[tokio::test]
async fn codex_cancellation_contacts_only_the_pending_attempt() {
    let (f, _slot) = Fixture::supervised().await;
    let wait = r#"
read -r request
case "$request" in *'"account/login/cancel"'*'"loginId":"pending"'*) ;; *) exit 1 ;; esac
touch "$0-cancelled"
echo '{"method":"account/login/completed","params":{"loginId":"pending","success":false,"error":"private"}}'
"#;
    let binary = f.script("codex", &[CODEX, CHALLENGE, wait].concat());
    let proposal = f.review(&binary).unwrap();
    proposal.connect().await.unwrap();
    let (cancel, rx) = oneshot::channel();
    let failure = proposal
        .login(rx, |_| cancel.send(()).unwrap())
        .await
        .unwrap_err();
    assert!(!failure.message.contains("private"));
    assert!(f.root.path().join("codex-cancelled").is_file());

    fs::remove_file(f.root.path().join("codex-cancelled")).unwrap();
    let (_cancel, rx) = oneshot::channel();
    let failure = proposal
        .login_with_timeout(rx, |_| (), std::time::Duration::from_secs(1))
        .await
        .unwrap_err();
    assert!(failure.message.contains("timed out"), "{}", failure.message);
    assert!(f.root.path().join("codex-cancelled").is_file());
}

#[tokio::test]
async fn codex_rejects_spoofed_challenges_and_false_completions() {
    for (challenge, complete, expected_prompt) in [
        (
            CHALLENGE.replace("auth.openai.com", "auth.openai.com.invalid"),
            COMPLETE.to_owned(),
            false,
        ),
        (
            CHALLENGE.replace("ABCD-1234", "private"),
            COMPLETE.to_owned(),
            false,
        ),
        (
            CHALLENGE.to_owned(),
            COMPLETE.replace("pending", "different"),
            true,
        ),
        (
            CHALLENGE.to_owned(),
            COMPLETE.replace(r#""success":true"#, r#""success":false"#),
            true,
        ),
        (
            CHALLENGE.to_owned(),
            COMPLETE.replace(r#""type":"chatgpt""#, r#""type":"apiKey""#),
            true,
        ),
    ] {
        let (f, _slot) = Fixture::supervised().await;
        let binary = f.script("codex", &[CODEX, &challenge, &complete].concat());
        let proposal = f.review(&binary).unwrap();
        proposal.connect().await.unwrap();
        let (_cancel, rx) = oneshot::channel();
        let mut prompted = false;
        let error = proposal.login(rx, |_| prompted = true).await.unwrap_err();
        assert_eq!(prompted, expected_prompt);
        assert!(!error.message.contains("private"));
    }
}

const AGY: &str = r#"
if [ "$1" = "--version" ]; then echo '1.6.4'; exit; fi
test "$*" = "acp --process-per-session --sandbox --disable-telemetry"
read -r request
case "$request" in *'"initialize"'*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"list":{}}},"authMethods":[{"id":"oauth-personal","name":"Continue with Google"}]}}'
read -r request
case "$request" in *'"session/list"'*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"authentication required"}}'
read -r request
case "$request" in *'"authenticate"'*'"methodId":"oauth-personal"'*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":3,"result":{}}'
"#;

#[tokio::test]
async fn antigravity_requires_advertised_agent_signin_and_correlated_result() {
    for (script, success, prompted) in [
        (AGY.to_owned(), true, true),
        (
            AGY.replace(
                r#""error":{"code":-32000,"message":"authentication required"}"#,
                r#""result":{"sessions":[]}"#,
            ),
            false,
            false,
        ),
        (
            AGY.replace("oauth-personal", "gemini-api-key"),
            false,
            false,
        ),
        (
            AGY.replace(
                r#""name":"Continue"#,
                r#""type":"terminal","name":"Continue"#,
            ),
            false,
            false,
        ),
        (AGY.replace(r#""id":3"#, r#""id":404"#), false, true),
    ] {
        let (f, _slot) = Fixture::supervised().await;
        let binary = f.script("agy", &script);
        let proposal = review(
            f.data.path(),
            ProfileId::new("google").unwrap(),
            Harness::Antigravity,
            binary,
            f.workspace.clone(),
            None,
            None,
        )
        .unwrap();
        proposal.connect().await.unwrap();
        let (_cancel, rx) = oneshot::channel();
        let mut browser = false;
        let result = proposal
            .login(rx, |prompt| {
                assert!(prompt.url.is_none() && prompt.code.is_none());
                browser = true;
            })
            .await;
        assert_eq!(result.is_ok(), success);
        assert_eq!(browser, prompted);
    }
}

#[tokio::test]
async fn antigravity_uses_advertised_status_and_requires_final_confirmation() {
    let script = r#"
if [ "$1" = "--version" ]; then echo '1.6.4'; exit; fi
read -r request
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"auth":{"status":{}}},"authMethods":[{"id":"oauth-personal","type":"agent","name":"Google"}]}}'
read -r request
case "$request" in *'"auth/status"'*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":2,"result":{"state":"unauthenticated"}}'
read -r request
case "$request" in *'"authenticate"'*'"methodId":"oauth-personal"'*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":3,"result":{}}'
read -r request
case "$request" in *'"auth/status"'*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":4,"result":{"state":"authenticated"}}'
"#;
    for (body, success) in [
        (script.to_owned(), true),
        (
            script.replace(r#""state":"authenticated""#, r#""state":"unknown""#),
            false,
        ),
    ] {
        let (f, _slot) = Fixture::supervised().await;
        let binary = f.script("agy", &body);
        let proposal = review(
            f.data.path(),
            ProfileId::new("google").unwrap(),
            Harness::Antigravity,
            binary,
            f.workspace.clone(),
            None,
            None,
        )
        .unwrap();
        proposal.connect().await.unwrap();
        let (_cancel, rx) = oneshot::channel();
        assert_eq!(proposal.login(rx, |_| ()).await.is_ok(), success);
    }
}
