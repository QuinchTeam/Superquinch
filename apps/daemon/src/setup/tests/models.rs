use super::*;
use crate::setup::ModelCatalog;

// Synthetic stdio only. The program rejects any additional request, including
// login, thread listing, thread creation or a turn.
const SERVER: &str = r#"
if [ "$1" = "--version" ]; then echo 'codex-cli 0.169.0'; exit; fi
test "$1" = app-server
test "$HOME" = "$CODEX_HOME"
test "$PWD" = "$(dirname "$0")/project"
case "$*" in *'--strict-config'*'cli_auth_credentials_store="file"'*'features.hooks=false'*) ;; *) exit 1 ;; esac
read -r request
case "$request" in *'"initialize"'*'"explicitGatewayOauth":true'*) ;; *) exit 1 ;; esac
echo '{"id":1,"result":{"userAgent":"fixture"}}'
echo '{"method":"remoteControl/status/changed","params":{"status":"disabled","serverName":"private","installationId":"private","environmentId":null}}'
read -r request
case "$request" in *'"initialized"'*) ;; *) exit 1 ;; esac
read -r request
case "$request" in *'"account/read"'*'"refreshToken":false'*) ;; *) exit 1 ;; esac
echo '{"id":2,"result":{"requiresOpenaiAuth":true,"account":{"type":"chatgpt","email":"private"}}}'
read -r request
case "$request" in *'"account/gatewayOAuth/read"'*) ;; *) exit 1 ;; esac
echo '{"id":3,"result":{"required":false,"providerId":"openai","providerName":"OpenAI"}}'
read -r request
case "$request" in *'"model/list"'*'"includeHidden":false'*) ;; *) exit 1 ;; esac
echo '{"id":4,"result":{"data":[{"id":"internal","model":"test-1.0","hidden":false,"isDefault":true,"description":"private","supportedReasoningEfforts":[{"reasoningEffort":"high","description":"private"}],"defaultReasoningEffort":"high","serviceTiers":[{"id":"priority","name":"private"}]}],"nextCursor":"opaque"}}'
read -r request
case "$request" in *'"model/list"'*'"cursor":"opaque"'*) ;; *) exit 1 ;; esac
echo '{"id":5,"result":{"data":[],"nextCursor":null}}'
if read -r unwanted; then exit 1; fi
touch "$0-finished"
"#;

#[tokio::test]
async fn catalog_is_bound_to_the_approved_account_and_only_returns_picker_fields() {
    let (f, _slot) = Fixture::supervised().await;
    let name = ProfileId::new("work").unwrap();
    let binary = f.script("codex", SERVER);
    let review = f.review(&binary).unwrap();
    assert!(ModelCatalog::prepare(&f.data, &name, Harness::Codex).is_err());
    review.connect().await.unwrap();
    let policy = f.data.read_policy("providers.json").unwrap();
    let catalog = ModelCatalog::prepare(&f.data, &name, Harness::Codex).unwrap();
    assert!(ModelCatalog::prepare(&f.data, &name, Harness::Codex).is_err());
    let models = catalog.list().await.unwrap();
    assert_eq!(
        serde_json::to_value(models).unwrap(),
        serde_json::json!([{
            "id":"test-1.0","efforts":["high"],"default_effort":"high","tiers":["priority"],"is_default":true
        }])
    );
    assert!(f.root.path().join("codex-finished").is_file());
    assert_eq!(f.data.read_policy("providers.json").unwrap(), policy);
    let catalog = ModelCatalog::prepare(&f.data, &name, Harness::Codex).unwrap();
    fs::rename(&review.home, f.root.path().join("replaced")).unwrap();
    DataDir::create_new(&review.home).unwrap();
    assert!(catalog.list().await.is_err());
}

