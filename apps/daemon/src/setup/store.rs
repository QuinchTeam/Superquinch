//! Owner-private profile publication. Serialize cooperating desktop writers,
//! re-read the reviewed bytes under the lock and stage in the same directory.

use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
};

use serde_json::{Value, json};

use super::*;

const POLICY: &str = "providers.json";
const LOCK: &str = "providers.lock";

pub(super) fn unsafe_policy() -> Fault {
    Fault::new(
        -32012,
        "Check that the store and providers.json are private, outside repositories and contain only trusted profiles",
    )
}

fn write_failed() -> Fault {
    Fault::new(
        -32012,
        "Could not save the private provider policy. Check store permissions and review the connection again",
    )
}

fn read(dir: &DataDir) -> Result<Option<Vec<u8>>, Fault> {
    match dir.read_policy(POLICY) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            dir.validate_file(POLICY).map_err(|_| unsafe_policy())?;
            Ok(None)
        }
        Err(_) => Err(unsafe_policy()),
    }
}

pub(super) fn catalog(dir: &DataDir) -> Result<(Config, Option<Vec<u8>>), Fault> {
    let source = read(dir)?;
    let config: Config = match &source {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|_| unsafe_policy())?,
        None => Config { profiles: vec![] },
    };
    for profile in &config.profiles {
        visible(&profile.binary)?;
        visible(&profile.workspace)?;
        visible(&profile.home)?;
        if let Some(path) = &profile.claude_key_file {
            visible(path)?;
        }
        dedicated(&profile.home)?;
    }
    config.exclusions(dir.path())?;
    Ok((config, source))
}

pub(super) struct PolicyGuard(File);

impl Drop for PolicyGuard {
    fn drop(&mut self) {
        // A concurrent fork can share the file description until exec. Release
        // the lock here so a retry need not wait for the last descriptor to close.
        let _ = self.0.unlock();
    }
}

pub(super) fn lock(dir: &DataDir) -> Result<PolicyGuard, Fault> {
    dir.validate_file(LOCK).map_err(|_| unsafe_policy())?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(dir.path().join(LOCK)) {
        Ok(_) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(write_failed()),
    }
    let file = dir.open_private(LOCK).map_err(|_| unsafe_policy())?;
    file.try_lock().map_err(|_| {
        Fault::new(
            -32012,
            "Another desktop connection is in progress. Try again when it finishes",
        )
    })?;
    Ok(PolicyGuard(file))
}

impl Review {
    fn profile(&self) -> Profile {
        Profile {
            name: self.name.clone(),
            provider: self.provider,
            binary: self.binary.clone(),
            workspace: self.workspace.clone(),
            home: self.home.clone(),
            trusted: true,
            approvals: self.approvals,
            sha256: Some(self.sha256.clone()),
            claude_key_file: self.claude_key_file.clone(),
            account: self.proof.account.clone(),
            scratch: false,
            excluded: Vec::new(),
        }
    }

    fn current(&self) -> Result<(), Fault> {
        if read(&self.proof.data)? != self.proof.source
            || directory_identity(&self.workspace).map_err(|_| changed())? != self.proof.workspace
        {
            return Err(changed());
        }
        match self.proof.home {
            Some(identity) => {
                DataDir::existing(&self.home).map_err(|_| unsafe_home())?;
                if directory_identity(&self.home).map_err(|_| changed())? != identity {
                    return Err(changed());
                }
            }
            None if !policy::absent(&self.home) => return Err(changed()),
            None => (),
        }
        let profile = self.profile();
        if key_identity(&profile)? != self.proof.key_file {
            return Err(changed());
        }
        profile.check_settings()
    }

    /// Run only after the user has approved all of the displayed values. The
    /// supervisor verifies the exact reviewed program again before the probe.
    /// Publish only after a successful version check and a fresh policy check.
    pub async fn connect(&self) -> Result<Connected, Fault> {
        let this = self.clone();
        let guard = tokio::task::spawn_blocking(move || {
            let guard = lock(&this.proof.data)?;
            this.current()?;
            Ok::<_, Fault>(guard)
        })
        .await
        .map_err(|_| Fault::internal())??;
        let version = policy::probe(self.provider, &self.proof.program).await?;
        let this = self.clone();
        let binding = tokio::task::spawn_blocking(move || {
            // Keep the lock until the blocking operation completes, including
            // when the window closes and drops the outer future.
            let _guard = guard;
            this.commit()
        })
        .await
        .map_err(|_| Fault::internal())??;
        if self.proof.connected.get_or_init(|| binding.clone()) != &binding {
            return Err(changed());
        }
        Ok(Connected {
            name: self.name.clone(),
            provider: self.provider,
            version,
            sha256: self.sha256.clone(),
        })
    }

