# Local runtime measurements · QNC-092

Use [the benchmark](../../tools/benchmark.py) for an optional, offline check of a **trusted** Superquinch executable. It runs the real CLI, daemon, SQLite store and supervised fake workers. No provider accounts or Python packages are needed. Use `cargo xtask benchmark` for the short workload and a fresh backup rehearsal. For custom runs, use Python 3.11+ from the repository root. The following commands assume a POSIX shell.

```sh
cargo build --locked --release -p superquinch-cli
python3 -I -B tools/test_benchmark.py
python3 -I -B tools/benchmark.py --binary "$PWD/target/release/superquinch"
```

The executable must have an absolute path. The script launches it directly, records its version and compares its SHA-256 before and after the run. Choose the binary yourself. The digest identifies the artifact and cannot establish its trustworthiness.

Each startup pair gets a new temporary home and state directory. Commands run there with an isolated environment. Choose a short, trusted local temporary path. On Unix, set `TMPDIR` before launching Python to select a particular filesystem. Keep unrelated clients away from the disposable store. The script retains each foreground daemon, checks its PID through authenticated status, requests a clean stop and waits for exit even if a measurement fails. Failed startup or shutdown can trigger forced cleanup of the retained child. An uncatchable termination of the script can prevent cleanup.

## Workload and evidence

| Option | Default | Range | Meaning |
| --- | ---: | ---: | --- |
| `--samples` | 3 | 1–10 | Pairs of fresh and empty-store restart measurements |
| `--facts` | 20 | 1–128 | Private session facts, each with a unique single-word search key |
| `--iterations` | 20 | 1–512 | Sequential turns in the last warm daemon, one lookup per turn |

Only the final pair receives a workload. The lead and child share a fake profile, project and workspace. Private facts belong to the lead. An initial search, access-denial check, missing-term query and unmeasured turn prime the paths before measurement. Each measured turn sends one fixed message, assigns a count task, executes it and searches for the next fact in cyclic order. A final restart checks the persisted event cursor, idle queues, last result, receipt and memory isolation.

Success prints a JSON object on stdout. The measured intervals use a monotonic clock and include CLI process startup, local transport and response decoding. The reported p95 uses nearest rank. For five samples this is the maximum. Treat small samples as observations only.

| JSON timing in milliseconds | Start and end |
| --- | --- |
| `fresh_start` | Spawn through first matching status, including database creation and migrations. OS caches remain uncontrolled. |
| `warm_start` | Spawn through matching status with the same empty store after a clean stop. |
| `populated_start` | One restart of the populated store after a clean stop. |
| `message_send` | Start of send through durable queue admission. |
| `send_to_receipt` | Start of send through assignment and execution with the exact delivery receipt. This includes worker startup and fake work. |
| `fts_search` | Start of search through the scoped, budgeted result. Includes access checks, SQLite FTS5 and context packing. |

The script exits unsuccessfully on mismatched results, receipts, memory disclosure, nonempty final queues, inconsistent event growth, failed recovery, process failures or a changed binary. Each measured turn must produce the same positive event count as the priming turn. A 30-second guard bounds individual CLI calls, startup readiness and daemon exit waits. Timing distributions and memory sizes carry **no pass threshold**.

Snapshots cover the empty store, seeded store, primed baseline and final idle state. `growth` compares the final state with the primed baseline. Live storage sums file lengths for the database, WAL and shared memory. Checkpointing can shrink or reuse files. `closed_storage_bytes` records sizes after the populated daemon stops. No direct database query or live file copying is involved.

On Linux, the benchmark reads daemon RSS and its high-water mark in KiB from procfs. It checks every daemon thread for surviving children at idle checkpoints and after each turn. An extra idle file descriptor above the primed baseline fails the run. RSS includes buffers and retained state. A rise alone cannot diagnose a leak. These checks can miss transient resources and descendants already reparented elsewhere. On other platforms, process measurements report `available: false` with a reason. The CLI, receipt, storage, restart and shutdown checks remain active. Native measurements below cover Linux only.

## Recorded Linux run

Measured on 2026-12-30 with Python 3.14.4 and a locked Phase 9 release build of the CLI reporting Superquinch 0.1.0. Its SHA-256 was `62717cd82c51326909789ea51f15284e43b718f54e4e4ad070862ffb21b88a5e`. This build includes startup replay and receipt validation. The same executable passed the [three historical upgrade exercises](../implementation/recovery.md#testing-binary-compatibility).

```sh
python3 -I -B tools/benchmark.py --binary "$PWD/target/release/superquinch" \
  --samples 5 --iterations 512 --facts 128
```

| Metric | Samples | Median ms | p95 ms |
| --- | ---: | ---: | ---: |
| Fresh start | 5 | 10.466 | 10.968 |
| Warm start | 5 | 9.102 | 10.345 |
| Populated restart | 1 | 82.920 | — |
| Message admission | 512 | 7.441 | 11.846 |
| Send through receipt | 512 | 30.481 | 47.912 |
| FTS search | 512 | 6.574 | 10.489 |

| Observation | Primed | After 512 turns |
| --- | ---: | ---: |
| Event cursor | 142 | 3,726 |
| Live SQLite bytes | 4,415,256 | 6,384,000 |
| Daemon RSS, KiB | 14,056 | 15,800 |
| Idle descriptors | 17 | 17 |
| Observed idle descendants | 0 | 0 |

The daemon reached a peak RSS of 16,328 KiB. The closed database occupied 1,720,320 bytes with no remaining WAL or shared-memory files. The shared x86-64 host ran Linux 7.0.0-48-generic with eight available CPUs and a tmpfs temporary directory. Concurrent builds, scheduler contention and the memory-backed store affect these values. Repeat on a quiet target system with its intended disk, build profile and matching workload before investigating regressions. This single-client exercise does not measure concurrent scheduler throughput or external provider latency.
