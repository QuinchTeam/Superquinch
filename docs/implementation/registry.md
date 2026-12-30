# ACP Registry rehearsal · QNC-103

**Registry eligibility is blocked.** Use the manual [Zed](../providers/zed.md) or [JetBrains](../providers/jetbrains.md) setup. Superquinch has an [ACP bridge](../protocols/acp.md) with an empty `authMethods` list. The local daemon authenticates the OS user, and individual providers manage their own sign-in. Neither supplies the interactive ACP authentication flow required by the Registry.

## Run the offline diagnostic

Use the project's [development setup](../../CONTRIBUTING.md#local-setup) and Python 3.11 or newer. Run `cargo xtask setup` before going offline. It installs the pinned development dependencies from the desktop lockfile. Ajv is a development dependency used for JSON Schema validation. It stays outside the shipped applications.

From the repository root, run the synthetic checks or inspect a trusted local release ZIP. For the ZIP check, set `ARCHIVE` to its path and `EXPECTED_SHA256` to its independently trusted build digest.

```sh
python3 -I -B tools/registry/test_prepare.py
python3 -I -B tools/registry/prepare.py "$ARCHIVE" --sha256 "$EXPECTED_SHA256"
```

Use an authenticated build record or independently retained digest. An adjacent checksum file can change along with the ZIP. The diagnostic requires the expected digest as an explicit argument and never reads sidecars automatically. It verifies the SHA-256 of the **entire ZIP** before reading the manifest. It uses the [shared archive verifier](../../tools/distribution.py) to check each member digest, regular-file mode, size and executable header. It rejects unsafe paths, links and case collisions and checks the root CLI name, manifest version, target and exact filename `superquinch-VERSION-TARGET.zip`. It never extracts or runs package contents. Installation, executable identity, runtime behavior and provenance need separate release checks.

| Host | Rust target | Registry target | Archive command |
| --- | --- | --- | --- |
| Linux x86-64 with glibc | `x86_64-unknown-linux-gnu` | `linux-x86_64` | `./superquinch` |
| Apple silicon macOS | `aarch64-apple-darwin` | `darwin-aarch64` | `./superquinch` |
| Windows x86-64 | `x86_64-pc-windows-msvc` | `windows-x86_64` | `./superquinch.exe` |

Other hosts fail closed. Synthetic tests exercise all mappings without claiming native qualification.

Success writes one JSON report to stdout. The `candidate` field contains metadata for the current host only. Its reserved `https://example.invalid/` archive URL prevents accidental installation. The selectors `acp --profile dev --repository demo` match the disposable test setup and depend on a running daemon with an approved workspace and profile. The diagnostic publishes no local paths, credentials or environment settings. Its `eligibility` field always reports `blocked` and `submission_allowed: false`. Invalid input or a failed local check exits unsuccessfully. No submission mode exists.

## Evidence and remaining blockers

Reviewed 2026-12-30. The [Registry contribution guide](https://github.com/agentclientprotocol/registry/blob/main/CONTRIBUTING.md) requires a unique lowercase directory ID, matching `agent.json`, numeric stable version, license URL, distribution and a square monochrome 16×16 icon. The [binary format](https://github.com/agentclientprotocol/registry/blob/main/FORMAT.md) accepts ZIPs and defines distinct target IDs for glibc and musl. Superquinch requires an archive digest even though the upstream schema permits its omission. The local rehearsal checks the reviewed [icon](../../tools/registry/icon.svg) by digest. ID availability, public versioned archive URLs, HTTP accessibility and Registry CI remain unverified.

The [local draft-07 schema](../../tools/registry/agent.schema.json) comes from the [official source](https://github.com/agentclientprotocol/registry/blob/main/agent.schema.json) under [Apache-2.0](../../tools/registry/LICENSE-APACHE-2.0). The [validator](../../tools/registry/schema.cjs) checks the snapshot SHA-256 `c8789ca6a9c5eac2308f9cda4f3fa53c5e08536d0d325a97f049df6d7ea64a8d` before compiling it synchronously without a remote loader. When refreshing, review the schema diff, platform IDs, authentication rules, icon rules and [attribution](../../tools/registry/NOTICE). Review any new references before updating the pin and rerunning negative cases. The [upstream verifier](https://github.com/agentclientprotocol/registry/blob/main/.github/workflows/verify_agents.py) can download and launch packages. The offline diagnostic never invokes it.

The [Registry authentication policy](https://github.com/agentclientprotocol/registry/blob/main/AUTHENTICATION.md) requires genuine Agent Auth or Terminal Auth. [ACP v1](https://agentclientprotocol.com/protocol/v1/authentication) allows terminal methods only with client support. A future integration would need to preserve provider-managed credentials, bind the chosen profile and repository under private policy, and demonstrate real login and reconnection in supported clients. Keep manual configuration until those conditions are met. Public distribution and any Registry submission each require explicit human authorization.
