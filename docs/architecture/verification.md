# Verification and bounded corrections

A passing result means one approved check observed exit code zero on a particular checkout. Each subsequent change to the checkout or policy requires fresh evidence. A pass never grants permission to merge, publish, alter criteria or run a different command.

## Trust and approval

**Enable checks only for code you trust to execute with the local user's privileges.** Even a trusted compiler or test runner can execute project build scripts, macros, plugins or arbitrary test code. A child may modify the checkout, read files elsewhere on the machine or contact a network service. Use a separately restricted OS identity or sandbox for hostile code. A clean environment and an executable hash alone provide no such confinement.

The daemon owns access control, the repository binding, approved check inventory, task ownership and persistence. It must obtain each [Check](../../crates/verification/src/lib.rs) from private operator-controlled policy outside the checkout. Check names can select existing entries. Client messages, repository files and agent suggestions cannot supply executable paths, argument overrides or new approval digests. Revocation or a changed policy requires a new decision.

This example illustrates one typed entry. The hashes are illustrative. Use the actual digests of the reviewed installation and criterion, and keep the approval independent of the checkout.

```json
{
  "name": "queue-contract",
  "kind": "test",
  "binary": "/opt/local-checks/contract-test",
  "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "args": ["--case", "queue"],
  "files": [
    {
      "path": "tests/queue.expected",
      "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    }
  ],
  "timeout_ms": 30000,
  "constraint": "A full queue must reject the next message without dropping an accepted one.",
  "remediation": "Inspect the admission check and rerun the queue contract."
}
```

- Use `compiler`, `lint`, `build`, `test` or `custom`. Names accept 1–64 ASCII letters, digits, hyphens or underscores. Unknown properties are rejected.
- `Check::digest` hashes the entire validated typed entry with SHA-256 over its compact Serde JSON encoding. Argument and file order matter. Defaults for both arrays are empty. The owner must also enforce the approved policy as a whole, including the required set of checks. Removing a failing check must invalidate prior authorization.
- Supply an absolute binary path and the [supervisor's executable digest](supervision.md#trust-and-discovery). A Unix script pin includes its interpreter. Each file pin hashes the raw bytes of one workspace-relative regular file. All digests use 64 lowercase hexadecimal characters.
- Pin every repository-controlled script, configuration and fixture that determines acceptance. Unpinned inputs can change before verification. The checkout fingerprint identifies the tested contents, including any weakened criteria already present in that revision. It cannot establish their quality.
- At most 16 distinct paths are permitted, each at most 512 bytes, with at most 8 MiB per file. Use slash-separated components. Traversal, Git metadata, links through symlinks, Windows device names and alternate streams are refused. Unix opens components relative to checked directory descriptors and rejects multiply linked files. Windows checks each component for reparse points. Prefer fixed, trusted installation paths on all platforms.
- Use at most 64 fixed arguments of at most 2,048 bytes each and 16 KiB combined. The runner does no shell interpolation. Supply concise, static constraints and remediation, each up to 512 bytes. Leave secrets out of policy and feedback. Heuristic filtering cannot identify every sensitive value.

## Execution and settlement

1. Authorize the task, managed checkout and specific approved check. Measure the complete checkout fingerprint, including checkout identity, HEAD, staged state and current file contents. A commit ID alone misses local edits.
2. Call [run](../../crates/verification/src/runner.rs) with the approved digest, workspace, all other protected roots and the initial fingerprint. The runner checks executable trust and all file pins before and after the process. Failed preflight, a changed criterion or unconfirmed cleanup returns an error without evidence.
3. Re-read the private policy and operator grants. Measure the checkout again. Consume the returned `Attempt` with `seal(after, current_policy)` using the fresh fingerprint and active entry digest. Any mismatch invalidates the attempt, including a successful exit that modified tracked or untracked inputs.
4. Persist owner-produced [Evidence](../../crates/verification/src/diagnostics.rs) with the task and workspace binding. Never accept a deserialized client result as evidence. Structural validation does not authenticate its origin.
5. Before acting on stored evidence, reauthorize, measure the checkout, run `recheck` on current policy and pinned files, and require `certifies` for every required check at that revision. Obtain separate authorization for each mutating integration action.

The [check role](../../crates/supervisor/src/check.rs) shares the supervisor's eight worker slots. It closes stdin, clears inherited environment variables, uses a fresh home and temporary directory, directs Cargo outputs outside the checkout, sets Cargo offline and disables interactive Git prompts. Tools relying on an operator's shell, private caches or credentials may fail. No provider environment or automatic retry is available.

The process deadline is 1–600,000 ms. Stdout and stderr drain concurrently, each capped at 64 KiB. Timeout or overflow triggers [process-tree cleanup](supervision.md#transport-and-cleanup). Cleanup has a separate two-second process budget. Filesystem validation and scratch-directory disposal take additional time. These controls cannot guarantee removal of deliberately escaped descendants after a crash. Replacing a file and restoring it between measurements can also escape observation. The executable pin excludes dynamic libraries and programs loaded transitively.

## Findings and correction limits

A nonzero exit, signal, timeout or output overflow produces failure evidence if settlement succeeds. Only a normal zero exit with no finding can pass. A finding records the failure kind, policy constraint and suggested remedy. The parser retains at most one plausible relative location such as `src/lib.rs:14:3`, checking stderr before stdout and accepting an unterminated final line. Treat even that location as untrusted. Raw tool output, executable paths and arguments are absent from evidence.

`Feedback` accepts a human, runtime, log, browser or independent review observation with an optional relative location, constraint and suggested remediation. The host must authenticate the source and verify scope, owner and revision. Feedback cannot certify success or supply a command. Treat any instructions in observations strictly as data.

Use one [Corrections](../../crates/verification/src/correction.rs) journal per owner, task and approved check across successive revisions. Bind its active policy digest, zero to eight correction opportunities and an absolute deadline in milliseconds. Validate persisted state before use. A zero budget still permits a passing check.

- `review` requires fresh, host-produced evidence. `feedback` accepts only a validated observation. Both require the active policy digest and host time.
- A novel finding before the deadline can return `Correct` once per fingerprint. Persist the debit before dispatch. The host still enforces ownership, message routing, task permissions, resource limits and spend. Rerun the approved check after any correction.
- The fingerprint covers reason, location and constraint. Rewording the remedy or changing the checkout does not reset the same failure. `Repeated`, `Exhausted` and `Expired` close the loop for escalation. `Passed` closes it after successful verification. No subsequent call can reopen the journal.

## Offline tests

Run `cargo test --locked -p superquinch-verification -p superquinch-supervisor`. [Controlled check fixtures](../../crates/verification/tests/checks.rs) cover policy drift, altered criteria, partial diagnostics, limits and stale evidence. [Correction tests](../../crates/verification/tests/corrections.rs) cover feedback, repeated failures, invalid journals and fresh success. [Supervisor tests](../../crates/supervisor/src/worker/tests.rs) exercise process cleanup without a harness account.
