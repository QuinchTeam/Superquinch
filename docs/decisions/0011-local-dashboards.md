# ADR 0011. Two local views over one guarded client

Accepted 2026-12-30. Applies to QNC-080 through QNC-085. [ADR 0015](0015-desktop-sessions.md) extends the desktop beyond inspection and adds guarded setup, chat and service controls.

## Decision

Extract a [local RPC client](../../crates/client/src/lib.rs) and one [dashboard projection](../../crates/dashboard/src/lib.rs). The Ratatui terminal and the Tauri window share controls and validation. Reuse authenticated local IPC, on-demand reads and a bounded cursor instead of adding another service.

The optional HTTP listener is declined for QNC-084. The current consumers can use native IPC. A browser server would require separate origin policy, authentication, CSRF and replay defenses, backpressure and port discovery. Revisit only for a concrete browser-only workflow. No Axum, WebSocket, server or production development URL is included.

## Alternatives and consequences

[Ratatui](https://docs.rs/ratatui/0.30.2/ratatui/) owns terminal lifecycle. Keep [Crossterm event handling](https://docs.rs/crossterm/latest/crossterm/event/) on one thread. Plain single snapshots provide an accessible fallback. Polling adds bounded latency and extra RPCs. It avoids per-client queues in the owner. Permission notifications use the existing long poll with an explicit subscription identity.

Use the system webview through Tauri 2. Package local assets only. Register application commands in the [build manifest](https://docs.rs/tauri-build/latest/tauri_build/struct.AppManifest.html) so [capabilities](https://v2.tauri.app/security/capabilities/) restrict even application-defined commands. Also reject navigation, new windows, downloads and browser permission requests. A restrictive [CSP](https://v2.tauri.app/security/csp/) complements typed IPC. A compromised trusted renderer could still submit supported actions within the user's session. UI confirmation cannot authenticate a human independently of that renderer.

Place the shell in a nested single-package Rust workspace with its own lockfile and audited platform dependencies. CLI installs do not require WebKit or Node. The root gates inspect both dependency graphs, pin the shared lint and package policy, and build Svelte assets before native compilation. [pnpm](https://pnpm.io/installation) installs frozen dependencies with lifecycle scripts disabled. Use TypeScript 6 with this ESLint and [Svelte test](https://svelte.dev/docs/svelte/testing) toolchain. Re-evaluate major versions as one compatibility set.

Mock webview tests check real command ACLs. Automated accessibility checks cannot establish native screen-reader behavior. See the [operator interface evidence](../architecture/interfaces.md#qualification) and [Tauri driver limits](https://v2.tauri.app/develop/tests/webdriver/).
