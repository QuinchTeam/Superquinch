# Security policy

Superquinch is a pre-release local development tool. Fixes target the current source tree. There is no supported production release or hosted service. Phase 2 runs only a deterministic fake provider. It needs no credentials or external service and sends no telemetry.

## Report a vulnerability privately

Open [Superquinch Security](https://github.com/QuinchTeam/Superquinch/security). If **Report a vulnerability** is available, follow [GitHub's private reporting instructions](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately). Otherwise, ask the maintainers for a private contact in a public issue **without disclosing the vulnerability**. Wait for a private channel before sharing details.

Include the revision, platform, impact and a minimal reproducer using synthetic data. Omit credentials, private paths, proprietary code, transcripts and account identifiers. Never attach a live state directory. If a secret was exposed, revoke or rotate it with the provider and follow your organization's incident process.

## Run safely

- Use an unprivileged account and a trusted binary. **Any process with access as that OS user can control every fake profile and read results.** Keep untrusted tools and repositories in a separate account or isolated environment. Never forward the daemon endpoint or give untrusted writers console input.
- Keep `--data-dir` on a private local drive outside checkouts, shared folders and sync services. Use a dedicated absolute path with trusted ancestors. Investigate permission failures instead of relaxing access controls.
- Use synthetic inputs. Shell history, process arguments, terminal scrollback and redirected JSON may retain text. SQLite stores queued inputs, pending instructions and completed results in plaintext. The fake `report` can reproduce messages.
- Run `superquinch daemon stop` with the same data directory before moving, backing up or retiring the entire directory. Closing the CLI leaves the daemon running. Stopping it preserves state. Protect backups and handle disposal according to your retention policy.

Never put tokens in settings, examples, fixtures or logs. Future adapters must use supported provider-managed sign-in and respect profile boundaries, organization policies and usage limits. See the [threat model](docs/security/threat-model.md) and [local protocol](docs/protocols/local.md).
