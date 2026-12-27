//! Additional Rules fields used outside the wave simulation. Presentation
//! settings belong to the client, but still travel in SetRules and saves.
use super::ambient_color;
use crate::game::campaign::{initially_unlocked, known_planet, sector};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Details {
    pub(crate) pvp_auto_pause: bool,
    pub(crate) allow_logic_data: bool,
    pub(crate) mission: Option<String>,
    pub(crate) mode_name: Option<String>,
    pub(crate) sector: Option<String>,
    /// Client unlock hints. Never used as server research grants.
    pub(crate) researched: Vec<String>,
    pub(crate) tags: BTreeMap<String, String>,
    presentation: Map<String, Value>,
}

impl Default for Details {
    fn default() -> Self {
        Self {
            pvp_auto_pause: true,
            allow_logic_data: false,
            mission: None,
            mode_name: None,
            sector: None,
            researched: Vec::new(),
            tags: BTreeMap::new(),
            presentation: Map::new(),
        }
    }
}

fn text(value: &Value) -> Result<Option<String>, &'static str> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err("expected a string or null"),
    }
}

fn boolean(value: &Value) -> Result<bool, &'static str> {
    value.as_bool().ok_or("expected a boolean")
}

fn finite(value: &Value) -> Result<(), &'static str> {
    value
        .as_f64()
        .filter(|v| (*v as f32).is_finite())
        .map(|_| ())
        .ok_or("expected a finite number")
}

pub(super) fn planet(value: &Value) -> Result<String, &'static str> {
    let name = value
        .as_str()
        .filter(|s| known_planet(s))
        .ok_or("unknown planet")?;
    Ok(name.to_owned())
}

fn camera(params: &Value) -> Result<(), &'static str> {
    if params.is_null() {
        return Ok(());
    }
    for (field, value) in params.as_object().ok_or("expected planet parameters")? {
        match field.as_str() {
            "otherCamPos" if value.is_null() => (),
            "camPos" | "otherCamPos" | "camUp" | "camDir" => {
                for (axis, number) in value.as_object().ok_or("expected a camera vector")? {
                    if !matches!(axis.as_str(), "x" | "y" | "z") {
                        return Err("unknown vector component");
                    }
                    finite(number)?;
                }
            }
            "otherCamAlpha" | "zoom" | "uiAlpha" => finite(value)?,
            "drawUi" | "drawSkybox" => {
                boolean(value)?;
            }
            "planet" => {
                planet(value)?;
            }
            _ => return Err("unknown planet background field"),
        }
    }
    Ok(())
}

fn tags(value: &Value) -> Result<BTreeMap<String, String>, &'static str> {
    value
        .as_object()
        .ok_or("expected a tag map")?
        .iter()
        .map(|(k, v)| {
            // Arc's StringMap writer wraps strings when the element type is erased.
            let raw = if v.get("class").and_then(Value::as_str) == Some("java.lang.String") {
                match &v["value"] {
                    Value::Number(_) | Value::Bool(_) => v["value"].to_string(),
                    other => other.as_str().ok_or("invalid tag value")?.to_owned(),
                }
            } else {
                v.as_str().ok_or("expected a string tag")?.to_owned()
            };
            Ok((k.clone(), raw))
        })
        .collect()
}

fn research(value: &Value) -> Result<Vec<String>, &'static str> {
    let list = value
        .get("values")
        .unwrap_or(value)
        .as_array()
        .ok_or("expected researched content")?;
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    for v in list {
        let name = v
            .as_str()
            .filter(|s| initially_unlocked(s).is_some())
            .ok_or("unknown unlockable content")?;
        if seen.insert(name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

impl Details {
    pub(super) fn parse(value: &Value, defaults: &Self) -> Self {
        let mut details = defaults.clone();
        if let Some(fields) = value.as_object() {
            for (key, input) in fields {
                // Map files can include legacy hints. Operator input uses the
                // same assignments with errors returned to the caller.
                let _ = details.set(key, input);
            }
        }
        details
    }

    pub(super) fn set(&mut self, key: &str, value: &Value) -> Result<(), &'static str> {
        match key {
            "pvpAutoPause" => self.pvp_auto_pause = boolean(value)?,
            "allowLogicData" => self.allow_logic_data = boolean(value)?,
            "mission" => self.mission = text(value)?,
            "modeName" => self.mode_name = text(value)?,
            "sector" => {
                self.sector = match text(value)? {
                    None => None,
                    Some(s) => {
                        let (planet, id) = sector(&s).ok_or("unknown sector")?;
                        Some(format!("{planet}-{id}"))
                    }
                };
            }
            "researched" => self.researched = research(value)?,
            "tags" => self.tags = tags(value)?,
            _ => {
                match key {
                    "alwaysPlayMusic" | "disableMusic" | "hideSpawns" | "schematicsAllowed"
                    | "showOtherTeamPings" => {
                        boolean(value)?;
                    }
                    "ambientMusic" | "darkMusic" => {
                        if !value.is_null()
                            && !value
                                .as_array()
                                .is_some_and(|songs| songs.iter().all(Value::is_string))
                        {
                            return Err("expected a list of song names or null");
                        }
                    }
                    "backgroundOffsetX" | "backgroundOffsetY" | "backgroundScl"
                    | "backgroundSpeed" => finite(value)?,
                    "backgroundTexture" | "customBackgroundCallback" => {
                        text(value)?;
                    }
                    "cloudColor" | "staticColor" | "dynamicColor" => {
                        if value.as_object().is_some_and(|obj| {
                            obj.keys()
                                .any(|k| !matches!(k.as_str(), "r" | "g" | "b" | "a"))
                        }) {
                            return Err("unknown color component");
                        }
                        ambient_color(value).ok_or("expected an RGB or RGBA color")?;
                    }
                    "planetBackground" => camera(value)?,
                    _ => return Err("unsupported rule"),
                }
                self.presentation.insert(key.to_owned(), value.clone());
            }
        }
        Ok(())
    }

    pub(super) fn write(&self, root: &mut Map<String, Value>) {
        root.insert("allowLogicData".into(), json!(self.allow_logic_data));
        root.insert("pvpAutoPause".into(), json!(self.pvp_auto_pause));
        for (key, value) in [
            ("mission", &self.mission),
            ("modeName", &self.mode_name),
            ("sector", &self.sector),
        ] {
            // Arc's Sector reader rejects an explicit JSON null.
            if let Some(s) = value {
                root.insert(key.into(), json!(s));
            } else {
                root.remove(key);
            }
        }
        if !self.tags.is_empty() || root.contains_key("tags") {
            root.insert("tags".into(), json!(self.tags));
        }
        if !self.researched.is_empty() || root.contains_key("researched") {
            root.insert("researched".into(), json!({"values":self.researched}));
        }
        root.extend(self.presentation.clone());
    }
}
