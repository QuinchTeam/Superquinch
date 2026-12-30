use unicase::UniCase;
use unicode_normalization::UnicodeNormalization;

use crate::Error;

pub(super) fn normalize(path: &str) -> Result<String, Error> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let folded = UniCase::new(path.nfkc().collect::<String>()).to_folded_case();
    if path.len() > 1024
        || folded.len() > 1024
        || folded.split('/').any(|part| {
            part.is_empty()
                || part.len() > 255
                || part.ends_with(['.', ' '])
                || part.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                || part.chars().any(char::is_control)
                || matches!(part, ".git" | ".gitmodules" | "git~1" | ".git~1")
        })
    {
        return Err(Error::UnsafePath);
    }
    Ok(folded)
}

fn covers(root: &str, path: &str) -> bool {
    root == path || path.strip_prefix(root).is_some_and(|s| s.starts_with('/'))
}

fn overlap(a: &str, b: &str) -> bool {
    covers(a, b) || covers(b, a)
}

pub(super) fn checked(paths: &[String]) -> Result<Vec<String>, Error> {
    if !(1..=32).contains(&paths.len()) {
        return Err(Error::InvalidReservation);
    }
    let mut claims = Vec::<String>::new();
    for path in paths {
        let key = normalize(path)?;
        if claims.iter().any(|other| overlap(other, &key)) {
            return Err(Error::Conflict);
        }
        claims.push(key);
    }
    Ok(claims)
}

/// Validate two claim sets and detect exact or ancestor overlap using Unicode
/// normalization and case folding. This comparison never opens a filesystem path.
pub fn claims_conflict(a: &[String], b: &[String]) -> Result<bool, Error> {
    let a = checked(a)?;
    let b = checked(b)?;
    Ok(a.iter()
        .any(|left| b.iter().any(|right| overlap(left, right))))
}

#[cfg(unix)]
pub(super) fn contains(claims: &[String], path: &str) -> Result<bool, Error> {
    let key = normalize(path)?;
    Ok(claims.iter().any(|claim| covers(claim, &key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_portable_and_collisions_cover_entire_components() {
        for (a, b) in [
            ("src/", "SRC/file"),
            ("src/foo", "src/foo/bar"),
            ("CAFÉ", "cafe\u{301}"),
            ("Straße", "STRASSE"),
            ("src/ＦＯＯ", "src/foo"),
        ] {
            assert!(claims_conflict(&[a.into()], &[b.into()]).unwrap());
            assert!(claims_conflict(&[b.into()], &[a.into()]).unwrap());
        }
        assert!(!claims_conflict(&["src".into()], &["src2".into()]).unwrap());
        for bad in [
            "",
            "/",
            ".",
            "..",
            "a/../b",
            "a//b",
            "a\\b",
            "c:/file",
            ".GiT/a",
            "Ａ/．．/secret",
            "file\nname",
            "file.",
            "file ",
            "*.rs",
        ] {
            assert!(checked(&[bad.into()]).is_err(), "{bad:?}");
        }
        assert_eq!(
            checked(&["src".into(), "SRC/foo".into()]),
            Err(Error::Conflict)
        );
        assert!(checked(&[]).is_err());
    }
}
