# Offline upgrade and rollback

Use these commands with trusted, same-user data on local storage. A backup is a
**private plaintext database**. It includes prompts, messages, task results,
receipts, retained memory, grants and references to external workspaces.
Deleting a fact or revoking a grant later does not change an older image.
Keep archives outside repositories, provider homes and agent workspaces. Limit
retention, secure the device and account, and dispose of superseded copies.
Never accept an archive from another person or an agent. SHA-256 detects
accidental changes. Anyone who can rewrite the archive can replace the digest.

**Desktop projects.** A database image preserves the chat and its scope digest.
It excludes the private folder files, managed starting directories, scratch
folders and account storage. The [folder grant](../decisions/0016-desktop-accounts.md)
is tied to the original service directory. A restored chat can be inspected
without authorizing a launch in a new store. Choose a fresh session and
verify the correct working directory before resuming work there.

## Rehearse before switching

[Install the candidate separately](../../INSTALL.md) and keep the previous
executable with its original store. Stop clients that might reconnect.
In a POSIX shell, replace the first three paths below with the **two distinct
executables** and the existing [state directory](../protocols/local.md#startup-and-state).
Use short, absolute local paths without symlinks under trusted parents.
Confirm the paths and versions before continuing. Pre-release binaries can
share a version string, so also check the source revision or retained digest.

```sh
OLD_CLI="/path/to/previous/superquinch"
NEW_CLI="/path/to/candidate/superquinch"
old="/path/to/current/store"
archive="$HOME/sq-before-upgrade"
candidate="$HOME/sq-upgraded"
"$OLD_CLI" --version && "$NEW_CLI" --version
```

Use the previous installation to stop its own daemon. If it is already
confirmed stopped, omit just the first command. Stop on any failure.
The candidate's offline backup command reads the old store under exclusive
ownership. Never start the candidate daemon on that directory.

```sh
"$OLD_CLI" --data-dir "$old" daemon stop &&
  "$NEW_CLI" --data-dir "$old" store backup --to "$archive" &&
  "$NEW_CLI" store verify --from "$archive"
```

Both output directories must be new, including when retrying after a failure.
The archive and source must be writable by the owner for temporary files and
exclusive endpoint ownership. Provide room for the snapshot, a disposable
working database, SQLite temporary files and the final restored image.
The CLI does not contact a provider, start a service, run a check or load an
external policy during recovery.

Compare the backup and verification reports, using `--json` for scripts.
If they agree and `unfinished_plans` is zero, restore the verified archive
into a new, stopped candidate directory. Check the restore report as well.

```sh
"$NEW_CLI" --data-dir "$candidate" store restore --from "$archive"
```

The `source_*` fields describe the archived schema, checkpoint revision and
event cursor. `upgraded_schema`,
`revision` and `cursor` refer to the rehearsed or restored copy. An interrupted
effect can add a reconciliation receipt and events. It is never retried on the
strength of its old reservation. Inspect uncertain tasks and checkouts before
authorizing new work.

If `unfinished_plans` is nonzero, ordinary restore refuses to publish.
This includes paused plans, even before the first attempt. A normal daemon
restart keeps the hold and original deadline.
After reviewing the impact, pass `--cancel-plans` to `store restore` to record
cancellations **on the copy only**. Check `cancelled_plans`. An explicit
daemon start would otherwise drive eligible queued tasks. If cancellation
fails, the copy cannot be activated.

## Cutover and rollback

1. Keep the original offline. Check for later provider sessions, account or
   permission changes, revoked grants, later receipts and worktree changes
   since the snapshot. Two copies could repeat a previously completed action.
   Never run them against the same workspaces concurrently.
2. An archive contains only `snapshot.sqlite3` and `archive.json`. Recovery
   never imports authentication directories, provider configuration, workspace
   policy, editor team definitions, repository contents or external worktrees.
   Re-establish reviewed policies separately while stopped. Existing identity
   and digest checks remain in force. Do not repoint a profile or resume a
   different checkout under an old identity.
3. After successful restore and review, start the candidate deliberately with
   `"$NEW_CLI" --data-dir "$candidate" daemon start`. Continue only on success.
   Use `"$NEW_CLI" --data-dir "$candidate"` for all subsequent checks including
   `session list`, `session history`, `plan list`, `workspace list` and known
   `task result TASK` values in the same directory. A saved session or branch
   does not prove a live process or unchanged external state. Reconcile
   worktrees explicitly. Redirect clients only after review.
4. To roll back, run `"$NEW_CLI" --data-dir "$candidate" daemon stop`.
   Confirm shutdown, retain the candidate directory and reconcile effects
   since cutover. Only then run `"$OLD_CLI" --data-dir "$old" daemon start`.
   If only the archive remains, restore into a new directory using
   a compatible recovery binary and run the matching application. Recovery
   upgrades forward. There is no in-place downgrade, automatic merge, reversal
   of provider charges or reversal of external edits.

## Compatibility and failure behavior

Existing single-session editor receipts retain their original encoding. The
[team feature](../decisions/0014-editor-teams.md) adds optional fields to the V1
projection. An older reader can reject stores with team threads, even when
their SQL schema is unchanged. Restore old software with the original store.

Archive format 1 supports a contiguous prefix of embedded migrations 1–4
with exact checksums, the expected SQLite schema and a supported V1
application projection. Unknown, dirty, missing or altered migrations, foreign
application IDs, inconsistent event positions and invalid checkpoints fail
closed. The previous-version fixtures exercise the exact embedded SQL. They
do not establish compatibility with arbitrary historical binaries or
third-party databases.

The maintenance command takes the daemon's exclusive lock before touching
SQLite. On Unix it requires private mode 0700 directories and 0600 files.
Windows uses the current user's protected ACL. Links, unexpected archive
sidecars and existing destinations are refused. A read-only SQLite connection
uses [VACUUM INTO](https://www.sqlite.org/lang_vacuum.html) to include committed
[WAL frames](https://www.sqlite.org/wal.html) in one standalone image. SQLite
can maintain local shared-memory files. Never copy or delete an active WAL,
journal or shared-memory file by hand. Pending journal recovery that requires a
writer must be resolved through the matching installation first.

The owner verifies a staged copy, using the same [SQLx migrations](https://docs.rs/sqlx/0.9.1/sqlx/migrate/struct.Migrator.html#method.run_to),
projection checks, reconciliation and FTS maintenance as startup. The storage
layer runs both [integrity checks](https://www.sqlite.org/pragma.html#pragma_integrity_check)
and [foreign key checks](https://www.sqlite.org/pragma.html#pragma_foreign_key_check).
Final files are synced before publication without overwriting an existing
name. Unix also syncs directory entries. Abrupt loss of power can still affect
filesystem metadata. An archive or a directory containing
`recovery-incomplete` is refused at daemon startup. Preserve any failed
destination for investigation, keep the source stopped, resolve the cause and
retry with a fresh path. Never delete the guard to force startup.

## Testing binary compatibility

Pair the desktop and daemon when upgrading worker delegation. Existing `auto` and `off` settings and receipts without counts remain readable. New requirements and Codex worker result counts extend the persisted JSON. Older binaries can reject these records even when the SQLite schema version is unchanged. Keep a verified pre-upgrade archive for rollback. Restore that archive to a fresh directory with the matching earlier binary. The archive excludes work performed after the backup.

Use [the upgrade exercise](../../tools/upgrade.py) with trusted absolute paths. It creates fresh private data, verifies historical results, restores an assigned task with queued input, executes it on the candidate and prepares a paused plan. After a second restart it checks the hold, releases a single attempt and confirms the delivery receipt. It then uses the original binary to reopen the unmodified original. It never receives a real state path. For versions with memory it also checks authorized retrieval and denial across sessions.

```sh
python3 -I -B tools/upgrade.py --previous "$OLD_CLI" --candidate "$NEW_CLI"
# Add --pre-memory only for builds before Phase 5.
```

On Linux x86-64, the 2026-12-30 rehearsal used these source builds. Build each revision independently using its own Cargo target directory, pinned toolchain, lockfile and `cargo build --locked -p superquinch-cli --release`. Archive extraction can preserve old source timestamps and cause Cargo to reuse stale local artifacts from a different revision.

| Previous build | Source schema | Verified outcome on the candidate | Rollback |
| --- | ---: | --- | --- |
| [713f3a6](https://github.com/QuinchTeam/Superquinch/commit/713f3a6) | 2 | Schema 4, revision 9 and cursor 15 retained | Passed |
| [e92089e](https://github.com/QuinchTeam/Superquinch/commit/e92089e) | 3 | Schema 4, revision 9 and cursor 15 retained | Passed |
| [99f08c6](https://github.com/QuinchTeam/Superquinch/commit/99f08c6) | 4 | Revision 12 and cursor 18 retained, private fact remained isolated | Passed |

Separate Linux compatibility checks submitted a two-node join with the Phase 4 and Phase 8 binaries. Each current daemon reopened the completed graph, returned the same receipt for the original submission key and preserved both attempts and the event cursor. Legacy clients should stay paired with their original daemon. Binaries that predate scheduling controls cannot reopen stores with a pause decision.

These exercises used only the fake adapter. Schema 1 has an embedded SQL fixture only. Re-run on each candidate and native platform. A clean exercise cannot establish that a historical external checkout, permission, provider session or paid operation is safe to resume.

The daemon refuses the separate `rehearsal.sqlite3` filename and guard left in an interrupted scratch directory. Do not rename a rehearsal database into service. Offline ownership on Unix takes the directory lock without probing or removing sockets. A restored store retains its [revision and plan limits](../architecture/orchestration.md). At 8,192 revisions the daemon still permits effective cancellations, revocations, erasures and bounded scheduling changes on existing plans.
