use super::{overlay_team_rule, TeamRule, WaveRules, DEFAULT_TEAM_RULE};
use serde_json::{Map, Value};

impl WaveRules {
    /// Json.readField constructs a new TeamRules. Each explicit entry
    /// starts from the no-argument TeamRule, even for the derelict team.
    /// Old Oxide shorthand and pre-0.5 admin files patched the live values.
    pub(crate) fn assign_teams(&mut self, value: &Value, patch: bool) -> Result<(), &'static str> {
        let mut updated = if patch {
            self.team_rules.clone()
        } else {
            Default::default()
        };
        for (key, fields) in value.as_object().ok_or("expected team rules")? {
            let id = key.parse::<u8>().map_err(|_| "invalid team ID")?;
            let base = if patch {
                self.team_rule(id)
            } else {
                &DEFAULT_TEAM_RULE
            };
            let mut row = Map::new();
            overlay_team_rule(&mut row, base);
            for (name, input) in fields.as_object().ok_or("invalid team rule")? {
                let current = row.get_mut(name).ok_or("unknown team rule")?;
                let valid = if current.is_boolean() {
                    input.is_boolean()
                } else if current.is_i64() {
                    input.as_i64().is_some_and(|n| i32::try_from(n).is_ok())
                } else {
                    input.as_f64().is_some_and(|n| (n as f32).is_finite())
                };
                if !valid {
                    return Err("invalid team rule value");
                }
                *current = input.clone();
            }
            updated.insert(id, TeamRule::from_json(&Value::Object(row)));
        }
        self.team_rules = updated;
        Ok(())
    }
}
