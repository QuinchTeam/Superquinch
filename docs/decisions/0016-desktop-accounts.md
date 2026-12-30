# 0016. Separate desktop accounts from session folders

Accepted for experimental desktop use on 2026-12-30. Extends [ADR 0015](0015-desktop-sessions.md).

## Context

Connecting a harness previously required a project and exposed storage choices before the user had a task. A saved identity needs to work in independent chats. Changing the working directory of an existing thread would silently redirect queued work, permission prompts and native resumption.

## Account boundary

The [native review](../../apps/daemon/src/setup.rs) takes a label, provider and executable. New accounts reserve two exclusive private directories beside the service store. One holds provider configuration. The other provides a neutral starting directory outside source trees. The policy binds the initial identities and executable pin. The app can remove only its own empty, uncommitted reservations. It never copies login files. An interrupted review can leave empty directories behind.

Old policies omit the managed account data and keep their original binding, including the original workspace identity. Earlier sessions and CLI workflows keep that authority. Keep the original directories available. A new desktop chat may use a different project with the same eligible provider. A provider update, replaced directory or changed private policy can require intervention. Avoid switching accounts inside an existing profile.

## Working directories

Only the native chooser introduces a folder. A [host token](../../apps/desktop-host/src/projects.rs) selects the latest choice. The host validates the selection immediately, holds it in memory and rechecks the directory before use. Starting a team chat publishes a [private grant](../../apps/daemon/src/setup/project.rs) and rechecks the folder identity. A standalone Claude launch never publishes a chat grant. If no folder was selected, it creates a fresh private directory for the chat. Neither the account directory nor another team's scratch folder is a valid project.

Each grant binds a random nonce, service directory identity, folder path and directory identity. Only its digest travels with the chat creation request. The daemon checks private policy at admission and revalidates it for work and approvals. Children joining the chat use the same scope. A missing grant never falls back to another working directory. A separate list method allows the desktop to recognize older services. Upgrading a chat-capable service uses the reviewed PID and event cursor with atomic idle stop. Only pre-chat services require the older, non-atomic shutdown path.

The ordinary SQLite backup contains the digest and chat history. Private folder files, scratch data and account directories are separate. A new store cannot authorize work using a copied grant. A directory grant cannot constrain everything an installed program may do. Native tools still need an appropriate sandbox and a trusted repository. Failed or abandoned launches can leave an unused grant. There is no automatic removal of session data.

## Claude Code subscriptions

[Anthropic permits direct sign-in to unmodified Claude Code](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use) and restricts third-party credential handling and prompt routing. Keep the existing manual print adapter independent. Desktop connections cannot supply API keys. Each native account gets a different [configuration directory](https://code.claude.com/docs/en/authentication#log-in-with-multiple-accounts). The daemon refuses to register these entries for automated turns.

The [supervisor](../../crates/supervisor/src/program/claude.rs) launches only a fixed action after native confirmation. It checks status in the private directory and validates the reported login method and directory. No raw status, token, prompt, generated command or arbitrary argument reaches a webview. Sign-in and interactive work open a user-owned terminal. The terminal can outlive the dashboard. It has no automatic text or event bridge and cannot join the team's scheduler. Launcher success alone supplies no evidence of a provider session.

Program and directory checks defend against accidental substitution. Other processes with the same OS identity can access private state. Account labels and status cannot establish a billing identity. Use separate OS users for distinct trust domains. The [operator guide](../desktop.md) covers the supported paths and limits.
