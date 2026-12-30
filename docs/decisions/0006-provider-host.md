# ADR 0006. Separate wire protocols, launch trust and durable effects

Accepted 2026-12-30. Extends [ADR 0002](0002-provider-interfaces.md) and replaces the single in-flight restriction in [ADR 0005](0005-local-daemon.md).

## Context

CLI print mode, an RPC server and an ACP agent differ on cancellation, message correlation and authentication. Blocking the state owner on a child prevents users from answering permission requests. A saved conversation and a live provider task have different lifecycles.

## Decision

Each adapter implements [a synchronous incremental protocol](../../crates/harness/src/lib.rs) without subprocess, storage or Tokio access. A supervised asynchronous host supplies bounded input, reconciles responses and drives controls. The fake retains its existing in-process test port and controlled subprocess. A shared OS-authenticated daemon owns all live attempts. No second coordinator, broker service or PTY is required.

The optional [PATH inventory](../providers/setup.md#find-local-programs) originally belonged to the CLI. [ADR 0015](0015-desktop-sessions.md) moves this check to the shared local client for opt-in CLI and desktop use. Candidate metadata is advisory. It cannot supply launch arguments or bypass explicit trust. Keeping the inventory outside the daemon also avoids searching the daemon's potentially different environment.

A private file selects a trusted executable, dedicated home and exact workspace. The supervisor pins bytes and clears the environment. The daemon binds a digest of the typed policy and directory identities. No caller can pass shell flags or select a different directory through RPC. Prohibit more than one real identity per provider until a versioned qualification shows independent account stores, credential precedence and policy compliance.

Migration 0003 replaces the singleton outstanding receipt with up to eight independently keyed reservations. Keep one writer. Prohibit overlapping ancestor and descendant attempts because failure cancels children. Reconcile every pending receipt independently after restart. Record observed native identity before sending an RPC prompt. Print mode may disclose the identity only after receiving input. Neither interface can promise exactly-once external effects.

One authenticated listener can receive a short-lived challenge. Correlate OS principal by endpoint, profile, session, task, attempt, policy, workspace, tool, structured arguments and random ID. Recheck policy at the decision. Store decision metadata only. Provider-specific restrictions remain in force.

## Consequences

An unsupported version fails closed. The native home, executable and dependencies must remain trusted. Approval is meaningful only when other programs under this principal are trusted. The worker is not a security boundary. Real accounts and IDEs require separate qualification. Native prompts and accepted tool actions can cost money or modify files. The normal suite uses local fixtures and never requires those actions.
