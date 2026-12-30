//! Check the two source-level exceptions that Cargo metadata cannot see.
//! Clippy still owns resolving actual subprocess constructors and aliases.
use std::fmt::Write;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha384};
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Attribute, Meta, Token};

const MIGRATIONS: &[(&str, &str)] = &[
    (
        "0001_store.sql",
        "ed90076e5fa8a2f978780657ed0b006de143f35e231e4a9d3c719e1caa33779e2a1ed87c544d7e627be94f0ef20181b4",
    ),
    (
        "0002_pending.sql",
        "f4dfc889d7f612afd3b7852d688ddee6d58b734e943cfc1051d0c7de33b6791e645806aa73380960181143510ba9eb12",
    ),
    (
        "0003_attempts.sql",
        "1e914bbf9cb0818f9f3db06bb483c013532dfcaeb385da3206a2d4d9dce758872ad760928299be4f8acf00199ac87003",
    ),
    (
        "0004_memory.sql",
        "855772cbc683e494c719f201fd6dcf95eba092145b98f0dbca0a899beddce4a90effc59e67ac2d438057f4fe18f25670",
    ),
];

pub(super) fn migrations(root: &Path) -> Result<()> {
    let dir = root.join("crates/storage/migrations");
    let count = fs::read_dir(&dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .len();
    ensure!(
        count == MIGRATIONS.len(),
        "register every storage migration and its SHA-384 checksum"
    );
    for (index, &(name, expected)) in MIGRATIONS.iter().enumerate() {
        let prefix = format!("{:04}_", index + 1);
        ensure!(
            name.starts_with(&prefix) && name.ends_with(".sql"),
            "expected {prefix}*.sql, found {name}"
        );
        let bytes =
            fs::read(dir.join(name)).with_context(|| format!("missing migration {name}"))?;
        let mut actual = String::new();
        for byte in Sha384::digest(bytes) {
            write!(actual, "{byte:02x}")?;
        }
        ensure!(
            actual == expected,
            "migration {name} changed. Add an upgrade instead"
        );
    }
    Ok(())
}

pub(super) fn check(root: &Path, path: &Path) -> Result<()> {
    let relative = path.strip_prefix(root)?;
    let source = fs::read_to_string(path)?;
    inspect(relative, &source).with_context(|| format!("checking {}", relative.display()))
}

fn inspect(path: &Path, source: &str) -> Result<()> {
    let file = syn::parse_file(source)?;
    let mut policy = Exceptions::default();
    policy.visit_file(&file);
    let ipc = path == Path::new("crates/ipc/src/lib.rs");
    let entry =
        path.ends_with("src/main.rs") || path.ends_with("src/lib.rs") || path.ends_with("build.rs");
    if entry && !ipc {
        ensure!(
            file.attrs
                .iter()
                .any(|attr| attr.path().is_ident("forbid") && contains(&attr.meta, "unsafe_code")),
            "crate root must forbid unsafe_code"
        );
    }
    if policy.unsafe_allows != 0 {
        ensure!(ipc && policy.unsafe_allows == 1 && file.items.iter().any(|item| {
            matches!(item, syn::Item::Mod(module) if module.ident == "windows"
                && module.content.is_none() && module.attrs.iter().any(|attr| permits(&attr.meta, "unsafe_code")))
        }), "only the IPC windows module can relax unsafe_code");
    }
    if policy.process_allows != 0 {
        let approved = [
            "xtask/src/main.rs",
            "crates/supervisor/src/lib.rs",
            "crates/workspace/src/git.rs",
            "apps/cli/tests/cli.rs",
            "apps/cli/tests/daemon.rs",
            "apps/daemon/src/owner/tests.rs",
        ];
        ensure!(
            policy.process_allows == 1 && approved.iter().any(|p| path == Path::new(p)),
            "use the supervisor instead of relaxing the subprocess lint"
        );
    }
    Ok(())
}

#[derive(Default)]
struct Exceptions {
    unsafe_allows: usize,
    process_allows: usize,
}

impl<'ast> Visit<'ast> for Exceptions {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        self.unsafe_allows += usize::from(permits(&attr.meta, "unsafe_code"));
        self.process_allows += usize::from(permits(&attr.meta, "disallowed_methods"));
    }
}

fn contains(meta: &Meta, name: &str) -> bool {
    let Meta::List(list) = meta else { return false };
    list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        .is_ok_and(|args| {
            args.iter()
                .any(|arg| arg.path().segments.last().is_some_and(|s| s.ident == name))
        })
}

fn permits(meta: &Meta, name: &str) -> bool {
    if let Meta::List(list) = meta
        && list.path.is_ident("cfg_attr")
    {
        return list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|args| args.iter().skip(1).any(|arg| permits(arg, name)));
    }
    (meta.path().is_ident("allow")
        || meta.path().is_ident("expect")
        || meta.path().is_ident("warn"))
        && contains(meta, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricts_lint_exceptions_even_in_conditional_modules() {
        let path = Path::new("crates/core/src/other.rs");
        for source in [
            "#[allow(unsafe_code)] mod extra {}",
            "#[cfg_attr(test, expect(clippy::disallowed_methods))] fn launch() {}",
            "#![warn(clippy::disallowed_methods)]",
        ] {
            assert!(inspect(path, source).is_err());
        }
        assert!(inspect(path, "// #[allow(unsafe_code)]").is_ok());
        assert!(inspect(Path::new("apps/daemon/src/lib.rs"), "").is_err());
    }
}
