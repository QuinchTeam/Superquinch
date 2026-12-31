//! Parse selectable IDs only when a setting is requested or a picker is opened.
//! Passive observations stay compatible with peers that omit option lists.

use std::collections::BTreeSet;

use serde_json::Value;
use superquinch_harness::{Error, Preferences, models::Model, setting};

#[derive(Default)]
pub(super) struct Options {
    model: Option<Select>,
    effort: Option<Select>,
}

struct Select {
    current: String,
    values: Vec<String>,
}

pub(super) struct Change {
    pub(super) key: &'static str,
    pub(super) value: String,
}

impl Select {
    fn parse(option: &Value, effort: bool) -> Result<Self, Error> {
        if option["type"] != "select" {
            return Err(Error::Protocol);
        }
        let current = setting(&option["currentValue"]).ok_or(Error::Protocol)?;
        let entries = option["options"].as_array().ok_or(Error::Protocol)?;
        let limit = if effort { 16 } else { 128 };
        if entries.len() > limit {
            return Err(Error::Limit);
        }
        let mut values = Vec::<String>::new();
        let mut groups = BTreeSet::new();
        let grouped = entries.first().is_some_and(|v| v.get("group").is_some());
        for entry in entries {
            let items = if grouped {
                let group = entry["group"].as_str().ok_or(Error::Protocol)?;
                if group.is_empty() || !groups.insert(group) || entry.get("value").is_some() {
                    return Err(Error::Protocol);
                }
                entry["options"]
                    .as_array()
                    .ok_or(Error::Protocol)?
                    .as_slice()
            } else {
                std::slice::from_ref(entry)
            };
            if values.len() + items.len() > limit {
                return Err(Error::Limit);
            }
            for item in items {
                let id = setting(&item["value"]).ok_or(Error::Protocol)?;
                if item.get("group").is_some()
                    || item.get("options").is_some()
                    || values
                        .iter()
                        .any(|v| v == &id || (effort && v.eq_ignore_ascii_case(&id)))
                {
                    return Err(Error::Protocol);
                }
                values.push(id);
            }
        }
        if !values.contains(&current) {
            return Err(Error::Protocol);
        }
        Ok(Self { current, values })
    }
}

impl Options {
    pub(super) fn parse(value: &Value) -> Result<Self, Error> {
        let entries = value["configOptions"].as_array().ok_or(Error::Protocol)?;
        if entries.len() > 64 {
            return Err(Error::Limit);
        }
        let mut options = Self::default();
        for item in entries {
            let id = item["id"].as_str().ok_or(Error::Protocol)?;
            let target = match id {
                "model" => &mut options.model,
                "thought_level" => &mut options.effort,
                _ if matches!(item["category"].as_str(), Some("model" | "thought_level")) => {
                    return Err(Error::Protocol);
                }
                _ => continue,
            };
            if target.is_some() || (!item["category"].is_null() && item["category"] != id) {
                return Err(Error::Protocol);
            }
            *target = Some(Select::parse(item, id == "thought_level")?);
        }
        Ok(options)
    }

    // A model change can replace the entire effort list. Never precompute both writes.
    pub(super) fn next(&self, prefs: &Preferences) -> Result<Option<Change>, Error> {
        for (key, wanted, select) in [
            ("model", &prefs.model, &self.model),
            ("thought_level", &prefs.effort, &self.effort),
        ] {
            let Some(wanted) = wanted else { continue };
            let select = select.as_ref().ok_or(Error::Unsupported)?;
            let value = select
                .values
                .iter()
                .find(|id| {
                    *id == wanted || (key == "thought_level" && id.eq_ignore_ascii_case(wanted))
                })
                .ok_or(Error::Denied)?;
            if value != &select.current {
                return Ok(Some(Change {
                    key,
                    value: value.clone(),
                }));
            }
        }
        Ok(None)
    }

    pub(super) fn confirm(&self, prefs: &Preferences, change: &Change) -> Result<(), Error> {
        let select = if change.key == "model" {
            &self.model
        } else {
            &self.effort
        };
        if select.as_ref().is_none_or(|s| s.current != change.value)
            || (change.key == "thought_level" && self.next(prefs)?.is_some())
        {
            return Err(Error::Denied);
        }
        Ok(())
    }

    pub(super) fn models(self) -> Result<Vec<Model>, Error> {
        let models = self.model.ok_or(Error::Unsupported)?;
        let mut result = Vec::new();
        for id in models.values {
            let is_default = id == models.current;
            let levels = self.effort.as_ref().filter(|_| is_default);
            result.push(Model {
                id,
                is_default,
                efforts: levels
                    .map(|s| s.values.iter().map(|v| v.to_ascii_lowercase()).collect())
                    .unwrap_or_default(),
                default_effort: levels.map(|s| s.current.to_ascii_lowercase()),
                tiers: Vec::new(),
            });
        }
        Ok(result)
    }
}
