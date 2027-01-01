# Release notes

## 0.1.0 · Unreleased

Initial development candidate. No official release artifacts or stable compatibility guarantee exist yet.

- Connect installed harnesses in the [desktop app](docs/desktop.md). Review fingerprints, start the local service and use provider-managed sign-in where supported. Desktop setup has no key field. Open personal and work accounts directly in Claude Code. Automated Claude remains a separate administrator-configured API integration.
- Choose a project per new session or leave it empty. A private folder grant follows team members and survives a service restart. Earlier chats keep their initial working directory.
- Recognize native Linux harnesses installed under private folders, including Claude Code symlinks. Explain when Superquinch cannot verify the installation folder.
- Match the Linux launcher, Wayland app ID and X11 window class for taskbar icons.
- A Codex lead can create or reuse Superquinch workers, assign briefs and review their reports. Limit assignments per request and approve specific accounts. Direct updates and manual planning remain available.
- Route [Codex lead assignments](docs/providers/codex.md#desktop-delegation) directly on new and resumed threads so the default setup works without the Code Mode helper. The lead sees how many new workers the current request allows.
- Codex workers can [require one to six native subagents](docs/desktop.md#choose-models-and-effort) per turn. The team view shows when Codex reported none. Replies and lead reviews include observed counts and flag unmet requirements without retrying the task.
- Use one session picker for all harnesses. Exchange briefs and reports manually with personal or work Claude Code subscriptions.
- Choose supported models, reasoning and speed per member. Configure native agent use where supported. Distinguish preferences from last reported settings.
- Monitor the lead, workers and reported subagents on a [team map](docs/desktop.md#understanding-the-live-view). Follow assignment and review activity, open a node for details, and resize or hide chat.
- Read aligned Markdown tables, nested lists, checklists, quotes and code. Inspect source addresses without leaving the conversation.
- Select ordinary Git projects with unrelated harness metadata. Review precise folder guidance when blocked.
- Inspect reported settings, token counts and nested native agents. The desktop has a new icon and remembers light or dark appearance.
- Preserve pre-upgrade state. Chat records and enriched observations may be unreadable in older builds.
- Run a local service from the CLI and reconnect through a terminal, desktop dashboard or ACP-compatible editor. Start with a deterministic fake and no external credentials.
- Run one objective across two to four [editor roles](docs/providers/zed.md#run-a-team). Track the plan, cancel its outstanding work or reload the results after a restart.
- Schedule bounded task graphs, route messages with explicit grants and acknowledgments, and select revocable context through scoped full-text retrieval.
- [Pause or resume scheduling](docs/architecture/scheduling.md#pause-and-resume) from the CLI, terminal or desktop. Prepare a plan without starting its first attempt.
- Reserve Git worktrees and run approved verification checks on supported Unix systems. Inspect changes and conflicts before taking manual integration action.
- Reconcile interrupted turns and verify historical evidence before service startup. Use [offline upgrade and rollback](docs/implementation/recovery.md) to preserve earlier stores.
- Find [local harness candidates](docs/providers/setup.md#find-local-programs) with `providers --installed` without starting them or reading sign-in state.
- Connect experimental Codex, Claude Code and Antigravity adapters with user-managed installation and authentication. See [provider constraints](docs/providers/setup.md) before enabling them.
- Fix [Codex follow-ups](docs/providers/codex.md#stored-and-loaded-threads) and discovery of unloaded threads. The dashboard points failed tasks to their recorded errors. Existing failed sessions remain closed.

### Before adopting

One OS user controls a plaintext store. Use separate accounts for different trust domains. Only the fake is qualified without external services. Multiple real logins for a single provider, native JetBrains workflows, Windows worktree execution and broad desktop compatibility remain unqualified. Read the [qualification record](docs/testing/qualification.md) and [security policy](SECURITY.md).

The source schema is version 4. An older database can migrate on open. Back it up before switching. A session's persisted identity never proves a provider process is still running. Review any uncertain external effect before retrying it.
