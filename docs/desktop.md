# Superquinch desktop

Use a local coding harness to lead a session. Give other harnesses their own work and review their replies in one chat. You choose who gets each message. No editor or terminal is needed after [building or installing the desktop app](../INSTALL.md#desktop).

The desktop is a **pre-release**. The current adapters require exact versions. A real provider may read your project, send data off-device or charge your account. The service keeps prompts, results and chat history in **plaintext on this computer**. Keep credentials and other sensitive material out of chat.

## Open the app

1. Open `superquinch-desktop`, or `superquinch-desktop.exe` on Windows. The app tries to attach to the current user's local service.
2. If prompted, click **Start local service**. This starts a background copy of the same program. It can resume eligible scheduled work. Closing the window leaves the service and admitted tasks running.
3. If the app says the service predates desktop chat, finish pending work and keep other clients idle. Preserve a [backup](implementation/recovery.md) before upgrading valuable state. Select **Restart service** and review the confirmation. The same store keeps your profiles, sessions and history. Older software may reject new records.
4. Click **Light mode** or **Dark mode** at the bottom of the sidebar. The preference stays with this local store. The initial theme is dark.

**Already registered a profile?** Click **New session**. A profile such as `personal` can lead a fresh chat. Existing CLI and editor sessions remain available for inspection. Starting a new chat cannot import an earlier conversation or undo an earlier failure.

## Connect a harness

Start with an installation you trust. Superquinch does not download a harness or read the credentials from your usual home.

1. Open **Harnesses** and click **Connect** for one provider. This checks local program names. A match has no authority to run. Use **Browse** if the program is missing or the suggested installation is wrong.
2. Choose a profile name and **Project folder**. Review the exact executable, project and optional dedicated profile home. Leaving the home blank creates a private one. The profile stays bound to its project. Avoid checkouts containing untrusted instructions.
3. Select **Review connection**. Verify the resolved installation, expected version, fingerprint and tool approval policy. Click **Trust and connect**, then confirm the system dialog. This runs the selected executable for its version and saves a private policy. Registration sends no objective and does not confirm account access. If registration fails after saving, review the saved connection before retrying.
4. Complete the provider-specific step below. A previously authorized dedicated home can continue under its original account. Use **Manage** to review a saved connection again.
5. Choose **New session** or **Use as lead**. Return to **Harnesses** to connect another provider.

| Local program | Current connection path | Important limits |
| --- | --- | --- |
| Codex 0.169.0 | Click **Sign in with ChatGPT**. If Codex requests device authorization, click **Open sign-in page**. Use the code yourself on the official page. | Device authorization must be enabled for that account. Codex manages its dedicated home. The adapter requests a read-only sandbox. |
| Claude Code 2.1.353 | Choose your private `anthropic-api-key.txt` with **Choose private file**. A managed foreground service can instead supply the API environment. | Text-only API mode. Claude.ai subscription login and tools are unavailable here. Key acceptance is checked on the first real turn. |
| Antigravity CLI 1.6.4 | Click **Sign in with Google**. If the CLI requests authentication and offers personal OAuth, follow its browser prompt. | Select the `agy` executable. The CLI must support the negotiated flow. Some desktop or managed environments may prevent the browser opening. |

Only use a Claude key supplied for this purpose. The file must contain a single API key in its own private directory, outside repositories, other profile homes and the service store. The OS must restrict the directory and file to their owner. The native picker passes the selected path. The launcher opens it only for the configured profile. The webview never receives the key. Do not select a login cache, paste a key into a prompt or change an existing profile to a different identity.

There is one approved profile per real provider per store. You can use it for several independent sessions. Different trust domains need separate OS accounts. The built-in development fake is hidden from the harness picker. See [setup and limitations](providers/setup.md) and [provider evidence](providers/desktop-evidence.md).

## Work as a team

1. Click **New session** and select the **Lead**. This harness gets your messages by default. Choose **Add worker** once per extra session. Selecting the same profile again opens an independent conversation.
2. Give the session an optional local name. The sidebar search can find it later. Only your objective goes to the selected harnesses. Enter a small objective, for example *Review the retry policy. Check whether closing the window loses work.* A blank objective opens the chat without running a provider.
3. With workers selected, choose **Everyone** to send the same objective to each member, or **Lead plans first** to ask only the lead for candidate assignments. Expand the planning instructions to see exactly what will be sent. Select **Start session**.
4. With a plan, choose **Review draft**, check the text and recipient, then **Send**. Repeat for each assignment you want to run. If the response is free-form, address each worker yourself. A suggestion cannot start a turn, change permissions or add a harness.
5. In **Team**, see which sessions are live. In a narrow window, use the **Team** button to switch views. Open **Live details** or **Last reported details** for model settings and usage. The team can include up to eight sessions. Use **Add worker** to bring in another fresh session without sending earlier messages.
6. Use **To** to choose the lead, an individual worker or **Everyone open**. Press Enter to send or Shift+Enter for a new line. Sending to a busy worker queues a separate turn. Use **Withdraw** while that delivery is still queued. Once dispatched, use **Session details** for supported interventions.
7. Choose **Quote for lead** on a worker reply to prepare an editable message. With multiple worker replies, **Draft a summary request for the lead** uses the latest completed answer from each worker on the visible page. Review the material before forwarding it across profiles. Nothing is shared until you send.

A harness receives its own conversation and explicitly addressed input. It has no automatic access to the other transcripts. Members may still have access to the same project files. Separate sessions do not provide OS isolation. Some read-only or text-only sessions can run in parallel. Other work waits for exclusive access. A queued update starts a billable turn when admitted. It never redirects a live task.

### Understanding the live view

- Chat refreshes roughly every second. A short turn may finish between reads. A streaming preview is provisional. Check the final status. **Session details** shows the event timeline, work, controls and provider activity.
- Model, reasoning effort, fast mode, service tier, usage and subagents appear only from a provider report. **Unknown** means there is no usable evidence. These fields are read-only. Effort is a setting, not a private reasoning transcript.
- A harness may spawn native subagents when its own capabilities and permissions allow. These appear beneath the reporting session. An unknown parent stays unknown. The UI does not control native subagents individually. Finished turns show the last observed evidence, which can be incomplete.
- A lead can propose assignments and synthesize selected replies. It has no standing authority to spend on workers, forward information, approve a tool request or create new sessions. New desktop profiles disable interactive tool approvals. Existing authorized policies keep their approval rules.

## Stop, resume or recover

Closing the window detaches the UI. Reopen the same app to recover the saved chat, check running work or withdraw a queued delivery. Unsent text in the composer is local to the window. Use the power button to **Stop local service** for all clients. Confirm only after work finishes. A changed cursor or busy service prevents a normal stop.

If the service itself restarts, queued chat input that never started appears as **Unsent**. Use **Restore draft** on an open member to check and resend it. A previously dispatched operation may have reached a provider. Inspect its outcome before retrying. A failed or cancelled session keeps its history. Start another session for new work.

Each message is limited to 4,096 UTF-8 bytes, including any planning instructions. A member can have eight queued turns. A chat accepts 128 posts including member additions. Earlier history is paged six posts at a time. The store also has [global limits](protocols/local.md). There is no automatic cleanup of chat history.

| Symptom | What to check |
| --- | --- |
| No installation suggested | Graphical launchers may have a shorter search path than your terminal. Browse to a trusted standalone installation outside Git checkouts. |
| Fingerprint, file or workspace changed | Stop. Review the original installation, key-file identity and project. An existing profile cannot silently switch to a different executable, workspace or home. |
| Registered but sign-in failed | Review **Harnesses** and **Manage**. Check the account's supported provider-managed method. Keep one-time codes private. An account administrator may restrict these flows. |
| A reply is missing after a disconnect | Reconnect and inspect the chat and timeline before submitting again. Successful submission confirms local acceptance only. |
| All workers are waiting | Inspect active sessions, pending approvals, exclusive workspace use and limits. A queued turn can still be withdrawn independently. |

For validation coverage and current platform limits see [qualification](testing/qualification.md). Native connection controls have offline test coverage. Real sign-in, paid turns and account separation require operator verification.
