# ADR 0015 · Desktop sessions with an operator-selected lead

**Status.** Accepted for experimental desktop use, 2026-12-30. Extends [the original dashboards](0011-local-dashboards.md). See [ADR 0016](0016-desktop-accounts.md) for the later account and folder changes. Provider pins, private stores and the editor protocol remain in force.

[ADR 0017](0017-worker-delegation.md) supersedes the manual-only delegation and display-only settings decisions for compatible desktop teams. This record describes the initial release.

## Context

Opening a blank monitor required a separate terminal to start the service, register a profile, create a session, execute a task and read its answer. A team needs a conversation that outlives a window, individual recipients and an accurate view of work in progress. Existing command-line tasks, peer envelopes and editor sessions have distinct ownership and recovery contracts. Reusing their controls interchangeably could duplicate paid turns or silently share prompts.

## Decision

The desktop ships its own copy of the existing daemon in the same executable. A small [native host](../../apps/desktop-host/src/lib.rs) selects only fixed service and worker roles before initializing the GUI. It attaches to a compatible authenticated service first. A local operator can start, stop when idle, or explicitly replace an idle pre-chat service. Old services lack an atomic idle-stop RPC. Keep other clients quiescent for the replacement. Service shutdown is independent of closing a window.

The [Tauri shell](../../apps/desktop/src-tauri/src/main.rs) retains a local, incognito webview. The native host uses `rfd` for system file pickers and explicit confirmation outside the page. The `open` dependency is restricted to one fixed Codex device URL with an active challenge. These are the only new shell libraries needed for this workflow. There is no general-purpose shell plugin or HTTP service. The Svelte application controls navigation, drafts, theme and rendering. The host and daemon determine actual authority.

Move passive inventory into the shared client. Use it only after the operator selects a harness. Reuse the [daemon policy](../../apps/daemon/src/setup.rs) for path checks, exact version probes, atomic configuration and verified registration. Approval of a program and authentication of an account are separate steps. Never copy a provider's credentials. Read the [provider evidence](../providers/desktop-evidence.md) before enabling any other sign-in flow.

A Superquinch chat has a stable lead ID and an ordered set of independent root sessions. An optional local title helps distinguish several chats with one lead. The operator supplies it. No title is extracted from transcript text. The lead is a user-selected harness, with no extra model, account or privileged process. A plan is a bounded list of proposed texts mapped to the reviewed worker order. Rendering a reply cannot initiate a turn. Operators can send a reviewed assignment or forward selected answers explicitly. The core's existing parent-child permissions still govern ordinary sessions. Chat membership does not grant peer access.

Use one atomic [post](../protocols/local.md#desktop-chat-and-service-rpc) to admit a new team or addressed message. Dispatch work through existing task reservations. Keep the text and delivery evidence in the checkpoint, with append-only metadata linking each dispatched task to the correct post. Bound queues and preserve recipient order. Losing the service revokes permission to dispatch pending chat input. A saved draft can be reviewed again. Losing only the UI has no effect on active work.

Render the most recent evidence from each member. Native agent events are observations tied to an attempt. Unknown settings, incomplete parentage and unreported usage stay explicit. Only the reporting harness can manage its native children. Constrain shared workspace concurrency to checked profiles with suitable restrictions.

## Consequences

- The app can start a team without a separate CLI installation. Desktop binaries now contain the service and adapters. The CLI build still needs no webview.
- Users can send the same objective to several harnesses, or ask the lead to propose individual assignments before spending on other members. They remain responsible for disclosure across profiles.
- The default SQLite store contains sensitive plaintext. Old checkpoints without desktop fields load. New records may prevent downgrade. Keep a pre-upgrade backup.
- Model choice, reasoning effort and speed controls require a separate capability and billing review. No automatic provider authentication, account rotation or autonomous delegation follows from this decision.
- [Qualification](../testing/qualification.md) separates offline transcript and window tests from real sign-in, organizational policies and platform support.
