use alloc::string::String;
use core::fmt;
use core::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

macro_rules! id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(NonZeroU32);

        impl From<NonZeroU32> for $name {
            fn from(value: NonZeroU32) -> Self {
                Self(value)
            }
        }

        impl From<$name> for u32 {
            fn from(value: $name) -> Self {
                value.0.get()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

id!(SessionId, "A session identifier local to one runtime.");
id!(TaskId, "A task identifier local to one runtime.");
id!(MessageId, "A message identifier local to one runtime.");

/// A validation failure that never echoes the rejected input.
#[derive(Debug, Clone, Copy, Error, PartialEq, Eq)]
pub enum InputError {
    /// Profile labels are identifiers, never paths or credentials.
    #[error("profile must be 1–64 ASCII letters, digits, underscores or hyphens")]
    Profile,
    /// Empty bodies and unbounded input are invalid.
    #[error("text must contain non-whitespace and fit in 4096 UTF-8 bytes")]
    Text,
}

/// A local profile label. Does not carry authentication material.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ProfileId(String);

impl TryFrom<String> for ProfileId {
    type Error = InputError;

    fn try_from(label: String) -> Result<Self, Self::Error> {
        Self::new(label)
    }
}

impl ProfileId {
    /// Validate a case-sensitive, path-free profile label.
    pub fn new(label: impl Into<String>) -> Result<Self, InputError> {
        let label = label.into();
        if !(1..=64).contains(&label.len())
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(InputError::Profile);
        }
        Ok(Self(label))
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Bounded, nonblank UTF-8. The debug representation deliberately omits contents.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Text(String);

impl TryFrom<String> for Text {
    type Error = InputError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl Text {
    /// Validate an instruction, message body, or result. Preserve original whitespace.
    pub fn new(value: impl Into<String>) -> Result<Self, InputError> {
        let value = value.into();
        if value.len() > 4096 || value.trim().is_empty() {
            return Err(InputError::Text);
        }
        Ok(Self(value))
    }

    /// Access the content explicitly. Treat it as untrusted data.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Text({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_bounded_and_not_paths() {
        for value in [
            "",
            ".",
            "..",
            "../abc",
            "/a",
            "a b",
            "a:b",
            "my\norg",
            &"a".repeat(65),
        ] {
            assert_eq!(ProfileId::new(value), Err(InputError::Profile));
        }
        assert_eq!(ProfileId::new("Org_1-X").unwrap().to_string(), "Org_1-X");
    }

    #[test]
    fn text_limits_are_in_bytes_and_debug_is_private() {
        assert!(Text::new("☀".repeat(1366)).is_err());
        assert!(Text::new("a".repeat(4096)).is_ok());
        assert!(Text::new(" \t\n").is_err());
        let input = Text::new(" private data ").unwrap();
        assert!(!format!("{input:?}").contains("private"));
        assert_eq!(input.as_str(), " private data ");
    }
}

/// Screen common credential formats before displaying, sending or persisting text.
/// Conservative heuristic only. Opaque secrets and encoded data may not match.
pub fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "begin private key",
        "begin rsa private key",
        "begin openssh private key",
        "authorization: bearer ",
        "authorization: basic ",
        "x-api-key:",
        r#""password":"#,
        r#""access_token":"#,
        r#""api_key":"#,
        r#""authorization":"#,
        r#""secret":"#,
        r#""token":"#,
        "github_pat_",
        "access_token=",
        "refresh_token=",
        "password=",
        "api_key=",
        "api-key=",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return true;
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|part| {
            part.len() >= 16
                && [
                    "sk-", "ghp_", "gho_", "ghs_", "xoxb-", "xoxp-", "akia", "aiza",
                ]
                .iter()
                .any(|prefix| part.starts_with(prefix))
        })
}

#[cfg(test)]
mod privacy_tests {
    use super::sensitive;

    #[test]
    fn credential_screen_is_case_insensitive_and_allows_discussion_of_keys() {
        for input in [
            "Authorization: Bearer example",
            "password=example",
            "----BEGIN PRIVATE KEY----",
        ] {
            assert!(sensitive(input));
        }
        assert!(sensitive(&["sk-", &"x".repeat(20)].concat()));
        assert!(!sensitive(
            "Check the API key setup guide without including a key"
        ));
    }
}
