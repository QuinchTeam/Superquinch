//! Only the native folder chooser can introduce a path. A rendered request
//! selects its opaque ID or an existing chat. Neither accepts command text.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use superquinch_client::request;
use superquinch_core::ProfileId;
use superquinch_daemon::setup::{NativeClaude, project};
use superquinch_ipc::DataDir;
use superquinch_protocol::{Call, ChatScope, Reply, RequestKey};
use superquinch_supervisor::{ClaudeAction, claude_terminal_available};

use super::{ClaudeSettings, Host};

const PICK_AGAIN: &str = "Project folder changed or unavailable. Choose it again.";
const FAILED: &str = "Could not verify the account or project. Reopen the setup screen.";

#[derive(Clone, Serialize)]
pub struct Choice {
    id: RequestKey,
    path: PathBuf,
    #[serde(skip)]
    selection: project::Selection,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeIntent {
    SignIn,
    Check,
    New,
    Resume,
}

pub struct Launch {
    proof: NativeClaude,
    name: ProfileId,
    operation: ClaudeIntent,
    settings: ClaudeSettings,
}

fn session_details(settings: ClaudeSettings) -> String {
    let model = settings.model().unwrap_or("Claude Code default");
    let effort = settings.effort().unwrap_or("Claude Code default");
    let subagents = if settings.subagents_disabled() {
        "Agent tool and dynamic workflows off".into()
    } else if settings.subagent_model().is_some() || settings.subagent_effort().is_some() {
        format!(
            "Subagent defaults  {} model, {} effort",
            settings.subagent_model().unwrap_or("provider"),
            settings.subagent_effort().unwrap_or("provider"),
        )
    } else {
        "Subagents  Claude Code defaults".into()
    };
    format!("Model  {model}\nEffort  {effort}\n{subagents}")
}

impl Launch {
    pub fn confirmation(&self) -> String {
        let purpose = match self.operation {
            ClaudeIntent::Check => {
                "Check this account in Claude Code? This may refresh its sign-in."
            }
            ClaudeIntent::SignIn => {
                "Open Claude Code’s own sign-in in a terminal? Choose your subscription account there."
            }
            ClaudeIntent::New => "Check sign-in and open a new Claude Code session in a terminal?",
            ClaudeIntent::Resume => {
                "Check sign-in and open Claude Code’s session picker in a terminal?"
            }
        };
        let folder = if matches!(self.operation, ClaudeIntent::New | ClaudeIntent::Resume) {
            let destination = self
                .proof
                .folder()
                .map_or_else(|| "No project".into(), |p| p.display().to_string());
            let details = session_details(self.settings);
            format!(
                "\nProject  {destination}\n{details}\n\nClaude Code runs directly with your user permissions. Only open trusted folders. No chat messages are sent."
            )
        } else {
            String::new()
        };
        format!(
            "{purpose}\n\nAccount  {}\nProgram  {}{folder}",
            self.name,
            self.proof.binary().display()
        )
    }

    /// Only Check returns a status. A successful launch says nothing about login.
    pub async fn execute(self) -> Result<Option<bool>, String> {
        let action = match self.operation {
            ClaudeIntent::SignIn => ClaudeAction::SignIn,
            ClaudeIntent::Check => {
                return self.proof.check().await.map(Some).map_err(|e| e.message);
            }
            ClaudeIntent::New => ClaudeAction::New,
            ClaudeIntent::Resume => ClaudeAction::Resume,
        };
        self.proof
            .open_with_settings(action, self.settings)
            .await
            .map(|()| None)
            .map_err(|e| e.message)
    }
}

impl Host {
    /// Called only with a native chooser result. Replacing a selection revokes
    /// the old token, including when the path is unchanged.
    pub async fn choose(&self, path: PathBuf) -> Result<Choice, String> {
        let data = self.path()?.to_owned();
        let choice = tokio::task::spawn_blocking(move || {
            let selection = project::Selection::new(&data, &path).map_err(|e| e.message)?;
            Ok::<_, String>(Choice {
                id: RequestKey::generate(),
                path,
                selection,
            })
        })
        .await
        .map_err(|_| FAILED)??;
        *self.selection.lock().map_err(|_| FAILED)? = Some(choice.clone());
        Ok(choice)
    }

    fn selected(&self, id: String) -> Result<project::Selection, String> {
        self.selection
            .lock()
            .map_err(|_| FAILED)?
            .as_ref()
            .filter(|c| c.id.to_string() == id)
            .map(|c| c.selection.clone())
            .ok_or_else(|| PICK_AGAIN.into())
    }

    pub async fn chat_scope(&self, selection: Option<String>) -> Result<ChatScope, String> {
        let data = self.path()?.to_owned();
        let choice = selection.map(|id| self.selected(id)).transpose()?;
        tokio::task::spawn_blocking(move || match choice {
            Some(folder) => folder.publish(&data),
            None => project::grant(&data, None),
        })
        .await
        .map_err(|_| FAILED)?
        .map_err(|e| e.message)
    }

    pub async fn project_name(&self, scope: ChatScope) -> Result<Option<PathBuf>, String> {
        let data = self.path()?.to_owned();
        tokio::task::spawn_blocking(move || project::selected_folder(&data, &scope))
            .await
            .map_err(|_| FAILED)?
            .map_err(|e| e.message)
    }

