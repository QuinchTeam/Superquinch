# Local dashboards

[Desktop team chat](../desktop.md) is the primary interactive client. The desktop can start its own headless copy or attach to the same authenticated local service as the CLI and terminal dashboard. The user selects a private directory at launch or uses the shared default. Closing a dashboard detaches it. Stopping the service is a separate confirmed operation.

## Try it with fake sessions

Build the CLI following the [quick start](../../README.md#quick-start). For the desktop, install the [development dependencies](../../CONTRIBUTING.md#local-setup) and run `cargo xtask setup` followed by `cargo xtask build`. Choose a new private directory outside the checkout. This Linux and macOS example uses the installed CLI.

```sh
state="$(mktemp -d)" && state="$(cd "$state" && pwd -P)"
superquinch --data-dir "$state" daemon start
superquinch --data-dir "$state" profile register workshop
superquinch --data-dir "$state" session create workshop
superquinch --data-dir "$state" tui --once
superquinch --data-dir "$state" tui
target/desktop/release/superquinch-desktop --data-dir "$state"
superquinch --data-dir "$state" daemon stop
```

Quit one window before the next command, or use a second terminal with the same absolute directory. On Windows, use an absolute private path on a fixed local drive and the `.exe` binaries. Run the [plan example](scheduling.md#submit-and-inspect) while watching to populate the Work view. Fake usage is unknown. A listener requires a registered native profile with matching policy and enabled approvals.

## Terminal

Use a terminal with at least 36 columns and 10 rows. Wide terminals show the hierarchy alongside the selected session. Set `NO_COLOR=1` for a monochrome view. For plain text use `superquinch tui --once [--session UUID]`. For a single machine-readable view use `superquinch --json tui [--session UUID]`. An unknown requested UUID fails in single-view mode. These modes never listen for permissions.

| Input | Action |
| --- | --- |
| Up, Down or k, j | Select a session by its full identity |
| 1, 2, 3, 4 or Tab and Shift+Tab | Switch between Session, Timeline, Work and Profiles |
| Page Up, Page Down, Home, End | Scroll the active panel |
| [ and ] then d | Select a managed workspace and request its bounded patch |
| a then v | Arm one listener, then review the operation when one arrives |
| p or u | Review pausing or resuming new attempts across the selected plan |
| s, i or c | Draft a redirection, request interruption or review subtree cancellation when available |
| Ctrl+Y or Ctrl+N | Confirm after reviewing every page or deny a pending permission |
| Esc, r, ? | Return, refresh or display available keys |
| q or Ctrl+C | Detach from the dashboard |

The review freezes the operation and requires continuous page coverage before confirmation. A resize resets the page review. Redirect drafts preserve one line of text. Never include secrets.

## Desktop

The [Svelte application](../../apps/desktop/src/App.svelte) filters sessions locally, shows a timeline, work and activity, and exposes separate review dialogs. Use Tab, Shift+Tab and Enter to navigate. Escape dismisses a dialog. A countdown cannot extend the daemon's approval deadline. Cancelling a session lists the affected descendants. Assistive status announcements, visible focus and forced-colors styles accompany text labels. The one-shot CLI remains usable without a webview.

The native host accepts one optional absolute `--data-dir` at launch. The [local capability](../../apps/desktop/src-tauri/capabilities/dashboard.json) restricts the bundled webview to typed commands. Shared dashboard commands read metadata, return a requested patch or submit a closed control. Chat commands read the selected conversation or act on explicit recipients. Native commands separately expose service start, confirmed stop and upgrade, appearance and [harness setup](../../apps/desktop-host/src/connect.rs). There is no generic shell, arbitrary URL opener or raw RPC forwarding.

A system confirmation binds the reviewed program and digest to a short-lived approval. The app manages account storage. A separate gesture starts provider sign-in. Only a matching Codex challenge can open the fixed device page. A [native folder picker](../../apps/desktop-host/src/projects.rs) holds one selection with a unique token and directory identity. The page cannot supply a path for a launch. New team sessions acquire a fresh folder grant even with no selected project. A Claude subscription opens separately in the provider’s terminal and accepts no chat text from Superquinch. See [ADR 0016](../decisions/0016-desktop-accounts.md).

The model picker calls the native `harness_models` command on explicit request for a verified account. Codex lists models without a thread. Antigravity needs a confirmed, temporary empty session in the account's starting directory. Its history can survive a close request. Only validated choices reach the webview. A preference on a chat post is distinct from a provider observation. See [team controls](../desktop.md#work-as-a-team).

Ordinary monitor polling omits prompts, transcripts and message bodies. The chat window requests the selected page, one inspection per member and unsettled receipts. When the latest desktop page starts inside an assignment batch, the [dashboard](../../crates/dashboard/src/chat.rs) can read one adjacent page. It prepends only the contiguous assignments and handoffs for that same source. A changed total invalidates the read. The host reuses settled results only for the selected window and matching task and member. The first displayed chat can open automatically on reconnect. Keep private screens, sign-in codes, patches and review arguments away from untrusted viewers.

The [team map](../../apps/desktop/src/graph.ts) projects this window into an SVG connection layer and keyboard-accessible Svelte buttons. It groups observations by session and task. A parent index of zero identifies the reporting harness. Missing parents stay visibly uncertain. Position, zoom, chat width and motion controls have no effect on routing. The graph sends no provider commands. Only the existing session controls can address a member.

The [reply view](../../apps/desktop/src/Reply.svelte) renders a bounded set of Markdown tokens as ordinary Svelte elements. The original response remains the source of quotations. HTTP addresses and file references are inspectable text. Replies cannot create external requests, open files or supply executable markup.

## Consistency and intervention

- [Monitor](../protocols/local.md#dashboard-rpc) reads identities, tree, queue counts, live controls and cursor together. Follow-up reads collect the selected observation, active plan or latest matching history and workspace evidence. These reads can span commits. The cache key includes the database revision because a pending check may block inspection without advancing the event cursor. A retry can become impossible without changing the revision. Each refresh rechecks the selected active plan and disables changes if the corresponding owners or assignments have changed.
- The [timeline](../../crates/dashboard/src/history.rs) checks ordering, ownership and cursor progress. It retains up to 128 rows and scans at most the latest 1,024 global positions on catch-up. The earlier indicator warns of a partial window. Use `session history` for the full sequence. Displayed counts reflect observed events and evidence only.
- A refresh, control and patch each have one slot per client. Concurrent duplicate requests fail. The terminal polls every 750 ms while active and retries after two seconds when offline. The desktop polls the monitor every 1.5 seconds and the current chat every second. It coalesces selection changes and ignores stale responses. After five seconds without a fresh read controls expire. A failed connection invalidates cached authority. Only reads retry automatically.
- An armed listener must prove its registration ID. One client can receive the next challenge. An operator decision is bound to the selected session, profile, task, challenge and exact daemon-held scope. The Rust client retains the digest. A changed task, expired grant, mismatched policy or unsafe review text fails closed. The daemon rechecks policy before a grant. The current dashboards leave editor-specific approvals to the ACP bridge.
- A [plan control](scheduling.md#pause-and-resume) affects every member, including sessions outside the selection. Review their IDs before confirming. The dashboard checks selection, cached state, cursor and plan revision. The daemon checks session membership, cursor and revision again before committing. Running turns, deadlines and approval listeners continue. Resume can dispatch pending work immediately.
- Interrupt requests target live task UUIDs. Verify the final outcome in the timeline. Steering requires a negotiated live capability. Subtree cancellation is only available between turns and requires the reviewed cursor at admission. No current adapter advertises a way to suspend a running provider turn. Check the CLI after an unknown outcome before issuing a new command.

## Qualification

An isolated Linux X11/WebKitGTK exercise on 2026-12-30 attached to an older idle service, confirmed its replacement, retained its session and stopped and restarted the replacement. A separate disposable store used a synthetic Codex App Server. The operator selected a lead and two workers, reviewed assignments, queued a follow-up, closed and reopened the window during a turn and drafted a summary. The reported child, partial answer and queue survived UI detachment. Both theme modes and the narrow Team view were exercised. This did not use live authentication.

On 2026-12-30, a Linux x86-64 PTY exercise selected a child, observed queued input, restarted the daemon, recovered the selected view and restored the terminal on quit. A release Tauri window under isolated X11 used three fake sessions in two profiles. It displayed the child task and acknowledgment, disabled controls during a daemon restart and reconnected at the prior cursor. Keyboard confirmation cancelled only the selected child. A separate CLI confirmed the other sessions stayed idle.

A second Linux exercise used a scripted Antigravity peer with two dependent tasks in one session. Both the PTY and the X11 desktop confirmed a scheduling pause by keyboard during the first turn. A CLI steering message let that turn finish. The successor remained ready until explicit confirmation to resume. The selected session’s timeline displayed the pause. When the running task finished, an open desktop resume dialog became stale and withdrew the confirmation button. A fresh review allowed the second task to run. The final plan held exactly two completed attempts. This exercised the [plan controls](scheduling.md) without a vendor account.

Chromium fixture scans with axe reported no violations on wide, narrow, session details, approval and patch views. [Component tests](../../apps/desktop/src/dashboard.test.ts) and [native ACL tests](../../apps/desktop/src-tauri/src/tests.rs) cover separate boundaries. A physical screen reader, platform-specific assistive software, native Windows and macOS window interaction and paid provider runs remain unverified. See [ADR 0011](../decisions/0011-local-dashboards.md).
