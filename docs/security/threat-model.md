# Threat model

**Review date 2026-12-29.** Scope includes today's CLI and the planned local daemon. A control marked planned is a release condition for the corresponding feature. It provides no protection in the current code.

## Assets and trust boundaries

Protect source trees and uncommitted changes, native sign-in state, organization boundaries, task and session contents, tool authorizations, process ownership, billing capacity and the integrity of verification evidence.

```mermaid
flowchart LR
    User["Trusted local operator"] --> CLI["CLI or editor bridge"]
    CLI -->|"private authenticated IPC, planned"| Owner["Daemon policy and owner"]
    Owner -->|"scoped state"| DB["Private local storage"]
    Owner -->|"approved launch"| Child["Supervised harness"]
    Child <-->|"provider-managed authentication"| Vendor["External provider"]
    Repo["Untrusted repository, hooks and tool output"] --> Child
    Child -->|"untrusted events and requests"| Owner
```

Today the CLI, console and actor share one trust boundary. The fake has no host tools, process launcher, network or provider account. A console writer is the trusted operator and can act as any local session. There is no authenticated multi-user boundary. Do not attach the console to an untrusted process or expose it over a socket.

## Current controls and residual exposure

| Threat | Implemented control | Remaining risk |
| --- | --- | --- |
| Cross-profile or unrelated-session message | Active endpoints, same profile and direct parent/child relationship required. The owner validates before enqueue. | Trusted callers may name either authorized endpoint. IDs can repeat across runs. |
| Duplicate or stale work | Task ID and owner must match the single pending assignment. The owner serializes mutations. | An accepted operation may finish after a caller disappears. Reissuing a send can duplicate it. |
| False completion or delivery | Typed failures, explicit prefix receipts, unconfirmed events, atomic snapshots and final cleanup evidence | A trusted adapter can still lie or panic. There is no independent verification engine. |
| Resource exhaustion | Bounded input lines, text, registrations, sessions, tasks, inboxes, lifetime messages, recursion and control mailbox | No OS quotas or provider deadline yet. A malicious in-process adapter could stall the actor. |
| Sensitive content in logs | Body-free events, typed error categories, redacted text debugging and an opt-in, explicit result read | CLI arguments, console output, account-like labels, terminal buffers and redirected files can expose content. No general-purpose content redactor. |
| Unreviewed dependencies or process launch | Locked dependencies, source and license policy, Gitleaks, Clippy process restriction, no unsafe project code | Build tools and dependencies remain trusted code. A modified gate or a malicious same-user process may bypass local policy. |

## Required controls before expanding access

1. **Client impersonation and confused deputy attacks.** Locate the daemon endpoint outside the checkout. Use a private per-user directory, restrictive socket permissions and OS peer identity on [Unix](https://man7.org/linux/man-pages/man7/unix.7.html). Check equivalent peer credentials on macOS. Use a local-only [Windows pipe with an explicit DACL](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights), authenticated SID and first-instance protection. Reject symlinks and foreign stale endpoints. Bind a session handle to an authenticated owner, profile and workspace. Re-authorize after reconnect. A same-user transport alone cannot identify a trusted agent.
2. **Malicious repositories, plugins and prompts.** Treat checked-in settings, Git hooks, test programs, MCP launch requests, agent messages and model plans as untrusted. Require a separate user-controlled workspace trust decision. Resolve paths against approved roots using platform-safe handle-based operations where possible. Recheck symlinks, junctions, case changes and replacement races. Never inherit executable paths or permissions from a prompt.
3. **Credential and tenant confusion.** Bind each process to a documented profile, working directory, native identity and minimal environment. Refuse ambiguous keyring or environment precedence. Keep provider-managed secrets out of storage, logs, argv, crash reports and tests. Never collect tokens silently, reuse another profile's session or route around limits.
4. **Privilege escalation through approvals.** Intersect organization rules, user policy, workspace trust, parent grants and provider capabilities. Require a live approval for the exact normalized operation, paths, input digest, owner, attempt and expiry. Consume once. Deny on disconnect, stale grant, cancellation or conflicting policy. Distinguish data from commands and shell syntax from argv. Block arbitrary executable substitution.
5. **Orphans, resource abuse and uncertain effects.** Supervise process groups or [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects). Bound output, time, descendants and retries. Apply graceful cancellation, deadline and owned-tree cleanup. Test escaped descendants. Distinguish lost evidence from completed work. Never kill by a reused PID or replay an uncertain side effect.
6. **Data leakage and poisoned retrieval.** Protect DB, WAL, backups, indexes and dumps with owner-only permissions. Redact at ingestion and export. Filter before search and summarization. Track provenance, consent, retention and deletion through derived copies. Leave telemetry disabled. Data sent to an authorized external harness can leave the machine under its own terms.
7. **Workspace damage and weak checks.** Worktrees share Git state. Maintain independent OS isolation, branch and file reservations and an untrusted diff review. Block cleanup on unrelated, unknown, ignored or dirty files. Anchor checks outside worker-modifiable paths. Require separate, explicit authorization for any merge, push, package publication or release.

## Review and response

Test both grant and denial paths with synthetic identities, malformed protocol frames, revoked grants and interrupted operations. Repeat the review whenever adding a provider, IPC surface, tool, persistence layer or frontend. Do not claim protection from a compromised OS, malicious administrator, arbitrary code already running as the user or vendor-side credential compromise. Follow [private reporting guidance](../../SECURITY.md).
