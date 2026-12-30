//! Native folder grants. A private file holds the path and identities. Only
//! its digest enters the chat request and the durable projection.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use superquinch_ipc::{DataDir, directory_identity};
use superquinch_protocol::{ChatScope, Fault, RequestKey};

use crate::{policy, projection::workspace};

const PREFIX: &str = "superquinch-chat-";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    nonce: RequestKey,
    store: [u64; 2],
    path: PathBuf,
    identity: [u64; 2],
    scratch: bool,
}

fn denied() -> Fault {
    Fault::new(
        -32012,
        "Chat folder missing, unsafe or changed. Choose a trusted project outside private accounts, service data and managed checkouts",
    )
}

fn filename(scope: &ChatScope) -> String {
    format!("chat-{scope}.json")
}

fn digest(bytes: &[u8]) -> ChatScope {
    ChatScope::from_digest(Sha256::digest(bytes).into())
}

fn scratch_path(data: &Path, nonce: RequestKey) -> Result<PathBuf, Fault> {
    Ok(data
        .parent()
        .ok_or_else(denied)?
        .join(format!("{PREFIX}{nonce}")))
}

fn managed_directory(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            [
                PREFIX,
                "superquinch-base-",
                "superquinch-codex-",
                "superquinch-claude-",
                "superquinch-antigravity-",
            ]
            .iter()
            .any(|prefix| {
                name.strip_prefix(prefix)
                    .is_some_and(|id| id.parse::<RequestKey>().is_ok())
            })
        })
}

fn check(dir: &DataDir, grant: &Grant) -> Result<(), Fault> {
    let data = policy::directory(dir.path())?;
    let path = &grant.path;
    super::visible(path)?;
    super::dedicated(path).map_err(|_| denied())?;
    if directory_identity(&data).map_err(|_| denied())? != grant.store
        || directory_identity(path).map_err(|_| denied())? != grant.identity
        || policy::directory(path)? != *path
        || !policy::disjoint(&data, path)
        || [".claude", ".codex", ".gemini", ".antigravity"]
            .iter()
            .any(|name| !policy::absent(&path.join(name)))
    {
        return Err(denied());
    }
    if grant.scratch {
        if *path != scratch_path(&data, grant.nonce)? || !policy::absent(&path.join(".git")) {
            return Err(denied());
        }
        DataDir::existing(path).map_err(|_| denied())?;
    } else if path.ancestors().any(managed_directory) {
        return Err(denied());
    }
    policy::Profile::tool_exclusions(dir.path(), path)?;
    workspace::check_chat_folder(dir, path).map_err(|_| denied())?;
    dir.revalidate().map_err(|_| denied())
}

/// Native picker evidence. No path is persisted for a direct Claude launch.
/// Each new team chat gets its own fresh grant, even on repeated selection.
#[derive(Clone)]
pub struct Selection {
    grant: Grant,
    source: Option<ChatScope>,
}

impl Selection {
    /// Capture both identities immediately, before showing the path in the UI.
    pub fn new(data: &Path, path: &Path) -> Result<Self, Fault> {
        super::visible(path)?;
        let grant = Grant {
            nonce: RequestKey::generate(),
            store: directory_identity(data).map_err(|_| denied())?,
            identity: directory_identity(path).map_err(|_| denied())?,
            path: policy::directory(path)?,
            scratch: false,
        };
        check(&DataDir::existing(data).map_err(|_| denied())?, &grant)?;
        Ok(Self {
            grant,
            source: None,
        })
    }

    /// Only an explicit project may be shared with a separate terminal.
    pub fn from_chat(data: &Path, scope: &ChatScope) -> Result<Self, Fault> {
        let grant = load(data, scope)?;
        if grant.scratch {
            return Err(denied());
        }
        Ok(Self {
            grant,
            source: Some(*scope),
        })
    }

    pub(super) fn resolve(&self, data: &Path) -> Result<PathBuf, Fault> {
        if let Some(scope) = self.source {
            return resolve(data, &scope);
        }
        check(&DataDir::existing(data).map_err(|_| denied())?, &self.grant)?;
        Ok(self.grant.path.clone())
    }

