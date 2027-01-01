# Superquinch desktop

[Install the desktop app](../INSTALL.md#desktop) and connect your accounts. In **New session**, one picker lets you choose a Codex lead, chat with Antigravity or open Claude Code in a terminal.

This **pre-release** requires the versions below. Providers may read your project, send data off-device or charge your account. The service stores chat history in **plaintext on this computer**. Keep credentials and sensitive material out of chat.

## Open the app

1. Open `superquinch-desktop`, or `superquinch-desktop.exe` on Windows. Click **Start local service** if prompted. The service can resume eligible scheduled work and keeps running when you close the window.
2. If an update is required, finish pending work, keep other clients idle and [back up](implementation/recovery.md) valuable state. Select **Restart service** and review the confirmation. Older software may reject new records.
3. Switch between **Light mode** and **Dark mode** at the bottom of the sidebar. The store remembers your choice.

**Already connected?** Continue a chat in the sidebar or [start a new conversation](#work-as-a-team).

## Connect a harness

1. Open **Harnesses** and select **Connect**. Check the installed program or click **Browse**. Verify the publisher.
2. Give the account a short, non-sensitive label. Select **Review connection** and check the program, required version and fingerprint.
3. Click **Trust and connect** and confirm the system dialog. The app checks the version and saves a private account folder without importing login files.
4. Sign in through the provider. Use **Manage** to return to a saved account.

| Installed program | How to sign in | Where to chat |
| --- | --- | --- |
| Codex 0.169.0 | **Sign in with ChatGPT**. If asked, use **Open sign-in page** and enter the device code yourself. Your account must allow device login. | Choose Codex as the coordinating lead or a worker. The adapter requests read-only access. |
| Antigravity CLI 1.6.4 | Select `agy`, then **Sign in with Google**. Choose the account with your [Google AI plan](https://antigravity.google/docs/plans/) in the browser. | Chat directly, run a manually managed team or make Antigravity available to a Codex lead. |
| Claude Code 2.1.353 | **Sign in with Claude Code**. Complete the provider’s prompts, then select **Check sign-in**. | Choose the account marked **(interactive)** and click **Open Claude Code** or **Resume session**. A Codex lead can also prepare a [manual handoff](#return-a-claude-code-report). |

### Personal and company Claude accounts

For example, save `claude-personal`, return to **All harnesses** and click **Add account** beside Claude Code to save `claude-work`. Sign in separately. Check the account, organization and seat access in Claude Code. Both accounts share your OS permissions. Use separate OS users when you need isolation.

Review the account, folder and settings in the system dialog. Subscription messages, approvals and session selection happen **in Claude Code**. Superquinch never types prompts into the terminal or reads its replies. See [Anthropic’s sign-in guidance](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use).

The native launcher supports Linux with Ptyxis, GNOME Terminal or XTerm. The Windows console path needs live verification. macOS terminal launch is unavailable.

### Choose a folder for a session

- **No project** gives each team chat a private working directory. Claude Code uses its own account’s starting directory, including for handoffs.
- **Choose folder** shares a trusted working directory with the team, including later workers. The folder choice provides no sandbox. Use **Change folder** or **Remove folder** before starting.
- Check the folder in **Team**. Moving or replacing it blocks further launches there. Start a new session to change projects. Older chats retain their original folders.
- For an explicitly chosen project, expand **Open folder in Claude Code** in **Team**, select the account and click **Open Claude Code**. Coordinate edits if the team is using the same files.

The desktop supports one Codex and one Antigravity account per store, plus up to eight native Claude accounts. See [provider evidence](providers/desktop-evidence.md) for the exact checks.

## Work as a team

1. Click **New session** and choose **Codex** in the **Lead** picker. Automatic delegation is on by default.
2. Open **Worker access**. Select 1–8 accounts that may receive assignments and return reports. The lead sees their labels. Its own account starts selected. **Tasks per request** defaults to 3 and ranges from 1 to 7.
3. Optionally use **Add worker** to set up numbered sessions. Adding a Codex or Antigravity worker also selects its account under **Worker access**. Reusing an account creates independent conversations. **Claude Code (handoff)** permits a manual brief. The CLI’s `fake` provider is unavailable here.
4. Enter an optional local name and your objective, then click **Start session**. With **Auto-delegate**, the lead receives the objective first. It can ask for clarification, reuse approved workers or start new ones. A blank objective opens the chat without starting a provider turn.

Try this with **No project** and the default Codex account. Leave the worker list empty.

```text
Our checkout will be offline Friday from 08:00 to 08:15 UTC.
Draft a two-sentence notice for shoppers.
Independently list questions shoppers are likely to ask.
Use both reports to revise the notice and flag missing facts.
```

Check **Lead assigned** to see what each worker received. The lead can include information from its conversation in assignments across providers. Check the account labels and shared files before sending.

When automatic assignments finish, Superquinch returns their reports together for one lead review. Reports can be shortened, withheld or missing. Check each worker’s reply for detail. The review cannot delegate again. Claude reports return separately.

**Two assignments can use four provider turns** including the lead’s decision, two worker turns and a lead review. Native subagents, follow-ups, broadcasts and manual reports can use more of your plan or incur charges.

### Keep control of each assignment

With numbered workers and a nonempty objective, choose **Lead plans first**. This turns off automatic delegation. Review the planning instructions and start the session. Only the lead receives the objective. For each proposal, click **Review draft**, edit the assignment and check the recipient. Click **Send** to start that worker. If the lead returns free-form text, write the assignments yourself.

For direct chat, choose **Antigravity** as lead. With workers, **Everyone** sends the objective separately to each selected session. **Lead plans first** requests proposals. Only a Codex lead offers automatic delegation.

### Update a running team

- On the **Team map**, use **Add worker** for a fresh session without prior messages. Workers are numbered in join order. A chat holds up to eight sessions including the lead.
- Open **Team settings** beside **Add worker** to change **Automatic delegation** or **Worker access**. Earlier requests keep their original permissions. Turning delegation off lets Codex discuss plans and summarize updates without assigning tasks.
- Use **To** for a numbered worker or **Everyone open** for a broadcast. Neither starts a delegation round. A new request addressed only to the Codex lead can start one when delegation is on.
- Press Enter to send or Shift+Enter for a new line. **Queue** schedules a separate turn for a busy recipient. It can use your plan when it starts. Click **Withdraw** while queued or open **Session details** once dispatched.
- **Quote for lead** prepares an editable draft. Check for **Summary only** before sending to Codex. This prevents new assignments on that turn, even after editing. With manual routing, **Draft a summary request for the lead** combines the latest completed reply per worker on the visible page. Review drafts before forwarding across accounts.

### Return a Claude Code report

1. Allow the intended personal or work account under **Worker access** and ask the Codex lead for a Claude Code handoff. Look for the account’s **Manual handoff** card. Use **Review earlier Claude handoff** for a pending brief on an older page.
2. Review the brief. Click **Open Claude Code**, confirm the account and folder, then **Copy brief** or select the text manually. Paste it into the terminal and submit it yourself. Opening the terminal sends no chat content. Your Claude prompts and any approved work can use your subscription.
3. Review Claude’s answer and remove anything the lead should not see. Paste or write the relevant findings in **Report for lead** and click **Send report to lead**. This starts or queues a separate lead review. Superquinch labels it as a report you supplied. Check the status for delivery.

### Choose models and effort

Open **Model & settings** for the lead or a numbered worker. **Worker access** sets defaults for new workers. **Requested** shows your choices for a later turn or terminal launch. **Reset settings** restores provider defaults. Active work continues unchanged.

| Harness | What to expect |
| --- | --- |
| Codex | **Load models** asks the connected account for its list without opening a chat or sending a prompt. Choose **Reasoning effort** and **Speed**. **Fast** is selectable only when the model advertises a fast or priority tier. It can use more of your plan allowance. |
| Antigravity | After system confirmation, **Load models** opens an empty Agent Client Protocol (ACP) session in the account’s starting folder and requests its closure. Antigravity may retain it in history. Superquinch sends no prompt or project files for this lookup. Before a turn, the app rechecks the model and **Thinking level** without changing mode or permissions. An unavailable choice stops the turn before your prompt is sent. |
| Claude Code | Choose a model and effort for the interactive launch. Review them in the system dialog. Availability depends on your account and organization. |

Model lookups can contact the provider. If a list is unavailable, use the provider default or enter a known model ID. A subagent model and effort are defaults. Choosing them alone does not request a particular number of subagents.

For a Codex worker, open **Model & settings** or its **Requested** summary and choose **Subagents**.

- **Worker decides** asks the worker to honor explicit subagent requests and use its judgment otherwise.
- **Require 1** through **Require 6** set a minimum for each new turn sent to that worker. To ask two existing workers for four independent answers each, select **Require 4** on both. Use **Worker access** to set defaults for future workers. Subagents can consume additional usage.
- **Off** disables native subagents. Claude Code handoffs support **Worker decides** and **Off** only.

Codex controls tool availability. Superquinch counts distinct new subagents that Codex reports as completed during that turn. **Subagents incomplete** keeps the answer visible, shows the shortfall and informs the lead. Superquinch never retries a shortfall automatically. Earlier replies without counts stay unchanged.

### Understanding the live view

The **Team map** places the lead between worker branches. Select the lead or a worker to send a message, change next-turn settings or open **Session details**. **Show sessions** in the left rail opens search and navigation.

- **Active** marks a running turn. **Idle** means the session is available. **Done** marks a completed result. **Partial** flags an unmet subagent requirement. Check **Approval** before allowing a pending operation.
- Animated lines point outward during assignments and inward during the matching lead review. Native branches show reported activity and briefly reverse when an active child finishes. The map refreshes roughly once a second, so a short turn can finish between reads. Check the receipt in chat for its outcome.
- A dashed branch with **Parent unknown** groups a child with its reporting harness. The harness supplied no confirmed parent. Select a child to inspect it. Only team sessions can receive direct messages. Manual Claude handoffs stay in chat and **Team settings**.
- Select **Live details** or **Last reported details** on a session for effort, speed, tier and token usage. **No subagents reported by Codex** means the current observation has no child entries. **Unknown** means the provider supplied no usable evidence. Private reasoning stays hidden.
- **Worker access** grants no tool approvals. New desktop profiles disable interactive tool approvals. Existing profiles keep their approval rules.

Drag the background to pan or a node to reposition it. A focused node also moves with the arrow keys. Use the wheel or the zoom buttons to change scale. **Fit team to view** restores the layout. **Hide subagents** shows a count on each reporting session. **Pause animation** leaves the map updating. The map respects the system's reduced motion setting. Moving nodes changes only the display.

Drag the divider to resize chat, or focus it and use the arrow keys. Double-click it or press Enter to restore the default width. **Hide chat** gives the map the full workspace. In a narrow window, switch between **Chat** and **Show team map**. Hiding chat keeps your draft.

Replies support Markdown headings, emphasis, strikethrough, lists, checklists, quotes, rules, tables and code. Wide tables and code scroll within the reply. Select a source label to inspect or copy its address or file path. Superquinch never loads linked content or runs reply markup. Code samples, unsupported embeds and unusually large replies stay literal. **Quote for lead** uses the original text.

## Stop, resume or recover

Closing the window detaches the UI. Reopen the same app to recover the saved chat, check running work or withdraw a queued delivery. Unsent text in the composer is local to the window. Use the power button to **Stop local service** for all clients. Confirm only after work finishes. A changed cursor or busy service prevents a normal stop.

If the service itself restarts, queued chat input that never started appears as **Unsent**. Use **Restore draft** for eligible messages to open members. A previously dispatched operation may have reached a provider. Inspect its outcome before retrying. If a restart interrupts automatic collection, review the worker replies and use **Quote for lead**. A failed or cancelled session keeps its history. Start another session for new work.

Each message or manual report is limited to 4,096 UTF-8 bytes, including any planning instructions. A member can have eight queued turns. A chat accepts 128 posts including joins, assignments, handoffs and reviews. Pending reports can reserve space. The desktop keeps a split assignment batch together in the latest view. Earlier history is paged six posts at a time. The store also has [global limits](protocols/local.md). There is no automatic cleanup of chat history.

| Symptom | What to check |
| --- | --- |
| No installation suggested | Graphical launchers may have a shorter search path than your terminal. Browse to a trusted standalone installation outside Git checkouts. |
| Superquinch cannot verify the installation folder | Choose a trusted native installation in a private folder or a system installation. On Linux a link such as `~/.local/bin/claude` can work when both the link and its target pass the [installation checks](architecture/supervision.md#trust-and-discovery). Superquinch never changes their permissions. |
| Fingerprint, file or workspace changed | Review the original installation and selected folder. Restore a changed pin or directory before resuming that chat. Never copy login files. |
| Folder unavailable | Choose an individual project using its real path. Drive roots, your home folder itself, linked directories, account storage, service data and managed worktrees are off limits. |
| Project settings rejected | Superquinch checks the project and its ancestors up to the Git root. Codex rejects `.codex` and `.agents`. Antigravity rejects `.agents`, `.gemini` and `.antigravity`. Claude Code rejects `.claude` and `.mcp.json`, with an exception for an empty `.claude` directory in the selected Git project. Keep required organization controls in place. |
| Registered but sign-in failed | Review **Harnesses** and **Manage**. Check the account's supported provider-managed method. Keep one-time codes private. An account administrator may restrict these flows. |
| A reply is missing after a disconnect | Reconnect and inspect the chat and timeline before submitting again. Successful submission confirms local acceptance only. |
| The lead mentions a missing host executable | Check **Lead assigned** and the handoff cards before retrying. Older services could route assignments through Codex Code Mode. Use the updated service for [direct assignments](providers/codex.md#desktop-delegation). For worker tools, keep the matching `codex-code-mode-host` helper with the trusted Codex installation. |
| All workers are waiting | Inspect active sessions, pending approvals, exclusive workspace use and limits. A queued turn can still be withdrawn independently. |

For validation coverage and current platform limits see [qualification](testing/qualification.md). Native connection controls have offline test coverage. Real sign-in, paid turns and account separation require operator verification.