    pub async fn prepare_claude(
        &self,
        name: String,
        operation: ClaudeIntent,
        selection: Option<String>,
        lead: Option<String>,
    ) -> Result<Launch, String> {
        self.prepare_claude_with_settings(name, operation, selection, lead, None)
            .await
    }

    pub async fn prepare_claude_with_settings(
        &self,
        name: String,
        operation: ClaudeIntent,
        selection: Option<String>,
        lead: Option<String>,
        settings: Option<ClaudeSettings>,
    ) -> Result<Launch, String> {
        if settings.is_some() && matches!(operation, ClaudeIntent::SignIn | ClaudeIntent::Check) {
            return Err("Sign-in and account checks cannot use session settings.".into());
        }
        let data = self.path()?.to_owned();
        let name = ProfileId::new(name).map_err(|_| "Choose a saved Claude Code account.")?;
        if (matches!(operation, ClaudeIntent::SignIn | ClaudeIntent::Check)
            && (selection.is_some() || lead.is_some()))
            || (selection.is_some() && lead.is_some())
        {
            return Err(PICK_AGAIN.into());
        }
        if operation != ClaudeIntent::Check && !claude_terminal_available() {
            return Err("Open Superquinch from your desktop session. Linux requires Ptyxis, GNOME Terminal or XTerm. macOS terminal launch is unavailable.".into());
        }
        let scope = if let Some(lead) = lead {
            let dir = DataDir::existing(&data).map_err(|_| FAILED)?;
            let Ok(Reply::Chats { chats }) = request(&dir, Call::DesktopChats {}).await else {
                return Err(FAILED.into());
            };
            Some(
                chats
                    .iter()
                    .find(|room| room.lead.to_string() == lead)
                    .and_then(|room| room.scope)
                    .ok_or(PICK_AGAIN)?,
            )
        } else {
            None
        };
        let selection = selection.map(|id| self.selected(id)).transpose()?;
        tokio::task::spawn_blocking(move || {
            let project = match scope {
                Some(scope) => {
                    Some(project::Selection::from_chat(&data, &scope).map_err(|e| e.message)?)
                }
                None => selection,
            };
            let proof = NativeClaude::prepare(&data, &name, project).map_err(|e| e.message)?;
            Ok(Launch {
                proof,
                name,
                operation,
                settings: settings.unwrap_or_default(),
            })
        })
        .await
        .map_err(|_| FAILED)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn native_confirmation_shows_requested_model_effort_and_subagent_defaults() {
        let settings = serde_json::from_str(
            r#"{"model":"sonnet","effort":"high","subagentModel":"haiku","subagentEffort":"medium"}"#,
        ).unwrap();
        let details = session_details(settings);
        for choice in ["sonnet", "high", "haiku", "medium"] {
            assert!(details.contains(choice));
        }
        let disabled = session_details(serde_json::from_str(r#"{"subagents":"off"}"#).unwrap());
        assert!(disabled.contains("Agent") && disabled.contains("workflows"));
        assert!(!disabled.contains("Subagent defaults"));
    }

    #[tokio::test]
    async fn account_actions_reject_session_settings_before_launch() {
        let host = Host::new(Some(PathBuf::from("absent")));
        for action in [ClaudeIntent::Check, ClaudeIntent::SignIn] {
            let error = host
                .prepare_claude_with_settings(
                    "personal".into(),
                    action,
                    None,
                    None,
                    Some(ClaudeSettings::default()),
                )
                .await
                .err()
                .unwrap();
            assert!(error.contains("session settings"));
        }
    }

    #[tokio::test]
    async fn only_current_native_selection_can_be_used_and_scratch_paths_stay_private() {
        let mut builder = tempfile::Builder::new();
        builder.prefix("sq-choice-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let root = builder.tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let data = root.join("data");
        DataDir::create_new(&data).unwrap();
        let host = Host::new(Some(data.clone()));
        let a = root.join("one");
        let b = root.join("two");
        let unavailable = host.choose(a.clone()).await.err().unwrap();
        assert!(unavailable.contains("existing"));
        assert!(!unavailable.contains(&root.display().to_string()));
        let private = host.choose(data).await.err().unwrap();
        assert!(private.contains("service data"));
        fs::create_dir(&a).unwrap();
        fs::create_dir_all(b.join(".git")).unwrap();
        fs::create_dir_all(b.join(".claude/skills")).unwrap();
        let stale = host.choose(a.clone()).await.unwrap();
        let choice = host.choose(b.clone()).await.unwrap();
        assert!(host.chat_scope(Some(stale.id.to_string())).await.is_err());
        assert!(
            host.chat_scope(Some(a.display().to_string()))
                .await
                .is_err()
        );
        let scope = host.chat_scope(Some(choice.id.to_string())).await.unwrap();
        assert_eq!(
            host.project_name(scope).await.unwrap().as_deref(),
            Some(b.as_path())
        );
        let scratch = host.chat_scope(None).await.unwrap();
        assert_eq!(host.project_name(scratch).await.unwrap(), None);
        fs::rename(&b, root.join("moved")).unwrap();
        fs::create_dir(&b).unwrap();
        let replaced = host
            .chat_scope(Some(choice.id.to_string()))
            .await
            .unwrap_err();
        assert!(replaced.contains("changed"));
        assert_eq!(host.project_name(scope).await.unwrap_err(), replaced);
    }
}
