//! The webview supplies only a store-local label. Neither the private account
//! nor a catalog response is trusted without the original service binding.
use super::Host;
use superquinch_client::request;
use superquinch_core::ProfileId;
use superquinch_daemon::setup::ModelCatalog;
use superquinch_ipc::DataDir;
use superquinch_protocol::{Call, Harness, Reply};

pub use superquinch_daemon::setup::ModelChoice;

const FAILED: &str =
    "Could not verify this harness account. Check the local service and saved connection.";

async fn verify(data: &DataDir, profile: &ProfileId, expected: Harness) -> Result<(), String> {
    let call = Call::VerifyProfile {
        profile: profile.clone(),
    };
    match request(data, call).await {
        Ok(Reply::Registered {
            provider,
            profile: registered,
        }) if provider == expected.name() && &registered == profile => Ok(()),
        _ => Err(FAILED.into()),
    }
}

impl Host {
    /// Only the explicit model picker action opens this supervised connection.
    pub async fn harness_models(
        &self,
        profile: String,
        provider: Harness,
    ) -> Result<Vec<ModelChoice>, String> {
        let profile = ProfileId::new(profile).map_err(|_| "Choose a saved account.")?;
        let data = DataDir::existing(self.path()?).map_err(|_| FAILED)?;
        let (dir, name) = (data.clone(), profile.clone());
        let catalog =
            tokio::task::spawn_blocking(move || ModelCatalog::prepare(&dir, &name, provider))
                .await
                .map_err(|_| FAILED)?
                .map_err(|error| error.message)?;
        verify(&data, &profile, provider).await?;
        let models = catalog.list().await.map_err(|error| error.message)?;
        verify(&data, &profile, provider).await?;
        Ok(models)
    }
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn registration_is_checked_before_even_a_version_probe() {
    use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
    use superquinch_daemon::setup::review_account;
    use superquinch_ipc::Listener;
    use superquinch_protocol::{
        Harness, Incoming, Outcome, Response, decode, read_frame, write_frame,
    };
    use tokio::io::BufReader;

    let root = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap();
    let data = DataDir::create_new(&root.path().join("state")).unwrap();
    let host = Host::new(Some(data.path().to_owned()));
    let binary = root.path().join("codex");
    fs::write(
        &binary,
        "#!/bin/sh\ntouch \"$0-ran\"\necho 'codex-cli 0.169.0'\n",
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let profile = ProfileId::new("work").unwrap();
    let review = review_account(data.path(), profile.clone(), Harness::Codex, binary).unwrap();
    review.connect().await.unwrap();
    let marker = root.path().join("codex-ran");
    fs::remove_file(&marker).unwrap();
    assert!(
        host.harness_models("../work".into(), Harness::Codex)
            .await
            .is_err()
    );
    let mut listener = Listener::bind(&data).unwrap();
    let peer = async {
        let mut stream = BufReader::new(listener.accept().await.unwrap());
        let bytes = read_frame(&mut stream).await.unwrap().unwrap();
        let Incoming::Request(request) = decode(&bytes) else {
            panic!("expected verification");
        };
        assert_eq!(
            request.call,
            Call::VerifyProfile {
                profile: profile.clone()
            }
        );
        let response = Response::new(
            request.id,
            Outcome::Result(Reply::Registered {
                profile,
                provider: "antigravity".into(),
            }),
        );
        write_frame(stream.get_mut(), &response).await.unwrap();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(host.harness_models("work".into(), Harness::Codex), peer)
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap_err(), FAILED);
    assert!(!marker.exists());
}
