# ADR 0017 · Let a desktop lead assign Superquinch workers

**Accepted for experimental use on 2026-12-31.** Extends [desktop sessions](0015-desktop-sessions.md) and [account and folder grants](0016-desktop-accounts.md).

## Problem

A provider can call its own agents “Worker 1” and “Worker 2” without involving either session in the desktop roster. The user needs a lead that can choose an approved session, create another worker when needed and review its actual answer. A worker may have its own native children. Personal and organization accounts can have different disclosure rules.

## Decision

Use a bounded delegation round for a message addressed to an automatic Codex lead. Keep manual plans, broadcasts, direct updates and quotations separate. Each submission freezes the ordered member settings, allowed worker accounts, recruitment defaults and per-request limit. A new team defaults to the lead account alone and three assignments. Adding another profile or enabling it in **Worker access** authorizes disclosure of briefs and return of reports for subsequent coordinated requests. Review the selection before sending.

```mermaid
sequenceDiagram
    actor Operator
    participant App as Desktop
    participant Owner as Daemon
    participant Lead as Codex lead
    participant Worker as Superquinch worker
    Operator->>App: Choose accounts, limits and objective
    App->>Owner: Post to lead with settings and grant
    Owner->>Lead: Objective and approved aliases
    Lead->>Owner: Stage a batch with superquinch_assign
    Owner-->>Lead: Acknowledge staging only
    Lead-->>Owner: Finish turn
    Owner->>Owner: Validate whole batch and commit lead receipt
    loop Each admitted assignment
        Owner->>Worker: Queue one brief on a new or existing session
        Worker-->>Owner: Task receipt or unavailable result
    end
    Owner->>Lead: One review turn with bounded reports
    Lead-->>Owner: Synthesis
    Owner-->>App: Posts, delivery evidence and session observations
```

The [harness contract](../../crates/harness/src/team.rs) describes the role, opaque targets and requested settings. The [Codex wire adapter](../../adapters/codex/src/team.rs) installs one dynamic tool when creating a coordinating thread. It disables native collaboration and shell features for lead turns and checks tool requests against correlated item and turn evidence. Previously opened threads that lack the tool use an explicit output schema. The adapter rejects duplicate fields. It never interprets ordinary prose, Markdown or a worker reply as a delegation request. Each turn carries a current brief because a resumed thread may retain earlier instructions.

The [daemon](../../apps/daemon/src/projection/chat/team.rs) resolves aliases against the originating post. An existing member has a stable ordinal. Each new-session alias represents one approved account and can be used more than once. One manual alias can receive one handoff per batch. A native subagent has no local address. Empty jobs, unavailable or duplicate recipients, excess workers, unsafe briefs and invalid settings fail validation. A report or review cannot start another round. This keeps scheduling authority out of provider output.

The [owner](../../apps/daemon/src/owner/team.rs) preflights all jobs together. It commits the lead receipt before dispatching separately journaled posts, each with its own idempotency key. “Prepared” describes the proposal. Only assignment posts, dispatch records and task receipts establish progress. An interruption accepted before dispatch withholds the staged batch. A later launch failure, policy change or crash can leave only a prefix admitted. There is no transaction across providers and no automatic retry.

A live batch reserves one review post. Open handoffs reserve individual returns. The owner waits for automated deliveries to settle, retains a ready batch while the lead queue drains, and forwards bounded excerpts of verified receipts with explicit failure or truncation labels. Review input carries the source offset. It is untrusted. Only the live owner may submit that review. A lost service preserves earlier posts and receipts but drops pending launches and review authority. The user can explicitly quote a result from history.

Claude subscription support ends at a manual assignment card. The native launcher verifies the selected account and folder. The operator copies the brief, uses the unmodified Claude Code application and chooses what to return. There is no automatic terminal interaction or clipboard read. A user-supplied report references its exact handoff. Withdrawing a queued report permits a fresh submission while room capacity remains. [Anthropic's authentication rules](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use) govern subscription sign-in.

## Consequences

- The model can ask for clarification or omit a tool call. The host identifies a turn without assignments. The UI shows verified worker posts separately from provider prose.
- A request can consume multiple provider turns. Assignments are bounded to seven, total automated members to eight and room history to 128 posts. Provider-native children and provider billing remain outside those counts.
- Each model request is a preference. [Codex](../providers/codex.md) uses the pinned App Server schema. [Antigravity](../providers/antigravity.md) checks advertised options before sending the prompt. [Claude Code](../providers/claude.md) receives allowlisted launch settings. The UI shows observations separately.
- Earlier journals retain their original fingerprints. Team-aware history omits per-post settings and sends one bounded current snapshot. [Local RPC](../protocols/local.md#desktop-chat-and-service-rpc) negotiates support before the desktop enables this workflow. Preserve a pre-upgrade backup for downgrade.
- The [threat model](../security/threat-model.md) still applies. A grant limits destinations. It cannot guarantee that a model-selected excerpt contains only the information the user intended to share.
