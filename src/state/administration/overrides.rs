//! Commit each global rule and the semantics of team overrides together.
//! The live frame must only be published after the admin snapshot commits.
use super::{Administration, RuleOverrides};
use serde_json::{json, Value};
use tracing::{info, warn};

impl RuleOverrides {
    /// A shorthand patch can follow another patch or a full replacement.
    /// Preserve the previous fields and how the next map should apply them.
    fn patch(&mut self, value: Value) -> Result<(), String> {
        let patch = value.as_object().ok_or("invalid team patch")?;
        let table = self
            .values
            .entry("teams".to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or("invalid saved team rules")?;
        for (id, row) in patch {
            let from = row.as_object().ok_or("invalid team patch")?;
            let destination = table.entry(id.clone()).or_insert_with(|| {
                // On a replaced table, an omitted neutral team started
                // with both lazy defaults false before this patch.
                if id == "0" && self.replace_teams {
                    json!({"protectCores":false,"checkPlacement":false})
                } else {
                    json!({})
                }
            });
            destination
                .as_object_mut()
                .ok_or("invalid saved team row")?
                .extend(from.clone());
        }
        Ok(())
    }
}

impl Administration {
    fn edit_overrides(
        &self,
        edit: impl FnOnce(&mut RuleOverrides) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let _save = self.save_lock.lock();
        let mut next = self.stored_rules();
        if !edit(&mut next)? {
            return Ok(false);
        }
        self.persist_with_rules(next.clone())
            .map_err(|e| e.to_string())?;
        *self.rules_overrides.write() = next;
        Ok(true)
    }

    /// Add or replace an already validated global override.
    pub fn apply_rules_override(&self, key: &str, value: Value) -> Result<(), String> {
        self.store_override(key, value, false)
    }

    pub(crate) fn store_override(
        &self,
        key: &str,
        value: Value,
        patch_teams: bool,
    ) -> Result<(), String> {
        let key = key.trim();
        if key.is_empty() {
            return Err("rule name must not be empty".to_string());
        }
        self.edit_overrides(|next| {
            if key == "teams" && patch_teams {
                next.patch(value)?;
            } else {
                if key == "teams" {
                    next.replace_teams = true;
                }
                next.values.insert(key.to_owned(), value);
            }
            Ok(true)
        })?;
        info!(target: "admin", "Rules override set: {}", key);
        Ok(())
    }

    pub(crate) fn try_remove_override(&self, key: &str) -> Result<bool, String> {
        self.edit_overrides(|next| {
            if key == "teams" {
                next.replace_teams = false;
            }
            Ok(next.values.remove(key).is_some())
        })
    }

    /// Remove a single rule without writing an intermediate empty ruleset.
    pub fn remove_rules_override(&self, key: &str) -> bool {
        self.try_remove_override(key).unwrap_or_else(|error| {
            warn!("Cannot remove saved rule '{key}': {error}");
            false
        })
    }

    pub fn clear_rules_overrides(&self) {
        match self.edit_overrides(|next| {
            *next = RuleOverrides::default();
            Ok(true)
        }) {
            Ok(_) => info!(target: "admin", "All rules overrides cleared"),
            Err(error) => warn!("Cannot clear saved rules: {error}"),
        }
    }

    /// A sorted copy, with no guard retained by the caller.
    pub fn rules_overrides_snapshot(&self) -> Vec<(String, Value)> {
        self.stored_rules().values.into_iter().collect()
    }

    pub(crate) fn stored_rules(&self) -> RuleOverrides {
        self.rules_overrides.read().clone()
    }
}