#[tokio::test]
async fn discovery_rejects_unsupported_accounts_private_labels_and_late_failures() {
    let secret = ["sk-", &"x".repeat(20)].concat();
    for server in [
        SERVER.replace("chatgpt", "apiKey"),
        SERVER.replace("test-1.0", &secret),
        SERVER.replace(r#""id":4"#, r#""id":7,"id":4"#),
        SERVER.replace(r#"touch "$0-finished""#, "exit 2"),
        SERVER.replace(r#"touch "$0-finished""#, r#"touch "$HOME/config.toml""#),
    ] {
        let (f, _slot) = Fixture::supervised().await;
        let review = f.review(&f.script("codex", &server)).unwrap();
        review.connect().await.unwrap();
        let catalog = ModelCatalog::prepare(&f.data, &review.name, Harness::Codex).unwrap();
        let error = catalog.list().await.unwrap_err();
        assert!(!error.message.contains("private"));
        assert!(!error.message.contains(&secret));
        assert!(!error.message.contains(&review.home.display().to_string()));
    }
}

#[tokio::test]
async fn stalled_discovery_reaps_the_peer_and_releases_the_policy_lock() {
    use std::time::Duration;
    let (f, _slot) = Fixture::supervised().await;
    let server = r#"
if [ "$1" = "--version" ]; then echo 'codex-cli 0.169.0'; exit; fi
echo "$$" > "$0-pid"
read -r init
read -r stalled
"#;
    let review = f.review(&f.script("codex", server)).unwrap();
    review.connect().await.unwrap();
    let catalog = ModelCatalog::prepare(&f.data, &review.name, Harness::Codex).unwrap();
    assert!(
        catalog
            .list_with_timeout(Duration::from_secs(1))
            .await
            .is_err()
    );
    let pid = fs::read_to_string(f.root.path().join("codex-pid")).unwrap();
    let pid = pid.trim().parse::<u32>().unwrap();
    assert_ne!(pid, 0);
    #[cfg(target_os = "linux")]
    assert!(!Path::new("/proc").join(pid.to_string()).exists());
    assert!(ModelCatalog::prepare(&f.data, &review.name, Harness::Codex).is_ok());
}

const GOOGLE: &str = r#"
if [ "$1" = "--version" ]; then echo '1.6.4'; exit; fi
test "$*" = 'acp --process-per-session --sandbox --disable-telemetry'
read -r request
case "$request" in *'"initialize"'*) ;; *) exit 11 ;; esac
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"close":{}}}}}'
read -r request
case "$request" in *'session/new'*'"mcpServers":[]'*) ;; *) exit 12 ;; esac
echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"temporary","configOptions":[{"id":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"}]},{"id":"model","type":"select","currentValue":"sample","options":[{"value":"sample","name":"Private model title"}]},{"id":"thought_level","type":"select","currentValue":"Low","options":[{"value":"Low","name":"Private effort title"}]}]}}'
read -r request
case "$request" in *'session/close'*'"sessionId":"temporary"'*) ;; *) exit 13 ;; esac
echo '{"jsonrpc":"2.0","id":4,"result":{}}'
if read -r unexpected; then exit 14; fi
touch "$0-finished"
"#;

#[tokio::test]
async fn an_antigravity_lookup_is_explicit_scoped_and_closes_before_returning_choices() {
    let (f, _slot) = Fixture::supervised().await;
    let proposal = review(
        f.data.path(),
        ProfileId::new("google").unwrap(),
        Harness::Antigravity,
        f.script("agy", GOOGLE),
        f.workspace.clone(),
        None,
        None,
    )
    .unwrap();
    proposal.connect().await.unwrap();
    assert!(ModelCatalog::prepare(&f.data, &proposal.name, Harness::Codex).is_err());
    assert!(ModelCatalog::prepare(&f.data, &proposal.name, Harness::Claude).is_err());
    let catalog = ModelCatalog::prepare(&f.data, &proposal.name, Harness::Antigravity).unwrap();
    let models = catalog.list().await.unwrap();
    assert_eq!(
        serde_json::to_value(models).unwrap(),
        serde_json::json!([{
            "id":"sample","is_default":true,"efforts":["low"],"default_effort":"low","tiers":[],
        }])
    );
    assert!(f.root.path().join("agy-finished").is_file());
}
