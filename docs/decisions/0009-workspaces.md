# ADR 0009 · Own a checkout, verify a revision, retain the branch

Accepted 2026-12-30

## Context

The owner persists commands but Git and verification processes cannot participate in a SQLite transaction. A successful command can lose its reply or run against a checkout edited from another terminal. A local repository can also configure command execution. Keeping tasks on separate branches alone does not contain either risk.

## Decision

Select a repository by an operator-defined label in a private policy. Require an explicit reservation for the task, session, expected base and normalized path claims. Create a linked checkout outside the original directory under an owner-only parent. Use the system [Git worktree interface](https://git-scm.com/docs/git-worktree) with fixed arguments, scrubbed environment, checked repository metadata and exclusive ownership records. Revalidate ownership before each use. Keep this narrow launcher private to the workspace crate. It needs command-specific Git object, status and lock handling that provider stdio does not provide.

The daemon reserves a job in the same pending ledger as turns. It starts the external operation only after durable admission. A lost result requires reconciliation. Repeating a key returns its original outcome. A recovery call has a new key and never blindly repeats a mutation.

Use [porcelain status](https://git-scm.com/docs/git-status), independent content comparison and a complete bounded fingerprint. Pin each approved executable, any specified criterion files, the typed policy and current directory identities. The supervisor runs the check. Require unchanged inputs before sealing and recheck before reporting review readiness. External findings may request bounded corrections. They cannot certify a pass.

Use [merge-tree](https://git-scm.com/docs/git-merge-tree) with scratch object storage for a conflict preview. Retire only the exact clean checkout on an explicit call. Leave the branch intact. Omit merge, force, branch deletion and remote mutation from the API.

## Consequences

Managed Git operations require a qualified Unix installation. Unknown repository layouts and oversized reports fail closed. Worktrees share repository metadata. They do not sandbox a trusted provider or build process. Identity checks reduce accidental path substitution but cannot resist an actively malicious process with the operator's OS privileges. For untrusted execution, require independent OS confinement. See [workspace policy](../architecture/workspaces.md) and [verification limits](../architecture/verification.md).
