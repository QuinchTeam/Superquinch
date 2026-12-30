# Release procedure

**Development status · 2026-12-30.** The source tree supports local build, verification and portable packaging. There is no stable release, approved public candidate or published provenance. The [manual workflow](../../.github/workflows/release.yml) requires an explicit decision to run. Ordinary pushes and pull requests run disposable native installs without retaining release ZIPs. Registry submission is a separate, [blocked operation](registry.md).

## Build and inspect locally

Start with a trusted, reviewed Git checkout and the [developer prerequisites](../../CONTRIBUTING.md#local-setup). Use a clean machine and pinned tools for candidate work. The desktop, CLI, private store, editor policy and provider homes must be separate. No provider login, developer database or running daemon is needed. Use the repository root and the default Cargo target directory.

```sh
cargo xtask setup
cargo xtask doctor
cargo xtask audit
cargo xtask verify --test-install
cargo xtask package
```

The first and third commands need network access. After setup, use `CARGO_NET_OFFLINE=true` for the final two. With `--test-install`, verification copies the checked executables and documentation to a disposable private location. No release ZIP is written. Use `cargo xtask verify --package` to run the complete checks and package the same build in one invocation. A standalone `cargo xtask package` rebuilds first. Neither command tags, signs, publishes or changes an installed program.

The builder checks the root workspace, desktop shell and web package versions. It gathers the two binaries, [third-party notices](notices.md), license, installation and governance documents, changelog and tracked Markdown under `docs/`. The version 1 manifest records target, numeric version, full Git revision, clean-tree status and per-file sizes and digests. The archive is named `superquinch-VERSION-TARGET.zip`. The content-addressed output lives under `target/packages/ARCHIVE_SHA256/` with an adjacent `.zip.sha256` sidecar. Nonidentical prior output is never overwritten. Dirty builds are for local iteration only. Set `SUPERQUINCH_PACKAGE_COMMIT` to the reviewed full revision to require a clean matching checkout.

The [offline verifier](../../tools/verify_package.py) accepts an independently retained digest. Supply the archive path, its trusted digest and source revision as environment variables on a POSIX host.

```sh
python3 -I -B tools/verify_package.py "$ARCHIVE" --sha256 "$EXPECTED_SHA256" --commit "$COMMIT"
python3 -I -B tools/registry/prepare.py "$ARCHIVE" --sha256 "$EXPECTED_SHA256"
```

Use `python` and PowerShell environment variable syntax on Windows. Never rely on the adjacent file for authenticity. The Registry check must keep returning `submission_allowed: false` until a separately reviewed authentication integration qualifies.

| Native host | Root programs | Pending qualification |
| --- | --- | --- |
| Linux x86-64 with glibc | `superquinch`, `superquinch-desktop` | Minimum glibc, GTK and WebKitGTK versions by distribution |
| Apple silicon macOS | Same as Linux | Minimum OS, app bundle, signing, notarization and accessibility |
| Windows x64 MSVC | Same names with `.exe` | Minimum OS, WebView2 provisioning, code signing, UI and managed Git |

The builder checks native headers and program versions, runs the fake demo, seeds two sessions with a scoped fact and pending work, exercises backup, verification, restore, restart and rollback, then removes the application and checks the source database hash. The GUI-subsystem program may have no standard output on Windows. The smoke test expects success there. The separate Rust and web tests cover the interface. Opening native windows and running an older build require additional evidence.

## QNC-104 · Prepare a review set

1. Assign an operator and independent reviewer under [governance](../../GOVERNANCE.md). Define the exact platform, version, provider and editor matrix. Review [risk and qualification evidence](../testing/qualification.md). Record unavailable features and disclose any outstanding security or migration risks.
2. Update `workspace.package.version`, the desktop Cargo and pnpm package versions and affected lockfiles together. Use ordinary numeric `MAJOR.MINOR.PATCH`. Review notice changes. Date the top changelog section as `## VERSION · YYYY-MM-DD` and include user-facing migrations and known issues. Remove development-only download claims when they no longer apply.
3. Check the selected revision from a fresh checkout. Run the local gates, [resource workload](../testing/performance.md), [older binary rehearsal](recovery.md#testing-binary-compatibility), offline [editor contract](../protocols/acp.md), secret scan and both dependency audits. Check all action pins and run [actionlint](https://github.com/rhysd/actionlint) on the workflows. Review toolchain, SDK and [redistribution terms](notices.md). Never waive a denied check or use someone else's provider account.
4. On each target run the [install and uninstall procedure](../../INSTALL.md) in a clean environment. Verify an independent checksum, program identity, cold start, permissions, suspension of untrusted capabilities and rollback. Check OS signing policy and any separately supported native UI or editor flow. Preserve the hash, complete source revision, build environment and results without local data or credentials.
5. Keep development ZIPs local. The manual **Release candidate** workflow defaults to `publish` false. It repeats the disposable installation and audit jobs without building or uploading release ZIPs. Normal pushes do not run this workflow.
6. Only a separately authorized publication request can collect native archives. Its read-only preflight checks the source, existing tag and environment protections before collection. This path stores public-repository Actions artifacts with seven-day retention. The reusable build job disables the Rust cache for this path. Each host supplies one ZIP and sidecar under `native-OS/ARCHIVE_SHA256/`. The [assembly check](../../tools/release.py) requires all three jobs, exact targets and filenames, full source identity and clean manifests. It rejects missing, additional, swapped, altered and duplicate results. Its output contains just three ZIPs and a sorted `SHA256SUMS`. Retain the digest of that checksum file separately.

To rehearse assembly offline with real native builds, put the three digest directories under `native-ubuntu-latest`, `native-macos-latest` and `native-windows-latest` inside a fresh private directory. Use a different, absent destination outside the source tree.

```sh
DIGEST=$(python3 -I -B tools/release.py assemble --native "$NATIVE" --output "$CANDIDATE")
python3 -I -B tools/release.py check --candidate "$CANDIDATE" --sha256 "$DIGEST"
```

The assembler never executes a downloaded binary. The test suite uses synthetic native headers and offline approval fixtures. Neither substitutes for a signed native build. [ADR 0013](../decisions/0013-portable-distribution.md) explains the choices.

## QNC-105 · Authorize a publication

No release can be approved solely by this document or by a successful build. Stop if the reviewer, rollback path, support commitments, tag, permissions, license review or exact tested artifacts are missing.

1. **Repository controls.** An administrator must preconfigure the [release environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) for protected `main`, with at least one named individual reviewer, prevention of self-review and administrator bypass disabled. Protect version tags, the main branch, workflow files and release code. Confirm access to [private reporting](../../SECURITY.md). Keep third-party actions pinned. A review of the settings is required, including controls that the environment API cannot establish.
2. **Source authorization.** Only after separate human approval, maintainers create and protect the exact `vVERSION` tag and set repository variable `SUPERQUINCH_RELEASE_SHA` to the full reviewed revision. Stable versions also require `SUPERQUINCH_STABLE_SHA` matching that revision. The workflow itself never creates a tag. Version 0.x is always a prerelease. No automated release claims the Latest label.
3. **Fresh dispatch.** Select upstream `main` with `publish` true, the full approved SHA and matching existing tag. All native jobs and the audit must pass again. The read-only preflight rejects a missing or unprotected environment, self-review, an unreviewed tag, dirty checkout, stale source or rerun. Verify the resulting candidate independently. Its digests can differ from a prior rehearsal.
4. **Exact artifact approval.** Review the immutable candidate in this run. Repeat installation and rollback on those exact bytes. Record per-target hashes and results. To approve, the independent designated reviewer must include the exact final line shown in the job summary as the deployment review comment, in the form `approve vVERSION COMMIT SHA256_OF_CHECKSUM_FILE`. The job checks the [environment](https://docs.github.com/en/rest/deployments/environments#get-an-environment) and [review history](https://docs.github.com/en/rest/actions/workflow-runs#get-the-review-history-for-a-workflow-run). A bypass without the recorded review, ambiguous history or unmatched comment fails.
5. **Provenance and delivery.** Only the protected publication job has write and OIDC permissions. It downloads the reviewed artifact by ID, rechecks the aggregate digest and archives, and uses [GitHub artifact attestations](https://github.com/actions/attest) for each ZIP and the checksum file. The [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify) must validate the hosted signer, exact workflow, source branch and source digest. No archived programs run in this job. It [creates a draft](https://cli.github.com/manual/gh_release_create) for the existing tag, downloads and checks the assets, rechecks approval, publishes and checks the public copies. The workflow does not perform Apple notarization, Windows Authenticode signing or Registry submission.
6. **Post-release.** Remove the revision approval variables. Verify installation, provenance and rollback from an independent machine. Keep a public record of the release, supported configurations, exact digests, known limitations and private reporting path. Retain evidence under the team's security and retention policies.

## Failure and withdrawal

On a failed check, stop. Do not retag, overwrite a version, rerun a privileged job or accept a different digest. Inspect any partial draft, attestations and artifact set with the operator. Keep failed outputs private. Require a fresh review and explicit authority for cleanup or publication. Repository owners must handle release changes directly or authorize them separately.

For suspected exposure, isolate affected systems, preserve minimal evidence, notify maintainers through [private reporting](../../SECURITY.md) and suspend the affected distribution path. Identify impacted commits and hashes. Coordinate withdrawal and advisory notices. For recovery use the last trusted binary with its untouched pre-upgrade state and reconcile any newer external work. Do not downgrade a live database. Require a regression, a reviewed new version and fresh qualification before resuming distribution.
