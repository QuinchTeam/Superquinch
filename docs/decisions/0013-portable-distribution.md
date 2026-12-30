# ADR 0013 · Native portable archives and independent release approval

Accepted 2026-12-30 for development builds and release preparation.

## Context

The root workspace builds the CLI. A separate Rust workspace embeds a frozen pnpm build into a Tauri binary. Both need identical versions, an attribution inventory spanning three dependency graphs and an offline recovery exercise. The editor entry also needs an executable at the archive root.

[dist (formerly cargo-dist)](https://github.com/axodotdev/cargo-dist) generates releases for Rust and other projects, including archives, installers and CI. It is a reasonable option for future native installers. We evaluated its documented packaging and workflow model. We did not run generated release jobs. These builds still need custom checks for the two target directories, source revision, launchable binary pair, attribution, editor eligibility, recovery and separate approval of a fixed artifact set. Introducing another workflow generator at this stage would leave two independent definitions of qualification.

## Decision

Use the existing Rust xtask to build both workspaces. A small [standard-library builder](../../tools/package.py) consumes two native executables and explicitly selected documentation. [ZIP format checks](../../tools/distribution.py) are shared by the local builder, independent verifier and release gate. Avoid privileged installation, archive self-extractors and automatic updates. Normal CI exercises installed files in a disposable directory. Only explicit packaging creates a release ZIP.

Use immutable, commit-pinned action references. Keep ordinary builds read-only. An optional manual [workflow](../../.github/workflows/release.yml) assembles all three native results. A separately protected job signs provenance and can publish only the reviewed set. It must not build or execute candidate code. Require a pre-existing tag, the complete approved commit, an existing protection rule and a recorded, independent review over the checksum manifest. Publishing a version and submitting to the ACP Registry are separate decisions.

## Consequences

For identical input bytes and the same Python and compression tools, the builder fixes member order, timestamp, encoding, mode and metadata. Compilers, local source paths, SDKs and linkers can change the binary bytes. Independent rebuilds are not guaranteed to match. Keep the original reviewed assets for verification.

A ZIP cannot select compatible system libraries, install WebView2 or provide platform signatures. Installation and removal remain manual. Delegate these to native packaging or revisit dist when distribution needs an installer, additional targets or a signed updater. Qualify that change against the same archive, recovery and permissions criteria. See the [operator procedure](../implementation/release.md).
