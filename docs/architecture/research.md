# Protocols, workspaces and orchestration precedents

**Reviewed 2026-12-29.** This review uses published specifications, manuals and
upstream project documentation. It establishes design constraints. It does
not establish interoperability with a particular installed harness.

The [daemon](../protocols/local.md) supports a supervised fake and three
[experimental harnesses](../providers/setup.md). This document records the
research before implementation. See the [roadmap](../implementation/roadmap.md)
for the current qualification boundary.

## MCP at the tool boundary

The [Model Context Protocol specification](https://modelcontextprotocol.io/specification/2026-07-28)
defines JSON-RPC 2.0 access to tools, resources and prompts. A future MCP
server could expose a small set of session-scoped operations to an authorized
harness. The daemon would still own task state, routing and access decisions.
An RPC success can confirm that a request was accepted. It cannot by itself
prove a recipient read a message or a delegated task finished.

Protocol revisions matter. The [2025-11-25 lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
starts with `initialize` and `notifications/initialized`. The
[2026-07-28 revision](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)
carries version and capabilities on each request. Modern servers must
implement `server/discover`. A dual-version stdio client should probe before
invoking tools and follow the documented fallback rules. Never replay a
mutating operation to discover which version a peer understands.

Use [stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)
first for explicitly configured local connections. Keep stdout exclusive to
newline-delimited protocol messages. Bound frames, redact diagnostics and
pass only an approved environment to a child process. The
[HTTP authorization specification](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)
does not establish a local stdio peer's identity. Bind each connection to
its granted profile, workspace and session outside model-controlled arguments.
Validate [tool schemas](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)
and permissions again on every call. Treat repository-supplied launch
commands and tool descriptions as untrusted. Require explicit consent before
execution, following the [local server security guidance](https://modelcontextprotocol.io/docs/2026-07-28/tutorials/security/security_best_practices).

Test both protocol revisions against fixtures. Include an unknown version,
an unauthorized caller, malformed frames, a dropped response after acceptance
and a disconnect during cancellation. Record uncertain outcomes until
reconciliation supplies evidence.

## Git worktree ownership

[Linked worktrees](https://git-scm.com/docs/git-worktree) have independent
working files, indexes and HEADs. Most refs and repository configuration are
shared. A process with repository access can still affect another checkout.
The [post-checkout hook](https://git-scm.com/docs/githooks) can run during
`git worktree add`. Require repository trust and an execution policy before
checkout. Use OS controls when a workload requires a security boundary.

1. Discover the common Git directory and parse `git worktree list --porcelain -z`
   as NUL-delimited records. Record the repository identity, canonical parent,
   new branch, base commit and owning task before creating a linked checkout.
   Reject path escapes, branch collisions and existing destinations.
2. Reconcile reservations against Git after an interrupted operation. A Git
   worktree lock protects administrative state from removal or pruning. It
   does not give an agent exclusive write access. Enforce file ownership and
   merge eligibility separately.
3. Stop writers and recheck ownership before cleanup. Inspect
   [Git status](https://git-scm.com/docs/git-status) with
   `--porcelain=v2 -z --untracked-files=all --ignored --ignore-submodules=none`.
   Preserve dirty, untracked, ignored, locked or ambiguous workspaces. Leave
   submodule cases for manual review. Remove only an owned clean checkout
   through Git, without force. Keep branch deletion, merge and push subject
   to separate authorization. Never prune unrelated worktrees.

Use disposable repositories to test newline-containing paths where supported,
competing branch claims, ignored files, hook refusal, a moved checkout and
restart during creation. Assert that the original checkout and unrelated
worktrees keep their contents.

## Existing open-source systems

| Upstream evidence | Design consequence for Superquinch |
| --- | --- |
| [AWS Labs CLI Agent Orchestrator](https://github.com/awslabs/cli-agent-orchestrator) runs provider CLIs in terminal sessions under a local server. Its [coordination patterns](https://github.com/awslabs/cli-agent-orchestrator/blob/main/docusaurus/docs/core-concepts/orchestration-patterns.md) separate blocking handoff, asynchronous assignment and a SQLite inbox for busy recipients. | Give waiting, assignment and message delivery distinct outcomes. A waiting caller can time out while a worker remains active. Prefer documented structured events and retain queued messages until a supported delivery opportunity. |
| [Orchestrator.inc](https://github.com/OrchestratorInc/agent-orchestrator#features) links workers to branches and worktrees and routes CI and review feedback to the responsible worker. | Associate verification with the task, workspace and revision checked. Bound retries and invalidate stale results when the revision changes. Keep publication under user control. |
| [LangGraph persistence](https://docs.langchain.com/oss/python/langgraph/persistence) distinguishes per-thread graph checkpoints from longer-lived stores shared across threads. | Recover private session state separately from shared project knowledge. Require explicit scope, provenance and retention checks before promoting a summary to shared memory. |
| [Vibe Kanban](https://github.com/BloopAI/vibe-kanban#overview) separates issue planning, execution workspaces and inline diff feedback. Its README announces a sunset. | Keep a task identifiable across execution attempts and anchor review feedback to a specific diff. Treat this as a historical design example. |

These examples provide design evidence only. Provider subscription rights,
native event coverage, delivery guarantees and platform-specific process
cleanup require independent verification before enabling real adapters.
