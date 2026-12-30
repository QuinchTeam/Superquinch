//! Incognito webviews do not retain local storage. Persist one preference
//! beside the private store. A renderer cannot choose a path or file contents.
use super::Host;
use std::io::{self, Write};
use superquinch_ipc::DataDir;

const NAME: &str = "desktop-theme";
const ERROR: &str = "Could not open the private theme preference.";

fn theme(value: &[u8]) -> Result<&'static str, String> {
    match value {
        b"dark" => Ok("dark"),
        b"light" => Ok("light"),
        _ => Err("Choose dark or light appearance.".into()),
    }
}

impl Host {
    pub fn appearance(&self, change: Option<String>) -> Result<&'static str, String> {
        let dir = DataDir::open(self.path()?).map_err(|_| ERROR)?;
        let old = match dir.read_policy(NAME) {
            Ok(bytes) => Some(theme(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return Err(ERROR.into()),
        };
        let Some(next) = change else {
            return Ok(old.unwrap_or("dark"));
        };
        let next = theme(next.as_bytes())?;
        if old != Some(next) {
            let mut pending = tempfile::NamedTempFile::new_in(dir.path()).map_err(|_| ERROR)?;
            pending.write_all(next.as_bytes()).map_err(|_| ERROR)?;
            pending.as_file().sync_all().map_err(|_| ERROR)?;
            dir.revalidate().map_err(|_| ERROR)?;
            let path = dir.path().join(NAME);
            if old.is_some() {
                dir.validate_file(NAME).map_err(|_| ERROR)?;
                pending.persist(&path).map_err(|_| ERROR)?;
            } else {
                pending.persist_noclobber(&path).map_err(|_| ERROR)?;
            }
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appearance_is_bounded_private_and_persistent() {
        let mut builder = tempfile::Builder::new();
        builder.prefix("sq-theme-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let tmp = builder
            .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
            .unwrap();
        let root = tmp.path().canonicalize().unwrap().join("data");
        let host = Host::new(Some(root.clone()));
        assert_eq!(host.appearance(None).unwrap(), "dark");
        assert!(host.appearance(Some("x".into())).is_err());
        assert_eq!(host.appearance(Some("light".into())).unwrap(), "light");
        let fresh = Host::new(Some(root));
        assert_eq!(fresh.appearance(None).unwrap(), "light");
        assert_eq!(fresh.appearance(Some("dark".into())).unwrap(), "dark");
        assert_eq!(host.appearance(None).unwrap(), "dark");
    }
}
