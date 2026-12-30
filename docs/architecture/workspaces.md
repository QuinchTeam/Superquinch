# Owned Git worktrees

Phase 6 uses one approved primary checkout and a separate private directory for linked checkouts. The daemon owns authorization, task mappings, persistent reservations, concurrency and the decision to retire a checkout. The `superquinch-workspace` crate verifies filesystem and Git state at each operation. Its public interface accepts typed requests and exposes no arbitrary Git command.

## Platform and trust boundary

The live implementation targets Unix with a root-owned, non-group-writable, non-world-writable regular `/usr/bin/git` at version 2.38 or newer. The Git fixtures ran on Linux with Git 2.53.0. Apple Silicon macOS was cross-compiled. Windows can decode records and compare claims, but live Git operations return `UnsupportedPlatform`. Windows needs a trusted Git distribution, controlled process creation and handle-based directory traversal that rejects reparse points before enabling writes.

Use canonical absolute paths for both roots. The managed root must already exist with mode 0700. Both roots must belong to the effective user, be disjoint, and sit outside other Git checkouts. The primary checkout must use a real `.git` directory. Ancestors require root or current-user ownership. Shared writable ancestors are rejected unless sticky or enclosed by a private directory. Paths are opened one component at a time without following links. The library records device and inode pairs for the primary root, common metadata, managed root and each linked checkout and its metadata.

The primary Git installation, approved local repository administration, filesystem and OS account form part of the trust boundary. A linked worktree shares objects and references. It does **not** sandbox arbitrary same-user processes. An external writer with the same privileges can race the last identity check, replace configuration or change shared refs. Stop writers before retirement. A repository of unknown administrative provenance should first be examined independently in a disposable, isolated environment. Do not approve a live checkout merely because instructions in that checkout ask for access.

## Operator policy

