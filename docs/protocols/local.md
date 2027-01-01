# Local daemon protocol v1

The CLI and daemon ship in the same executable. This is an experimental, same-user subset of [JSON-RPC 2.0](https://www.jsonrpc.org/specification). Its contract is defined in [protocol](../../crates/protocol/src/lib.rs) and [wire fixtures](../../crates/protocol/tests/fixtures/). It is separate from the [in-process console](console.md) and the [ACP bridge](acp.md).

## Dashboard RPC

The [dashboards](../architecture/interfaces.md) combine these methods with inspection, cursor history, plan and workspace reads. Use matching daemon and client builds during the pre-release period.

| Method | Contract |
| --- | --- |
| `v1/monitor.snapshot` | Empty named parameters. Returns daemon PID, store revision, event cursor, provider labels and session summaries. A running flag, remaining approval time and capability hints come from the live owner. Recheck before acting. No transcript, argument or message body is returned. |
| `v1/session.cancel_at` | Durable key, session UUID and reviewed cursor. The serialized owner checks a prior receipt first, then requires the exact current event head and normal between-turn cancellation rules. A stale cursor fails with -32009. |
| `v1/approval.watch` | One live listener per session. The optional `listener` UUID lets the bridge or dashboard confirm its own registration via the matching optional field on `session.inspect`. This correlation ID cannot grant permission. |

## Desktop chat and service RPC

The native window is an ordinary authenticated client. Profile paths, launch arguments, credentials and browser URLs are outside these RPCs. The desktop host uses [local review](../decisions/0015-desktop-sessions.md) before a version probe, registration or provider sign-in.

| Method | Contract |
| --- | --- |
| `v1/profile.verify` | `profile` identifies a registered real profile. Recompute its private binding. On match, return `registered` with profile and provider. This checks configuration identity only. |
| `v1/daemon.stop_idle` | `pid` and `cursor` identify the reviewed owner and event position. Refuse changed state, active or assigned work, queued chat, unfinished plans, pending reviews or busy operations. On success stop accepting work and drain the owner. This live control is never replayed. |
| `v1/chat.post` | Durable `key`, nullable `lead`, ordered `targets`, nullable `text` and an optional creation-only `title` of at most 64 characters and `scope` digest. Return `chat_accepted` with lead UUID, zero-based `offset` and ordered `sessions`. A repeated identical request returns the same receipt. Admission is atomic. A receipt does not establish provider delivery. |
| `v1/chat.desktop` | Capability check and list for folder-aware clients. Each new room includes a unique lowercase 64-hex `scope` digest. Earlier rooms omit it. Unknown method requires an explicit service upgrade before using new desktop controls. |
| `v1/chat.teams` | Empty named parameters. Same room summaries as `v1/chat.desktop`. Required before offering team steps. Prompt for a reviewed service upgrade on an older peer. |
| `v1/chat.list` | Empty named parameters. Return room summaries ordered by the most recent post, with optional local title, lead, ordered members, post count, update time in milliseconds and pending counts by member. No prompt bodies. |
| `v1/chat.history` | `lead` plus nullable, exclusive `before` offset. Return the total and up to six posts in ascending order. Start at the latest page with `null`. Pass the first offset to fetch earlier posts and stop at zero. Zero and out-of-range requests fail. |
| `v1/chat.withdraw` | Durable `key` and exact `lead`, `offset` and `session` withdraw one queued copy before dispatch. Other copies keep their own state. |

An example first post creates two independent sessions under the same previously registered profile. Only the first receives the text in this example. Replace the request key on every new operation.

```json
{"jsonrpc":"2.0","id":1,"method":"v1/chat.post","params":{"key":"00000000-0000-4000-8000-000000000001","lead":null,"targets":[{"kind":"spawn","profile":"personal"},{"kind":"join","profile":"personal"}],"text":"Suggest one focused review task."}}
```

A null lead starts a chat. Desktop creation includes a fresh native `scope`. The [grant](../decisions/0016-desktop-accounts.md) binds the exact working directory and service store outside the journal. Later posts omit this field, including when adding a member. Reusing a scope for another chat fails. Legacy callers retain ordinary profile binding when creating a chat without a scope. The compatible `v1/chat.list` response omits scopes. The title is a single-line display label kept in private state. It never enters a provider prompt or monitor event. The first `spawn` becomes the lead. Each `spawn` starts a fresh local session and receives the optional text. Use `join` only for all trailing workers on a new lead-only post with text. Later messages name the returned lead and address explicit `member` targets by session UUID or spawn additional sessions. With no text only fresh members can be added. There is no server-side wildcard. The client resolves and freezes a broadcast's exact recipients. The optional `step` on `v1/chat.post` binds an explicit team action. Plain chats can omit it and grant no delegation. Once a chat uses team settings, every later post must carry a step. The daemon rejects older clients that would silently drop the lead's role or a worker's settings.

- `kind: user` carries a reviewed `config`. Its `coordinate` flag allows assignments on an objective sent only to a Codex lead. `summary_only: true` disables delegation for a quotation. Limit assignments with `limit` (1–7). `members` lists settings in admission order. Each of up to eight `recruits` has `profile`, `handoff` and `settings`. Settings include optional model, effort, speed and subagent defaults where supported. Configuration must fit 6,144 bytes.
- `kind: report` plus `assignment` addresses one open manual handoff by its post offset. Only the lead receives the user-entered text. A live queued report or a dispatched one counts as submitted. Withdrawal or loss before dispatch reopens the handoff subject to space.
- Only the owner can issue `assignment`, `handoff` or `review` with the originating `source` offset. A handoff also identifies the manual `profile`. [Delegation](../decisions/0017-worker-delegation.md) requires a validated provider decision within the post's grant. Each resulting post has independent admission and delivery evidence.

History omits the grant on each user step and returns one optional `team` object with current `config`, `pending` and `reported` handoff offsets across all pages. A user selection affects subsequent submissions. Previously admitted requests keep their settings.

The worker preference `subagents` accepts `"auto"` (default) or `"off"` where supported. Only Codex worker settings and Codex recruitment defaults also accept `{"require":4}` with a minimum from 1 to 6. A completed Codex team worker receipt can include `"subagents":{"started":4,"completed":3,"required":4}`. Counts satisfy `completed <= started <= 32`. The optional `required` comes from the dispatched turn. A shortfall preserves the provider output and is labeled separately in the dashboard and worker report. Older receipts omit the object entirely.

Each post records text, creation time and delivery slots. States are `added`, `queued`, `withdrawn`, `unsent` or `dispatched` with a task UUID. Join observations from `session.inspect` to that UUID. Use `task.result` for the final receipt. Inspecting the session alone cannot establish the outcome of an earlier turn. Maximums are eight members, eight pending turns per member, 128 posts per room and 4,096 bytes per message. The daemon commits task assignment, dispatch mapping and execution reservation together before provider I/O. Queue authority lives only in this daemon instance. [Recovery rules](../architecture/messaging.md#desktop-updates) prevent silent replay of pending paid turns.

## Editor RPC

Use `superquinch acp` for editor clients. The bridge calls the same private endpoint. The local profile requires named object parameters, including nested records such as `scope`, `prompt`, budgets and server selectors. A positional array is never a substitute for a record.

| Method | Fields and result |
| --- | --- |
| `v1/editor.new` | Durable key, scope (repository, profile and optional team), exact cwd and server selectors. Creates one session or a dedicated group with one visible lead. |
| `v1/editor.open` | Same scope, cwd, servers and session. Revalidates authority and returns the recorded turn count. |
| `v1/editor.list` | Scope, optional cwd and exclusive session cursor `after`. Returns at most 16 visible sessions and an optional next cursor. |
| `v1/editor.run` | Durable key and prompt (scope, session, task and text). Atomically assigns and begins one turn. A matching key returns its recorded result only under current authority. |
| `v1/editor.submit` | Durable key, team scope, lead session and objective text. Returns a plan ID. Reuse the exact call and key after a lost response. |
| `v1/editor.plan` | Team scope, lead session and plan ID. Returns the plan view and attempts after a fresh authority check. |
| `v1/editor.history` | Scope, session and zero-based offset. Returns one entry with task and activity, or a team objective with plan ID. `v1/task.result` rechecks editor authority before returning the task receipt. |
| `v1/editor.activity` | Scope, session and task. Returns the recorded observations for that authorized turn. Live inspection remains separate. |

The [type definitions](../../crates/protocol/src/editor.rs) and [ACP guide](acp.md) describe bindings and recovery. The original prompt, including any explicit tool arguments, persists in the local database. The public event history omits this text.

## Try a restart

From the repository root on Linux or macOS, run the following. Only [this example script](../../examples/daemon.sh) needs Bash and jq. It creates and prints a new private temporary directory, starts a daemon, queues a parent’s message, assigns child work and stops the service. It checks both delivery and persisted output through two restarts. The final daemon stops. The example directory remains available for inspection.

```sh
cargo build --locked -p superquinch-cli
bash examples/daemon.sh
```

The built-in fake returns `words=3 lines=1 bytes=18` for the supplied text. The acknowledged message ID must match the queued envelope. Each execution receipt can be read without repeating the turn.

## Startup and state

Use `superquinch daemon start` for an independent process or `superquinch daemon run` for foreground logs. The launcher waits for an authenticated status response with its child's PID. A duplicate start fails. A failed launcher can signal only its own retained child. There is no service installer or automatic launch at login.

Use the same global `--data-dir ABSOLUTE_PATH` on each command to select an isolated store. The directory must be private, local and outside untrusted workspaces. The application validates filesystem protections. It cannot determine whether the operator trusts the directory. Keep paths short on macOS. Use canonical paths without symlink components. On Windows choose a new leaf under an existing trusted local directory.

| System | Default directory | Endpoint |
| --- | --- | --- |
| Linux | Absolute `$XDG_STATE_HOME/superquinch` or `~/.local/state/superquinch` | `rpc.sock` in that directory. Requires procfs. |
| macOS | `~/Library/Application Support/superquinch` | `rpc.sock` under the platform socket path limit |
| Windows | `%LOCALAPPDATA%\superquinch` | Local named pipe bound to user and directory identity |

The listener is exclusive per state directory. Every authorized local client acts as the owner of **all** profiles in that store. A UUID identifies work and conveys no authority. Do not give a model access to the endpoint or the CLI under your OS account.

The daemon persists plaintext in `state.sqlite3` with SQLite-managed sidecars. There is no automatic expiration or per-record deletion. Use non-sensitive input. Store limits apply across restarts. To retire a store, stop its daemon, confirm the exact private directory, then archive or remove only your own dedicated data according to local policy. Never delete a live WAL or copy just a live database file. See [threat model](../security/threat-model.md).

## CLI and methods

Run `superquinch --help` and each command's `--help` for arguments. A successful RPC with `--json` prints its tagged result object to stdout. RPC errors exit unsuccessfully with a code and message on stderr. Clap may report command syntax errors before an RPC exists. Treat response content as untrusted data. Command-line text may appear in shell history and process listings. Never supply secrets.

Every RPC method below has the literal prefix `v1/`. Parameters are JSON objects. Each row marked **key** requires a UUID field named `key`. The CLI creates one by default. For scripts, generate and save one UUID per logical mutation and pass `--key UUID` when making the first call and any retry. Only those six methods accept keys. The result column gives the JSON `type` and its contents.

| CLI after `superquinch` | Method | Parameters | Result |
| --- | --- | --- | --- |
| `providers` | Local inventory | No daemon or data directory | Compiled adapter names and message delivery modes |
| `daemon start` or `daemon run` | Local launch | No RPC invocation for creation | Status after readiness or foreground process |
| `daemon status` | `daemon.status` | `{}` | `status` with live PID, session and profile counts, last cursor |
| `daemon stop` | `daemon.stop` | `{}` | `stopping` after admission closes, jobs drain and the store closes |
| `profile discover NAME` | `profile.discover` | profile | `discovered` with profile, provider, version, sha256, pinned |
| `profile register NAME [--provider PROVIDER]` | `profile.register` | **key**, profile, provider | `registered` with profile and provider |
| `profile list` | `profile.list` | `{}` | `profiles` with profiles, adapters, provider |
| `profile sessions NAME` | `profile.sessions` | profile | `native_sessions` with profile and native ids |
| `session create PROFILE [--parent ID]` | `session.create` | **key**, profile, optional parent | `created` with session UUID |
| `session list` | `session.list` | `{}` | `sessions` with parents, states, assignment IDs and queue sizes |
| `session inspect SESSION` | `session.inspect` | session | `inspection` with [current evidence](#inspection-and-live-controls) |
| `session steer SESSION TASK TEXT` | `session.steer` | session, task, text | `steered` with session and task after provider confirmation |
| `session interrupt SESSION TASK` | `session.interrupt` | session, task | `interrupt_requested` with session and task |
| `session cancel ID` | `session.cancel` | **key**, session | `cancelled` with root session of the cancelled subtree |
| `session history [ID] [--after N] [--limit N]` | `session.history` | Optional session, after, limit | `history` with events, next cursor and current head |
| `approval watch SESSION` | `approval.watch` | session | `approval` with one [challenge](#approval-watch-and-decision) |
| `approval allow SESSION ID DIGEST` or `approval deny SESSION ID DIGEST` | `approval.decide` | session, id, digest, allow (boolean) | `decided` with session, id, allow |
| `plan submit FILE` | `plan.submit` | **key**, spec | `submitted` with plan UUID |
| `plan submit --paused FILE` | `plan.prepare` | **key**, spec | `submitted` with plan UUID, no dispatch |
| `plan pause PLAN --revision N` or `plan resume PLAN --revision N` | `plan.control` | **key**, plan, revision, paused, optional guard | `plan_controlled` with plan, resulting revision and paused |
| `plan list` | `plan.list` | {} | `plans` with summary rows |
| `plan show PLAN` | `plan.show` | plan | `plan` with plan, view, attempts |
| `plan cancel PLAN [--label LABEL]` | `plan.cancel` | **key**, plan, optional label | `plan_cancelled` with plan, request recorded only |
| `message grant FROM TO [--cross-profile] [--ttl SECONDS]` | `message.grant` | **key**, from, to, cross_profile, ttl_secs | `granted` with expiry |
| `message revoke FROM TO` | `message.revoke` | **key**, from, to | `revoked` with route |
| `message grants` | `message.grants` | {} | `grants` with current directional grants |
| `message broadcast FROM BODY --to ID [--to ID…] [--ttl SECONDS]` | `message.broadcast` | **key**, from, recipients, body, ttl_secs | `broadcast` with correlation and ordered message IDs |
| `message status ID` | `message.status` | message | `delivery` with per-copy evidence |
| `message send FROM TO BODY` | `message.send` | **key**, from, to, body | `sent` with message UUID, queued only |
| `task assign SESSION INSTRUCTION` | `task.assign` | **key**, session, instruction | `assigned` with task UUID |
| `task execute SESSION TASK` | `task.execute` | **key**, session, task | `completed` or `provider_completed`, or a recorded error |
| `task result TASK` | `task.result` | task | Previously committed execution outcome |

### Plans and delivery

Use the [plan schema and example](../architecture/scheduling.md#submit-and-inspect). Passing `-` reads a single JSON proposal from stdin. Public RPC requests require named JSON objects. Both the input and the expanded RPC must fit a frame. Ordinary submission authorizes execution, including later dispatch after a restart. Review all instructions and recipients first. `plan wait PLAN [--timeout SECONDS]` polls `plan.show` for up to 120 seconds by default, allowed range 1–3,600. Timeout only ends the wait. A terminal failed, cancelled, blocked or uncertain task yields a nonzero CLI result. Fetch each output by its task reference using `task result`. A rejected dispatch can have an error event without an execution reference.

Use [scheduling controls](../architecture/scheduling.md#pause-and-resume) to review pending dispatch. `plan.list` includes `paused`. Read `view.control` in `plan.show` before changing it. `plan.control` takes an unsigned 16-bit reviewed revision and the desired Boolean `paused`. A dashboard additionally supplies a named `guard` with the selected `session` and reviewed global event `cursor`. The daemon checks plan membership and cursor. A stale, expired or unavailable change returns `-32009`. Retry after lost transport with the same key and unchanged arguments. History records `plan_prepared` or `plan_controlled`. A prepared plan remains subject to its elapsed deadline.

[Delivery rules](../architecture/messaging.md) apply to both request paths. CLI lifetimes default to 3,600 seconds, with an allowed range of 1–86,400. Expiry uses exclusive Unix seconds, graph timers use Unix milliseconds. A broadcast is atomic. Revocation does not claw back offered data. A queued copy can join a running recipient's next turn. The correlation key identifies the logical operation. The global sequence orders copies. Check `delivery.state` and `delivery.task` for the evidence available for the latest offer.

### Memory commands

Methods below use the `v1/memory.` prefix. The CLI exposes them under `superquinch memory`. The first positional value is a session except for reindex. **key** denotes the same durable mutation key used for tasks. Session, task and fact references are UUIDs. Scope and kind use snake case on the wire. Read [memory policy](../architecture/memory.md) before sharing or attaching anything.

| CLI | Method | Params | Reply |
| --- | --- | --- | --- |
| `bind SESSION [--organization ID] [--project ID] [--workspace ID]` | bind | **key**, session, space | memory_bound |
| `add SESSION --source REV [--scope SCOPE] [--kind KIND] [--task ID] [--ttl SECONDS]` | add | **key**, session, task, scope, kind, source, body, ttl_secs | remembered with fact, expires_at |
| `search SESSION QUERY [--task ID]` | search | session, task, query, budget | recalled with packet |
| `list SESSION [--task ID] [--after FACT] [--limit N]` | list | session, task, after, limit | memories with metadata, next |
| `grant SESSION FACT TO [--ttl SECONDS]` | grant | **key**, session, fact, to, ttl_secs | memory_granted |
| `revoke SESSION FACT TO` | revoke | **key**, session, fact, to | memory_revoked |
| `compact SESSION --fact ID… [--task ID] [--max-bytes N] [--ttl SECONDS]` | compact | **key**, session, task, facts, max_bytes, ttl_secs | compacted with fact, sources, expires_at |
| `attach SESSION TASK --fact ID…` | attach | **key**, session, task, facts, budget | attached with task, facts |
| `forget SESSION FACT` | forget | **key**, session, fact | forgotten |
| `reindex` | reindex | **key** | reindexed with fact count |

Bind once. Space labels follow the profile-label grammar. `add` reads a nonblank UTF-8 body of up to 4,096 bytes from stdin. Supply a non-secret source of 1–256 bytes. The CLI defaults to private session knowledge. Default lifetime is one day for facts and summaries, one hour for a grant. Limits are 1–31,536,000 seconds for facts and 1–86,400 seconds for grants. The daemon clamps grants and summaries to source lifetimes. `list` uses an exclusive fact cursor in UUID order and pages of 1–32 rows, default 16.

Repeat `--fact` for each of 1–16 distinct references. Compaction allows 1–4,096 bytes, default 2,048. Search and attach accept `--window`, `--policy`, `--objective`, `--tools`, and `--response`. Their [budget defaults and interpretation](../architecture/context-packing.md#window-accounting) apply to trusted clients. The daemon reserves at least the actual serialized assignment and inbox bytes at dispatch. Rejections leave the task assigned. Never interpret an attachment receipt as provider consumption.

### Managed repositories and checks

The CLI prefix is `workspace`. The RPC prefix is `v1/workspace.` followed by the same verb. See [private repository policy](../architecture/workspaces.md), [check criteria](../architecture/verification.md) and the [offline example](../../examples/workspace.sh). Only the owner chooses paths, programs and required checks. Up to 16 reservations including retired records fit in a store.

| Command | Effect |
| --- | --- |
| `repo NAME`, `list` | Inspect an approved original or list saved leases. The list is a checkpoint view. |
| `reserve NAME SESSION TASK --base SHA --claim PATH` | Reserve a new checkout for the exact assigned task before native binding. Repeat the claim flag for disjoint paths. |
| `create TASK`, `reconcile TASK` | Create once or inspect an interrupted operation against the original reservation. A matching checkout becomes ready. Absence can retire the reservation. Ambiguity requires operator review. |
| `inspect TASK`, `diff TASK` | Fetch a revision fingerprint and status, or review bounded patches. Content is sensitive. Review truncation flags. |
| `check TASK NAME --revision DIGEST` | Authorize the configured check for that revision. A failing check prints evidence and returns a nonzero exit status. |
| `feedback TASK NAME --revision DIGEST --source review --constraint TEXT --remediation TEXT` | Record an attributed finding. Accepts an optional `--location`. Only an independent check can pass. |
| `evidence TASK`, `integration TASK` | Inspect latest findings or preview conflicts and verification readiness for the observed source and destination commits. No merge follows. |
| `retire TASK --revision DIGEST` | Remove only a clean managed checkout matching the inspection. Keep its branch. |

Use a durable request key for reserve, create, reconcile, check, feedback and retire. A lost connection leaves the job running. A daemon restart records an interrupted attempt without retry. Inspect the lease, worktree metadata, retained branch and external effects before reconciliation. Registration, plan dispatch and Git remain independently authorized.

### Profiles and turns

The CLI defaults to `fake`. A profile label is 1–64 case-sensitive ASCII letters, digits, underscores or hyphens. Multiple fake labels are allowed. The daemon registers one automated profile for each of `codex`, `claude` and `antigravity`. Each can own several logical sessions. [Direct Claude Code accounts](../desktop.md#personal-and-company-claude-accounts) have no daemon registration and cannot receive tasks or chat messages. Read [experimental profile setup](../providers/setup.md) before invoking any native operation. A real turn may send source code off-device, incur charges or execute tools.

- `providers` reads the compiled inventory offline. It does not report installation, sign-in or negotiated features.
- `profile discover` looks up an explicitly trusted label in private `providers.json` and **executes its binary with `--version`**, even during initial pin discovery. It verifies compatibility and returns the computed digest. `pinned` reports whether an expected digest was supplied and matched. Discovery alone creates no durable registration.
- Native registration requires a pin and repeats the compatibility checks. The store binds the provider and policy digest. Later launches recheck the binding. There is no in-place rebinding. In `profile list`, use `adapters` for the label-to-provider map. The legacy `provider` field is `fake` if no native profiles are registered and `mixed` otherwise.
- `profile sessions` launches a separate native query for a registered profile. Only the first bounded page for the configured workspace is considered. Codex requests up to 16 entries and Antigravity returns up to 64 matching IDs when supported. Claude and the fake have no native listing. Listing cannot import or attach to a conversation.

Create a local session, assign a task and execute it with both returned UUIDs. The fake accepts only `count` and `report` and requires messages. Its `completed` reply includes `task`, `output` and nullable `acknowledged_through`. A fake report can contain runtime-local sender labels. Continue using the daemon UUIDs for commands.

A native task takes a nonblank instruction of up to 4,096 UTF-8 bytes. Subsequent turns on the same local session request continuation using the daemon's bound native ID. A `provider_completed` reply contains `task` and `output`. There is no per-message receipt. Offered messages leave the inbox as [unconfirmed](../architecture/messaging.md#offers-expiry-and-receipts), even on success. Output is bounded at 32 KiB of text and 60,000 bytes when encoded as a JSON string.

Up to eight independent turns can be reserved. Each session can hold one task. Ancestors and descendants cannot run together. A send requires a live parent-child route or an explicit peer grant. A full queue rejects new messages. [Separate worker limits](../architecture/orchestration.md#current-execution) apply to probes, listings and turns.

### Inspection and live controls

`session inspect` returns the session UUID, nullable assigned or running `task`, `running`, `listening`, `pending_approval`, optional `preview` and [observed metadata](../../crates/protocol/src/provider.rs). Poll it over separate connections. This is a snapshot and can skip updates.

- `running` means a daemon attempt exists, including preflight, permission waits and cleanup. The provider may never have received a prompt. Outside an attempt, inspection uses the last committed observation or empty defaults.
- `preview` is an ephemeral tail of assistant text, up to 4,096 UTF-8 bytes. It can be absent or withheld. Only the execution receipt determines success.
- `observed.native_id` identifies a provider conversation. `observed.capabilities` can be null before negotiation. Its booleans are `list`, `resume`, `steer`, `interrupt`, `approvals`, `usage` and `children`. A false value includes unsupported, unverified or policy-disabled functionality.
- `observed.activity` holds up to 32 recent tool, child, permission and steering observations. `omitted` counts evicted entries. Native children have no local control rights or local session UUID.
- `observed.usage` can supply `input` and `output` counters with a `turn` or `cumulative` basis. Never sum cumulative snapshots. `observed.context` reports context occupancy as `used` and `size`. It cannot establish cost. Missing observations and counters are null.

`session steer` targets a matching live task that advertises steering. A lost response leaves delivery uncertain. `session interrupt` asks the daemon to stop a matching native attempt and withdraws outstanding approvals. A provider may support no confirmed interrupt. Read `task result` to distinguish normal completion, confirmed interruption and unknown outcome. Neither control has a durable retry key. Never retry blindly.

`session cancel` closes a logical subtree between turns. A running descendant also blocks cancellation. Repeating cancellation is safe. Other terminal states reject direct cancellation. A confirmed interrupt only cancels the task and leaves its session idle.

### Approval watch and decision

Host approvals default to denied. Enable them only for a trusted profile before registration. A tool may execute outside a provider sandbox. Review the complete action and refuse any request whose effects are unclear. The host can mediate only requests the provider actually exposes.

1. In one terminal run `superquinch --json approval watch SESSION`. In another, check `session inspect SESSION` for `listening: true` before executing the task. The daemon permits one waiting listener per session and eight in total. A watch returns one challenge or expires after 30 seconds. A custom client must keep the stream open without sending more data. EOF or another byte while waiting withdraws the listener.
2. Review `challenge.session`, `task`, `profile`, `workspace`, `tool` and the complete JSON `arguments`. The challenge's `id` is a fresh UUID distinct from the JSON-RPC ID and execution key. Its `digest` is a lowercase SHA-256 scope check covering that ID, the attempt, session, task, profile, workspace, policy binding and exact action. Same-user IPC authenticates callers. A digest alone grants no authority.
3. From a new connection, use `superquinch approval deny SESSION ID DIGEST` to refuse, or explicitly choose `allow` for that one reviewed action. Send the supplied challenge ID and digest unchanged. The decision deadline is 30 seconds from challenge creation, independent of the watch deadline. Positive decisions recheck the private profile. Each later action requires a fresh listener.
4. `decided` confirms the local decision reached the handler. A later `permission_resolved` event records the host decision. Neither proves that the provider received it or ran a tool. New provider events, cancellation, expiry or failed persistence can still prevent forwarding. A denial may allow the provider to continue with a different action.

Missing listeners, stale or replayed challenges, changed scope and unsupported requests cannot grant permission. Only one challenge can be outstanding per attempt. The host limits the encoded scope to 8,192 bytes, the tool label to 128 bytes and the number of requests to 32 per turn. No preview, pending decision or listener survives restart.

## Framing and retry

Open one authenticated stream for one request. Write compact UTF-8 JSON followed by LF, up to 65,536 bytes excluding LF. A partial frame, invalid UTF-8, timeout or overrun closes that connection. Only individual requests are supported. The server never dispatches notifications as commands and sends no notification response. Arrays and batches are unsupported. The client reads one frame, checks its correlation ID and closes. On Windows the server allows a bounded interval for the peer to consume the final write.

The daemon accepts up to 32 connection tasks with separate five-second frame read and write deadlines. The CLI allows two seconds to connect and ten for launch readiness. Its reply deadline is 360 seconds for execution or steering, 65 for registration, discovery, native listing, watching or stopping, and 20 for other requests. A client timeout never establishes the outcome of a submitted turn.

```json
{"jsonrpc":"2.0","id":7,"method":"v1/session.create","params":{"key":"11111111-1111-4111-8111-111111111111","profile":"local","parent":null}}
```

```json
{"jsonrpc":"2.0","id":7,"result":{"type":"created","session":"c081cd28-61ff-4d67-af3f-b6ea658dfa0a"}}
```

The request ID can be an unsigned 64-bit integer or 1–64 UTF-8 bytes of non-control text. It correlates one transport response. The mutation key identifies one accepted command within the store across connections and restarts. The server hashes a canonical typed request and stores the digest with its receipt. Retrying the same request returns the committed outcome under the new transport ID. Reuse with different parameters fails. A policy rejection before admission leaves the key unused. A lost reply does not revoke admission. Retry an uncertain keyed mutation with its original key. The CLI includes `request_key` in JSON errors for uncertain submissions when available. A new key can create new work.

While execution is pending, both `task result` and a duplicate execution with the same key return `-32009`. Inspect the session and query the result later. A native registration probe runs before the key is committed, so concurrent retries can repeat the version probe.

Plan-wide submission, preparation, control and update events appear in each reserved member's filtered history with `plan_member` equal to the requested session. An individual attempt still belongs to its actual owner. Global history retains one event per decision without the annotation.

Start history at `after=0`. The limit is 1–128, with a CLI default of 128. The cursor is exclusive. Use `next` until it reaches `head`. A filtered page scans at most 1,024 rows, so `next` may advance with zero matches. Events omit input and output bodies. They cover profile binding, session creation and transitions, assignment and outcome, message enqueue and receipt, unconfirmed delivery and sanitized failures. They cannot reconstruct deleted inputs or prove that any process is alive.

Graph history includes `plan_submitted`, `plan_attempt`, `plan_rejected_step` and `plan_updated`. Delivery changes include `route_changed` and `message_evicted`. A `native_child` observation can repeat across tasks and grants no authority. Native events carry local session and task UUIDs. `native_bound` includes the accepted native ID. `permission_resolved` includes an `allowed` boolean and omits arguments. `native_observed` includes nullable usage on turn resolution. Consult `task result` for the specific failure behind a broad `provider_failed` event.

## Errors and recovery

| Code | Meaning and response |
| --- | --- |
| -32700, -32600, -32601, -32602 | Check JSON, request shape, method and arguments, respectively |
| -32603 | Internal failure. Check the owner, reconnect and retry with the original mutation key |
| -32001 | Use a compatible protocol version |
| -32002, -32003, -32004 | Check references, existing profile name or current assignment |
| -32005, -32006, -32007 | Access denied or suspected credential, budget reached, or capability unavailable |
| -32008 | Worker, launch or provider failure. Check setup, capacity, instructions and session history |
| -32009 | Execution pending, conflicting turn, occupied listener or unavailable capacity. Inspect before retrying |
| -32010 | Key belongs to a different request. Inspect prior work before deciding on a new request |
| -32011 | Unknown outcome after lost or invalid response, timeout, cleanup failure or unresolved restart. Review external effects |
| -32012 | Invalid or changed profile policy, unsafe paths, pin mismatch or authentication required. Check provider setup |
| -32013 | Version probe failed or reported an unqualified version |
| -32014 | Provider confirmed interruption. The task is cancelled and the session is idle |
| -32015 | Listener deadline elapsed or challenge expired, cancelled, reused or outside its scope |
| -32016 | Provider rate limit. Respect the service limit. There is no automatic retry or account switching |
| -32020 | Invalid graph, join, owner binding, timing or budget. Check the scheduling limits |
| -32021 | Invalid memory input, scope, grant lifetime or context budget. Access denial uses -32005 |
| -32030, -32031 | Unknown repository or lease, policy or metadata mismatch |
| -32032, -32033 | Checkout conflict or stale revision. Inspect claims, locks, dirty paths and criteria |
| -32034 | Operation interrupted. Reconcile ownership before further work |
| -32035, -32036 | Correction budget closed or Git/check launch unavailable |
| -32090 to -32094 | Client-side connection, deadline, response, directory or startup failure |
| -32095 | Offline store operation rejected. Check exclusive ownership, path, compatibility, space and unfinished plans |

The [maintenance commands](../implementation/recovery.md) use file and endpoint ownership directly. They expose no remote restore method. A failed startup audit requires investigation with the original store preserved.

Closing a client leaves accepted turns running. `daemon stop` closes admission, drains accepted commands, withdraws approval authority, requests interruption of active native turns and waits for jobs to finish. Idle and assigned work survives a clean stop.

After a crash use `daemon start`, then inspect `session list`, `session history` and `task result`. For startup diagnostics run `daemon run` in the foreground. The daemon never replays an unresolved execution or signals a persisted PID. A restarted owner keeps unrelated pending assignments and unoffered messages. For each uncertain turn it records a disconnected task and session, marks pending input unconfirmed and cancels descendants. Inspect provider history and workspace effects before any replacement work. See [recovery semantics](../architecture/session-lifecycle.md#recovery-boundary) and [the original commit decision](../decisions/0005-local-daemon.md).
