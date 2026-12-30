# Security policy

Superquinch is a pre-release local development tool. Fixes target the current source tree. There is no supported production release or hosted service. The default fake needs no credentials or external service. Superquinch sends no telemetry. Experimental providers can transfer data, incur charges and run tools under your OS identity.

## Report a vulnerability privately

Open [Superquinch Security](https://github.com/QuinchTeam/Superquinch/security). If **Report a vulnerability** is available, follow [GitHub's private reporting instructions](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately). Otherwise, ask the maintainers for a private contact in a public issue **without disclosing the vulnerability**. Wait for a private channel before sharing details.

Include the revision, platform, impact and a minimal reproducer using synthetic data. Omit credentials, private paths, proprietary code, transcripts and account identifiers. Never attach a live state directory. If a secret was exposed, revoke or rotate it with the provider and follow your organization's incident process.

## Run safely

- Use an unprivileged account and a trusted binary. **Any process with access as that OS user can control every profile and read results.** Keep untrusted tools and repositories in a separate account or isolated environment. Never forward the daemon endpoint or give untrusted writers console input.
- Keep `--data-dir` on a private local drive outside checkouts, shared folders and sync services. Use a dedicated absolute path with trusted ancestors. Investigate permission failures instead of relaxing access controls.
- Treat dashboard approvals, patches and terminal output as sensitive. Verify the exact workspace and operation. The [desktop renderer](docs/architecture/interfaces.md) can issue local interventions. Use only a trusted build.
- Use synthetic inputs. Shell history, process arguments, terminal scrollback and redirected JSON may retain text. SQLite stores queued inputs, pending instructions and completed results in plaintext. The fake `report` can reproduce messages.
- [Memory](docs/architecture/memory.md) uses explicit space bindings. Choose separate projects, workspaces and organizations carefully. Review attachment IDs before execution. Deleting a fact cannot recall a provider copy or remove earlier backups.
- Run `superquinch daemon stop` with the same data directory before moving, backing up or retiring the entire directory. Closing the CLI leaves the daemon running. Stopping it preserves state. Use [offline backup and restore](docs/implementation/recovery.md). Protect plaintext archives as strictly as the live database. A restored archive may reintroduce earlier permissions, deleted facts and unprocessed input. Reconcile later changes first.

Never put tokens in settings, examples, fixtures or logs. Follow [provider setup](docs/providers/setup.md). Never copy provider credentials. The Claude adapter only receives an explicitly provisioned API environment variable from a foreground daemon. A basic credential screen cannot reliably recognize all secrets. Inspect inputs, approvals and output carefully. Use separate OS identities for different trust domains. Never relax managed policy to pass a check. See the [threat model](docs/security/threat-model.md) and [local protocol](docs/protocols/local.md).

## Editor and MCP access

Connect only trusted [editors and extensions](docs/protocols/acp.md). Review editor forwarding settings and exact tool arguments. A configured [MCP program](docs/protocols/mcp.md) can run arbitrary code with your privileges as soon as it starts, even during negotiation. Use an isolated account for untrusted software. Prompts and explicit tool arguments remain in plaintext in the store and may also remain in the IDE. Disconnecting an editor leaves accepted work with the daemon. Inspect uncertain outcomes before issuing another request.

## Workspaces and checks

Keep `workspaces.json`, tools and policy outside source control in [approved locations](docs/architecture/workspaces.md). Review [criteria](docs/architecture/verification.md) and all code they invoke before authorizing a check. Even a pinned test command can run arbitrary code under your account. Use OS-level confinement for hostile projects. A linked Git checkout shares objects, references and configuration with the original. Review conflicts and actual revisions independently before any manual merge. Never paste raw patches or findings into a public issue.