    fn commit(&self) -> Result<Binding, Fault> {
        self.current()?;
        let dir = &self.proof.data;
        let profile = self.profile();
        let update = self.update(&profile)?;
        let home = if self.create_home {
            DataDir::create_new(&self.home).map_err(|_| unsafe_home())?
        } else {
            DataDir::existing(&self.home).map_err(|_| unsafe_home())?
        };
        let binding = profile.binding()?;
        let config: Config = serde_json::from_slice(&update).map_err(|_| unsafe_policy())?;
        let excluded = config.exclusions(dir.path())?;
        let program = Program::check_excluding(&self.binary, &self.workspace, &excluded)
            .map_err(|_| executable())?;
        if program.sha256() != self.proof.program.sha256()
            || program.binary() != self.resolved_binary
            || directory_identity(&self.workspace).map_err(|_| changed())? != self.proof.workspace
            || self
                .proof
                .home
                .is_some_and(|id| directory_identity(&self.home).ok() != Some(id))
        {
            return Err(changed());
        }
        // Revalidate the exact handle created above after the blocking hash.
        home.revalidate().map_err(|_| unsafe_home())?;
        profile.check_settings()?;
        if key_identity(&profile)? != self.proof.key_file || binding != profile.binding()? {
            return Err(changed());
        }
        if self.proof.source.as_deref() != Some(update.as_slice()) {
            self.publish(&update)?;
        }
        if read(dir)?.as_deref() != Some(update.as_slice())
            || Profile::configured(dir.path(), &self.name)?.binding()? != binding
        {
            return Err(changed());
        }
        Ok(binding)
    }

    // Parse only bytes already validated by the strict schema. Retain missing
    // optional properties and all unrelated entries exactly as JSON values.
    fn update(&self, profile: &Profile) -> Result<Vec<u8>, Fault> {
        let mut document: Value = match &self.proof.source {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|_| unsafe_policy())?,
            None => json!({"profiles":[]}),
        };
        let profiles = document["profiles"]
            .as_array_mut()
            .ok_or_else(unsafe_policy)?;
        if self.existing {
            let row = profiles
                .iter_mut()
                .find(|p| p["name"] == self.name.to_string())
                .ok_or_else(changed)?;
            if !row["sha256"].is_null() {
                return self.proof.source.clone().ok_or_else(changed);
            }
            row["sha256"] = json!(self.sha256);
        } else {
            profiles.push(serde_json::to_value(profile).map_err(|_| unsafe_policy())?);
        }
        let bytes = serde_json::to_vec(&document).map_err(|_| unsafe_policy())?;
        if bytes.len() > 65536 {
            return Err(Fault::new(
                -32012,
                "The private provider policy exceeds the 64 KiB store limit",
            ));
        }
        Ok(bytes)
    }

    fn publish(&self, bytes: &[u8]) -> Result<(), Fault> {
        let dir = &self.proof.data;
        let mut file = tempfile::Builder::new()
            .prefix("providers-stage-")
            .tempfile_in(dir.path())
            .map_err(|_| write_failed())?;
        file.write_all(bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| write_failed())?;
        let stage = file.into_temp_path();
        let name = stage
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(write_failed)?;
        dir.validate_file(name).map_err(|_| unsafe_policy())?;
        if read(dir)? != self.proof.source {
            return Err(changed());
        }
        let target = dir.path().join(POLICY);
        if self.proof.source.is_none() {
            stage
                .persist_noclobber(target)
                .map_err(|_| write_failed())?;
        } else {
            stage.persist(target).map_err(|_| write_failed())?;
        }
        // The policy already names the directories even if the sync fails.
        if let Some(reservation) = &self.proof.reservation {
            reservation.keep();
        }
        #[cfg(unix)]
        File::open(dir.path())
            .and_then(|dir| dir.sync_all())
            .map_err(|_| write_failed())?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[test]
fn an_inherited_descriptor_cannot_delay_the_next_login() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let data = DataDir::create_new(&parent.path().canonicalize().unwrap().join("private")).unwrap();
    let guard = lock(&data).unwrap();
    // A concurrent process spawn can temporarily hold a duplicate until exec.
    let inherited = guard.0.try_clone().unwrap();
    assert!(lock(&data).is_err());
    drop(guard);
    let next = lock(&data).unwrap();
    drop(inherited);
    assert!(lock(&data).is_err());
    drop(next);
    assert!(lock(&data).is_ok());
}