    /// Bind a fresh chat to a picker result. Existing rooms cannot delegate
    /// their own grants to a new chat.
    pub fn publish(&self, data: &Path) -> Result<ChatScope, Fault> {
        if self.source.is_some() {
            return Err(denied());
        }
        let dir = DataDir::existing(data).map_err(|_| denied())?;
        publish(
            &dir,
            &Grant {
                nonce: RequestKey::generate(),
                ..self.grant.clone()
            },
        )
    }
}

/// Authorize a native selection or create a fresh owner-only scratch directory.
/// Call on a blocking thread after the operator has chosen the folder.
pub fn grant(data: &Path, project: Option<&Path>) -> Result<ChatScope, Fault> {
    if let Some(path) = project {
        return Selection::new(data, path)?.publish(data);
    }
    let dir = DataDir::existing(data).map_err(|_| denied())?;
    let data = policy::directory(data)?;
    let nonce = RequestKey::generate();
    let path = scratch_path(&data, nonce)?;
    let created = DataDir::create_new(&path).map_err(|_| denied())?;
    let identity = directory_identity(&path).map_err(|_| denied())?;
    created.revalidate().map_err(|_| denied())?;
    let grant = Grant {
        nonce,
        store: directory_identity(&data).map_err(|_| denied())?,
        identity,
        path,
        scratch: true,
    };
    publish(&dir, &grant).inspect_err(|_| {
        // Never recurse into a failed selection or remove an existing project.
        if directory_identity(&grant.path).ok() == Some(identity) {
            let _ = std::fs::remove_dir(&grant.path);
        }
    })
}

fn publish(dir: &DataDir, grant: &Grant) -> Result<ChatScope, Fault> {
    check(dir, grant)?;
    let bytes = serde_json::to_vec(grant).map_err(|_| denied())?;
    let scope = digest(&bytes);
    let mut staged = tempfile::Builder::new()
        .prefix("chat-stage-")
        .tempfile_in(dir.path())
        .map_err(|_| denied())?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|_| denied())?;
    dir.revalidate().map_err(|_| denied())?;
    staged
        .persist_noclobber(dir.path().join(filename(&scope)))
        .map_err(|_| denied())?;
    #[cfg(unix)]
    std::fs::File::open(dir.path())
        .and_then(|folder| folder.sync_all())
        .map_err(|_| denied())?;
    resolve(dir.path(), &scope)?;
    Ok(scope)
}

/// Recheck the private grant, its store and the exact directory before each
/// use. Missing files and replaced directories never select a fallback project.
pub fn resolve(data: &Path, scope: &ChatScope) -> Result<PathBuf, Fault> {
    Ok(load(data, scope)?.path)
}

/// Resolve a display name without revealing app-managed scratch paths.
pub fn selected_folder(data: &Path, scope: &ChatScope) -> Result<Option<PathBuf>, Fault> {
    let grant = load(data, scope)?;
    Ok((!grant.scratch).then_some(grant.path))
}