Place `workspaces.json` in the selected [private state directory](../protocols/local.md#startup-and-state) with mode 0600, outside any repository. The owner accepts up to 16 unique repositories, each with 1–16 profile labels, up to eight [approved checks](verification.md), 0–8 corrections per check and an elapsed budget of 1–86,400,000 milliseconds. Use existing, non-overlapping paths. For example, replace both paths and the profile label in this minimal policy.

```json
{
  "repositories": [{
    "name": "demo",
    "root": "/home/developer/projects/demo",
    "managed_root": "/home/developer/checkouts",
    "trusted": true,
    "profiles": ["dev"],
    "checks": [],
    "max_corrections": 2,
    "elapsed_ms": 900000
  }]
}
```

Without configured checks a preview cannot report verification readiness. See [the runnable example](../../examples/workspace.sh) for a complete pinned criterion. Policy changes invalidate the binding. Resolve outstanding work before replacing roots or changing policy. A native session must start fresh and its registered profile root must match this repository. Provider launch and positive tool decisions recheck the scoped checkout. Native continuation against the original directory after retirement is denied.

## Reservation, creation and recovery

1. Read the primary HEAD and request a reservation for that exact full commit ID. A dirty primary is allowed for creation. The checkout starts from committed content only. `reserve` writes nothing and requires a new lowercase ASCII slug of at most 64 letters, digits or hyphens without a leading hyphen.
2. Compare claims with every active reservation for this repository and persist the new reservation before starting Git. Each set contains 1–32 relative paths. Unicode NFKC, case folding and whole-component ancestry detect overlaps including renamed paths, case variants and directory prefixes. Invalid components, traversal, controls, Git metadata names, glob syntax and ambiguous separators are rejected. Claims coordinate permitted writers and detect violations during inspection. They cannot prevent an independent process from writing a file.
3. `create` rechecks roots, base, paths and branch occupancy, then validates the base [tree](https://git-scm.com/docs/git-ls-tree) before checkout. It creates a new private directory exclusively and requests [a locked Git worktree](https://git-scm.com/docs/git-worktree) on a new local `superquinch/<slug>` branch. No global branch is checked out or reset. The lock reason includes a random reservation identifier.
4. Record reciprocal Git links, unique worktree registration, symbolic HEAD, directory identities and a private ownership record in the linked checkout’s administrative directory. Release only the matching initial lock. Verify a clean checkout at the reserved base before reporting successful creation.
5. If creation was interrupted, request `reconcile` explicitly. A matching initial lock and the reserved base allow recovery of a missing ownership record. An existing record must match exactly. An operator lock remains intact. An entirely absent path, registration and branch yields no workspace. A branch alone, mismatched marker, duplicate registration or replaced path requires inspection by the operator. Automatic retry, adoption, forced unlocking, pruning and branch deletion are outside this flow.
6. When the journal specifically records an interrupted retirement, reconciliation can release the claim after verifying absence of the checkout, registration and administrative directory and a retained descendant branch. It performs no additional removal.

Reads never complete a pending creation. A persisted reservation by itself grants no permission to act. On unexpected failure, keep the reservation until the operator has checked the branch, checkout and Git bookkeeping together. Do not delete a directory just because its name matches a task.

## Inspection and verification evidence

`original` and `inspect` return pending changes by path with the two status columns from [Git porcelain](https://git-scm.com/docs/git-status). Renames are decomposed into source deletion and destination addition. Untracked and ignored entries use `??` and `!!`. The physical walk also records empty directories as untracked. Managed reports compare both pending paths and committed differences since reservation against the approved claims.

The scan checks regular files, ownership, executable mode and content. It rejects symlinks, multiply linked files, devices, special permission bits, nested repositories, submodules, non-UTF-8 paths, normalization collisions and unsupported [index states](https://git-scm.com/docs/git-ls-files) including assume-unchanged, skip-worktree and unmerged entries. A raw [blob comparison](https://git-scm.com/docs/git-hash-object) with filters disabled catches changes that Git’s stat cache or line-ending conversion can obscure. A checkout requiring byte conversion can therefore remain dirty even if native Git reports clean.

Each report binds the checkout and administrative identities, exact HEAD commit and HEAD file, raw index and physical file tree including ignored content to a lowercase SHA-256 fingerprint. The scan repeats around status collection and rejects instability. Refreshing the index can invalidate evidence even without source changes. Keep generated check output outside the checkout. The fingerprint records observations at scan time and cannot prove that nothing changed and changed back between scans.

| Boundary | Limit and behavior |
| --- | --- |
| Checkout evidence | 8,192 entries, depth 32, 16 MiB per file, 64 MiB total file content. Reject incomplete evidence. |
| Git process | 20 seconds per command, 8 MiB stdout, process group cleanup on timeout or cancellation. A failed write can have effects and requires reconciliation. |
| Serialized report or integration preview | 50 KiB. Oversized responses fail without returning a partial list. |
| Display patch | 15 KiB JSON budget each for staged, unstaged and committed changes. Invalid UTF-8, control substitution and clipping set `truncated`. The command limit still applies. |

The [diff](https://git-scm.com/docs/git-diff) is intended for review. Untracked and ignored file contents are never appended to a patch. Tracked patches and filenames can contain sensitive data. Keep them within authorized clients. Neither a truncated patch nor an earlier successful check authorizes a later mutation.

## Integration and retirement

Integration requires two clean observations, an unlocked managed checkout and no known claim violations. [Git merge-tree](https://git-scm.com/docs/git-merge-tree/2.38.0) computes the result in a temporary object directory under the private managed root. The repository’s existing objects are available as read-only inputs to this command. No branch, index or checkout is updated. The review includes the original base, source and destination commit IDs, Git’s conflict result and the paths Git reports. A conflict can exist without any path. Reread both checkouts and reject a changed observation. A clean preview confers no authorization to merge, push or publish. The library has no such operation.

`retire_at` requires an independently approved, current fingerprint. It compares the complete index with the HEAD tree, repeats checkout inspection and checks for operator locks, private references, unexpected per-worktree metadata and unfinished operations. It requests ordinary Git removal only for the exact owned linked checkout. Ignored, untracked, dirty, moved, locked, ambiguous or unclaimed work blocks removal. The branch remains for review and preserves committed work. No operation removes the primary checkout.

## Git execution policy and evidence

The private runner uses fixed subcommands, separate arguments, closed stdin, bounded stdout and discarded stderr. It starts with a cleared environment, disables [system and global configuration](https://git-scm.com/docs/git), hooks, optional index writes, external attributes, lazy fetching and interactive prompts. Before operating in the repository it examines local [configuration key names](https://git-scm.com/docs/git-config) without following includes. Only basic repository metadata, object format, user name and email, remote URL and fetch keys, and branch tracking keys are accepted. Unknown keys, aliases, hooks paths, filter programs, external diff or merge drivers, linked primary checkouts, shallow stores, local object alternates and per-worktree config are refused. External [attribute drivers](https://git-scm.com/docs/gitattributes) cannot be configured through the accepted keys. Git still interprets built-in attributes.

Official references were checked on 2026-12-30. Run `cargo nextest run --locked -p superquinch-workspace` for the disposable repository suite. Fixtures cover dirty primaries, concurrent creation, interruption, foreign locks, stale approvals, hostile configuration, identity substitution, hidden content, claim violations, clean and conflicting previews, response bounds and branch preservation. They require no provider, remote repository or network service.
