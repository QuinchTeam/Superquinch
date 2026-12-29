# Security policy

Superquinch is a pre-release local development tool. Only the current source tree receives fixes. There is no hosted service or supported production release.

## Report a vulnerability privately

Use the repository host's **Report a vulnerability** option under **Security** if enabled. If private reporting is unavailable, ask the maintainer for a private channel without posting exploit details. This source tree has no published security inbox. A verified private reporting channel is a release prerequisite.

Include the affected revision, platform, observation, impact and a minimal synthetic reproducer. Remove credentials, transcripts, private paths, customer code and account identifiers. If a secret was exposed, revoke or rotate it with the provider and follow your organization's incident process.

## Trust and credentials

- Phase 1 runs a trusted operator, Rust code and an in-process fake. It does not authenticate to a provider or accept connections. Keep the console local. Any holder of its input can control all simulated profiles.
- Use non-sensitive examples. Shell history, process arguments, terminal output and redirected JSON can persist. Event metadata omits message bodies. A provider result, especially `report`, can contain submitted text. Debug suppression and secret scanners cannot guarantee secrecy.
- Do not place tokens in repository settings, examples, test fixtures, issue reports or logs. Future real adapters must rely on supported provider-managed authentication and explicit profile isolation. Never share a login cache, circumvent policy or move work between accounts to escape a limit.
- Treat tool and agent output, hooks, MCP configuration and repository content as untrusted. Verify the source before building or running developer tools. Build scripts and developer commands execute with the current user's privileges.
- No usage telemetry is transmitted by the runtime. Installing packages, fetching dependencies and performing a RustSec audit involve network access.

Read the [threat model](docs/security/threat-model.md) before expanding any trust boundary.