fn load(data: &Path, scope: &ChatScope) -> Result<Grant, Fault> {
    let dir = DataDir::existing(data).map_err(|_| denied())?;
    let bytes = dir.read_policy(&filename(scope)).map_err(|_| denied())?;
    if &digest(&bytes) != scope {
        return Err(denied());
    }
    let grant: Grant = serde_json::from_slice(&bytes).map_err(|_| denied())?;
    check(&dir, &grant)?;
    Ok(grant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn root() -> (tempfile::TempDir, PathBuf) {
        let mut builder = tempfile::Builder::new();
        builder.prefix("sq-folder-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let root = builder
            .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
            .unwrap();
        let data = root.path().join("private");
        DataDir::create_new(&data).unwrap();
        (root, data)
    }

    fn private(data: &Path, name: &str, content: &serde_json::Value) {
        let mut file = tempfile::NamedTempFile::new_in(data).unwrap();
        serde_json::to_writer(&mut file, content).unwrap();
        file.persist_noclobber(data.join(name)).unwrap();
    }

    #[test]
    fn a_selection_is_ephemeral_until_chat_creation_and_checks_the_original_directory() {
        let (root, data) = root();
        let path = root.path().join("project");
        fs::create_dir(&path).unwrap();
        let selection = Selection::new(&data, &path).unwrap();
        assert_eq!(selection.resolve(&data).unwrap(), path);
        assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
        let scope = selection.publish(&data).unwrap();
        assert_ne!(selection.publish(&data).unwrap(), scope);
        let same = Selection::from_chat(&data, &scope).unwrap();
        assert_eq!(same.resolve(&data).unwrap(), path);
        assert!(same.publish(&data).is_err());
        fs::remove_file(data.join(filename(&scope))).unwrap();
        assert!(same.resolve(&data).is_err());
        fs::rename(&path, root.path().join("original")).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(selection.publish(&data).is_err());
        assert!(selection.resolve(&data).is_err());
    }

    #[test]
    fn scratch_is_private_distinct_and_cannot_be_selected_by_another_chat() {
        let (_root, data) = root();
        let a = grant(&data, None).unwrap();
        let b = grant(&data, None).unwrap();
        let path = resolve(&data, &a).unwrap();
        assert_ne!(path, resolve(&data, &b).unwrap());
        assert_eq!(path.parent(), data.parent());
        assert!(DataDir::existing(&path).is_ok());
        assert!(grant(&data, Some(&path)).is_err());
        fs::create_dir(path.join("child")).unwrap();
        assert!(grant(&data, Some(&path.join("child"))).is_err());
        fs::create_dir(path.join(".codex")).unwrap();
        assert!(resolve(&data, &a).is_err());
        assert!(resolve(&data, &b).is_ok());
    }

    #[test]
    fn replaced_directory_and_modified_or_transplanted_grants_are_refused() {
        let (root, data) = root();
        let project = root.path().join("trusted project");
        fs::create_dir(&project).unwrap();
        let scope = grant(&data, Some(&project)).unwrap();
        let second = grant(&data, Some(&project)).unwrap();
        assert_ne!(scope, second);
        assert_eq!(resolve(&data, &scope).unwrap(), project);
        let other = root.path().join("other");
        DataDir::create_new(&other).unwrap();
        let name = filename(&scope);
        fs::copy(data.join(&name), other.join(&name)).unwrap();
        assert!(resolve(&other, &scope).is_err());
        fs::write(
            data.join(name),
            fs::read(data.join(filename(&second))).unwrap(),
        )
        .unwrap();
        assert!(resolve(&data, &scope).is_err());
        fs::rename(&project, root.path().join("old")).unwrap();
        fs::create_dir(&project).unwrap();
        assert!(resolve(&data, &second).is_err());
    }

    #[test]
    fn projects_cannot_overlap_accounts_the_store_or_managed_checkouts() {
        let (root, data) = root();
        let home = root.path().join("home");
        let work = root.path().join("work");
        let keys = root.path().join("key-files");
        let managed = root.path().join("managed");
        let checkout = managed.join("owned");
        for path in [&home, &work, &keys, &managed, &checkout] {
            DataDir::create_new(path).unwrap();
        }
        let prior = grant(&data, Some(&checkout)).unwrap();
        private(
            &data,
            "providers.json",
            &json!({"profiles":[{
                "name":"operator","provider":"claude","binary":root.path().join("binary"),
                "home":home,"workspace":work,"trusted":true,
                "claude_key_file":keys.join("anthropic-api-key.txt")
            }]}),
        );
        private(
            &data,
            "workspaces.json",
            &json!({"repositories":[{
                "name":"repo","root":work,"managed_root":managed,"profiles":["operator"],
                "trusted":true,"checks":[],"max_corrections":0,"elapsed_ms":100
            }]}),
        );
        for path in [root.path(), &data, &home, &keys, &managed, &checkout] {
            assert!(grant(&data, Some(path)).is_err());
        }
        assert!(resolve(&data, &prior).is_err());
        assert!(grant(&data, Some(&work)).is_ok());
        fs::create_dir(work.join(".claude")).unwrap();
        assert!(grant(&data, Some(&work)).is_err());
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&work, &link).unwrap();
            assert!(grant(&data, Some(&link)).is_err());
        }
    }
}
