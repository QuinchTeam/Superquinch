//! Correlate read-only local-agent notices from this CLI invocation only.
use std::collections::BTreeMap;

use serde_json::Value;
use superquinch_harness::{Action, Error, RuntimeSettings, valid_id};

#[derive(Default)]
pub(super) struct Agents {
    runs: BTreeMap<String, Option<String>>,
}

impl Agents {
    pub(super) fn task(&mut self, root: &str, frame: &Value) -> Option<Action> {
        let id = frame["task_id"]
            .as_str()
            .filter(|s| valid_id(s) && *s != root)?;
        if frame["ambient"] == true || frame.get("task_type").is_some_and(|v| v != "local_agent") {
            return None;
        }
        let run = match frame.get("run_id") {
            Some(value) => Some(value.as_str().filter(|s| valid_id(s))?),
            None => None,
        };
        let previous = self.runs.get(id).map(Option::as_deref);
        let subtype = frame["subtype"].as_str()?;
        let mut parent_id = None;
        let status = match subtype {
            "task_started" if frame["task_type"] == "local_agent" => {
                // Run IDs sort by start time. Never roll back to an earlier run.
                if previous.is_some_and(|old| old >= run)
                    || (previous.is_none() && self.runs.len() == 64)
                {
                    return None;
                }
                parent_id = match frame.get("parent_task_id") {
                    Some(parent) => parent
                        .as_str()
                        .filter(|p| *p != id && self.runs.contains_key(*p)),
                    None if frame["spawn_depth"] == 1 => Some(root),
                    None => None,
                };
                self.runs.insert(id.into(), run.map(str::to_owned));
                "started"
            }
            "task_updated" if previous == Some(run) => {
                frame["patch"]["status"].as_str().filter(|status| {
                    matches!(
                        *status,
                        "pending" | "running" | "completed" | "failed" | "killed"
                    )
                })?
            }
            "task_notification" if previous == Some(run) => frame["status"]
                .as_str()
                .filter(|status| matches!(*status, "completed" | "failed" | "stopped"))?,
            _ => return None,
        };
        Some(Action::Child {
            id: id.into(),
            spawned: status == "started",
            parent_id: parent_id.map(str::to_owned),
            status: Some(status.into()),
            settings: (status == "started").then(RuntimeSettings::default),
        })
    }

    pub(super) fn message(&self, frame: &Value) -> Result<Vec<Action>, Error> {
        // agent_id matches task_id across resumes. A legacy tool-use ID alone
        // cannot establish parentage, start or completion.
        let id = frame
            .get("agent_id")
            .filter(|v| !v.is_null())
            .unwrap_or(&frame["parent_tool_use_id"])
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or(Error::Protocol)?;
        let settings = if frame["type"] == "assistant" {
            super::message_settings(&frame["message"])
        } else {
            None
        };
        let status = (!self.runs.contains_key(id)).then(|| "observed".to_owned());
        if settings.is_none() && status.is_none() {
            return Ok(Vec::new());
        }
        Ok(vec![Action::Child {
            id: id.into(),
            spawned: false,
            parent_id: None,
            status,
            settings,
        }])
    }
}
