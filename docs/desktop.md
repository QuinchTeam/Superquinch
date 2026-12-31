# Superquinch desktop

[Install the desktop app](../INSTALL.md#desktop) and open it. Connect accounts once, then choose where each session works. Codex and Antigravity can run team chats. Claude subscription sessions open in Claude Code’s own terminal. You do not need to type setup commands or supply an API key.

The desktop is a **pre-release**. The current adapters require exact versions. A real provider may read your project, send data off-device or charge your account. The service keeps prompts, results and chat history in **plaintext on this computer**. Keep credentials and other sensitive material out of chat.

## Open the app

1. Open `superquinch-desktop`, or `superquinch-desktop.exe` on Windows. The app tries to attach to the current user's local service.
2. If prompted, click **Start local service**. This starts a background copy of the same program. It can resume eligible scheduled work. Closing the window leaves the service and admitted tasks running.
3. If the app asks to update the service, finish pending work and keep other clients idle. Preserve a [backup](implementation/recovery.md) before upgrading valuable state. Select **Restart service** and review the confirmation. The same store keeps your profiles, sessions and history. Older software may reject new records.
4. Click **Light mode** or **Dark mode** at the bottom of the sidebar. The preference stays with this local store. The initial theme is dark.

**Already connected?** Click **New session**. Your existing Codex or Antigravity profile can lead a new chat. Earlier CLI and editor sessions remain available for inspection. A new chat starts a new conversation.

## Connect a harness

1. Open **Harnesses** and select **Connect**. Confirm the installed program or click **Browse** to find it. Verify the publisher. A matching name alone cannot establish trust.
2. Give the account a short label. Choose **Review connection**. Check the program, required version and fingerprint. No project is required here.
3. Click **Trust and connect** and confirm the system dialog. The app verifies the version and saves the account on this device. It manages separate private folders in the background. It never imports your usual login files.
4. Sign in using the provider’s own flow. A saved profile alone cannot confirm access. Use **Manage** to return to an account.

| Installed program | How to sign in | Where to chat |
| --- | --- | --- |
| Codex 0.169.0 | **Sign in with ChatGPT**. If asked, use **Open sign-in page** and enter the device code yourself. Your account must allow device login. | **New session**, then team chat. The adapter requests read-only access. |
| Antigravity CLI 1.6.4 | Select `agy`, then **Sign in with Google**. Choose the Google account with your [Google AI plan](https://antigravity.google/docs/plans/). The CLI opens its browser when it requests sign-in and offers this method. | **New session**, then team chat. Google determines eligible models and quotas. |
| Claude Code 2.1.353 | **Sign in with Claude Code**. Complete the provider’s prompts. Return to Superquinch and select **Check sign-in**. | **New session**, then **Claude Code** if both modes are available. Choose the account and **Open Claude Code** or **Resume session**. |

### Personal and company Claude accounts

Use `claude-personal` for the first connection. Return to **All harnesses**, choose **Add account** beside Claude Code and save `claude-work`. Sign in separately. Verify the account and organization in Claude Code each time. Your organization must permit Claude Code and grant your seat access. Separate settings and histories share the same OS permissions. Keep unrelated trust domains under separate OS users.

Claude subscription messages, approvals and session selection happen **in Claude Code**. The app can launch it from a team’s folder but cannot assign it work, read the terminal or import its replies. [Anthropic’s rules](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use) limit how third-party applications can use subscription sign-ins. Sign-in status cannot prove your plan, organization or future billing. The native launcher supports Linux with Ptyxis, GNOME Terminal or XTerm. The Windows console path needs live verification. macOS terminal launch is unavailable.

### Choose a folder for a session

- **No project** starts a team chat in its own private working directory. Standalone Claude Code uses its account’s private starting directory. No project is required for general questions.
- **Choose folder** sets the working directory for this session. Use a trusted project. Team members share that folder, including workers added later. This choice does not sandbox the program. **Change folder** or **Remove folder** is available before you start.
- To change projects later, start a new session with the same account. **Team** shows the selected folder. Replacing or moving the directory blocks further launches there. Original chats from earlier builds keep their original bindings. Keep their original directories in place.
- With a saved Claude account, **Team** also offers **Open folder in Claude Code** for chats with a folder you chose. Review the account and location. A separate Claude terminal may change files while the team is working. Coordinate edits yourself.

The desktop supports one Codex and one Antigravity account per store, plus up to eight native Claude accounts. See [provider evidence](providers/desktop-evidence.md) for the exact checks.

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
- Model, reasoning effort, fast mode, service tier, usage and subagents appear only from a provider report. **Unknown** means there is no usable evidence. These fields are read-only. Effort reports a setting. Private reasoning stays hidden.
- A harness may spawn native subagents when its own capabilities and permissions allow. These appear beneath the reporting session. An unknown parent stays unknown. The UI does not control native subagents individually. Finished turns show the last observed evidence, which can be incomplete.
- A lead can propose assignments and synthesize selected replies. It has no standing authority to spend on workers, forward information, approve a tool request or create new sessions. New desktop profiles disable interactive tool approvals. Existing authorized policies keep their approval rules.

## Stop, resume or recover

Closing the window detaches the UI. Reopen the same app to recover the saved chat, check running work or withdraw a queued delivery. Unsent text in the composer is local to the window. Use the power button to **Stop local service** for all clients. Confirm only after work finishes. A changed cursor or busy service prevents a normal stop.

If the service itself restarts, queued chat input that never started appears as **Unsent**. Use **Restore draft** on an open member to check and resend it. A previously dispatched operation may have reached a provider. Inspect its outcome before retrying. A failed or cancelled session keeps its history. Start another session for new work.

Each message is limited to 4,096 UTF-8 bytes, including any planning instructions. A member can have eight queued turns. A chat accepts 128 posts including member additions. Earlier history is paged six posts at a time. The store also has [global limits](protocols/local.md). There is no automatic cleanup of chat history.

| Symptom | What to check |
| --- | --- |
| No installation suggested | Graphical launchers may have a shorter search path than your terminal. Browse to a trusted standalone installation outside Git checkouts. |
| Superquinch cannot verify the installation folder | Choose a trusted native installation in a private folder or a system installation. On Linux a link such as `~/.local/bin/claude` can work when both the link and its target pass the [installation checks](architecture/supervision.md#trust-and-discovery). Superquinch never changes their permissions. |
| Fingerprint, file or workspace changed | Review the original installation and selected folder. Restore a changed pin or directory before resuming that chat. Never copy login files. |
| Folder unavailable | Choose an existing local folder outside private app data and managed worktrees. The service rejects linked directories and certain automatic harness settings. Keep required organization controls in place. |
| Registered but sign-in failed | Review **Harnesses** and **Manage**. Check the account's supported provider-managed method. Keep one-time codes private. An account administrator may restrict these flows. |
| A reply is missing after a disconnect | Reconnect and inspect the chat and timeline before submitting again. Successful submission confirms local acceptance only. |
| All workers are waiting | Inspect active sessions, pending approvals, exclusive workspace use and limits. A queued turn can still be withdrawn independently. |

For validation coverage and current platform limits see [qualification](testing/qualification.md). Native connection controls have offline test coverage. Real sign-in, paid turns and account separation require operator verification.
