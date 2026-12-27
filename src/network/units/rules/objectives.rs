//! Native Rules.objectives is a flat list. Preserve the slot indices,
//! dependency graph, markers and editor fields while updating live counters.
use crate::game::{block_names::block_id_from_name, unit_types::unit_id_from_name};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, LazyLock},
};

pub(crate) const MAX_FLAGS: usize = 4096;
const MAX_OBJECTIVES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MapObjectiveKind {
    WinWave(i32),
    DestroyCores,
    Flag(String),
    Item {
        item: i16,
        amount: i32,
    },
    CoreItem {
        item: i16,
        amount: i32,
    },
    BuildCount {
        block: i16,
        count: i32,
    },
    UnitCount {
        unit: i16,
        count: i32,
    },
    DestroyUnits {
        count: i32,
    },
    Timer {
        duration: f32,
    },
    DestroyBlocks {
        positions: Vec<i32>,
        team: u8,
        block: i16,
    },
    CommandMode,
    Unlocked(bool),
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Definition {
    pub kind: MapObjectiveKind,
    pub parents: Vec<usize>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub code: Option<String>,
    raw: Value,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Objective {
    pub data: Arc<Definition>,
    pub complete: bool,
    pub progress: f32,
}
impl std::ops::Deref for Objective {
    type Target = Definition;
    fn deref(&self) -> &Definition {
        &self.data
    }
}
impl Objective {
    pub fn ready(&self, all: &[Self]) -> bool {
        !self.complete
            && self
                .parents
                .iter()
                .all(|&p| all.get(p).is_none_or(|o| o.complete))
    }
    pub fn json(&self) -> Value {
        let mut obj = self.raw.clone();
        if self.complete {
            obj["completed"] = json!(self.complete);
        }
        if matches!(self.kind, MapObjectiveKind::Timer { .. }) && self.progress != 0. {
            obj["countup"] = json!(self.progress);
        }
        obj
    }
}

fn list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(MAX_FLAGS)
        .map(str::to_owned)
        .collect()
}
pub(crate) fn flags(value: &Value) -> BTreeSet<String> {
    list(Some(value.get("values").unwrap_or(value)))
        .into_iter()
        .collect()
}

// Headless play tests the server's unlock state. The client-only
// Rules.researched collection does not grant research on a dedicated host.
fn unlocked(name: &str) -> bool {
    static TABLE: LazyLock<HashMap<&'static str, bool>> = LazyLock::new(|| {
        include_str!("../../../game/unlocks.tsv")
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
            .map(|line| {
                let (key, v) = line.split_once('\t').unwrap();
                (key, v.parse().unwrap())
            })
            .collect()
    });
    // validate() substitutes copper for missing unlockable content.
    TABLE.get(name).copied().unwrap_or_else(|| TABLE["copper"])
}
fn float(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key)
        .and_then(Value::as_f64)
        .map(|n| n as f32)
        .filter(|x| x.is_finite())
        .unwrap_or(default)
}
fn integer(v: &Value, key: &str, default: i32) -> i32 {
    v.get(key)
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or(default)
}
fn position(v: &Value) -> i32 {
    let (x, y) = (integer(v, "x", 0), integer(v, "y", 0));
    if !(0..=32767).contains(&x) || !(0..=32767).contains(&y) {
        -1
    } else {
        (x << 16) | y
    }
}

fn parse(mut value: Value, len: usize) -> Objective {
    use MapObjectiveKind::*;
    if !value.is_object() {
        value = json!({});
    }
    let name = |key: &str, default: &'static str| {
        value.get(key).and_then(Value::as_str).unwrap_or(default)
    };
    let class = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_else(|| name("class", ""));
    let short = class
        .rsplit(['.', '$'])
        .next()
        .unwrap_or("")
        .trim_end_matches("Objective");
    let count = integer(&value, "count", 1);
    let item = crate::logic::item_id_from_name(name("item", "copper"));
    let block = |default| {
        block_id_from_name(name("block", default))
            .or_else(|| block_id_from_name(default))
            .unwrap()
    };
    let (tag, kind) = match short.to_ascii_lowercase().as_str() {
        "research" => ("Research", Unlocked(unlocked(name("content", "copper")))),
        "produce" => ("Produce", Unlocked(unlocked(name("content", "copper")))),
        "destroycore" | "destroycores" => ("DestroyCore", DestroyCores),
        "commandmode" | "command" => ("CommandMode", CommandMode),
        "winwave" => ("Flag", WinWave(integer(&value, "wave", 1))),
        "flag" => ("Flag", Flag(name("flag", "flag").to_string())),
        "item" => (
            "Item",
            Item {
                item,
                amount: integer(&value, "amount", 1),
            },
        ),
        "coreitem" => (
            "CoreItem",
            CoreItem {
                item,
                amount: integer(&value, "amount", 2),
            },
        ),
        "buildcount" => (
            "BuildCount",
            BuildCount {
                block: block("conveyor"),
                count,
            },
        ),
        "unitcount" => (
            "UnitCount",
            UnitCount {
                unit: unit_id_from_name(name("unit", "dagger")).unwrap_or(0),
                count,
            },
        ),
        "destroyunits" => ("DestroyUnits", DestroyUnits { count }),
        "timer" => (
            "Timer",
            Timer {
                duration: float(&value, "duration", 1800.),
            },
        ),
        "destroyblock" | "destroyblocks" => {
            let multiple = short.eq_ignore_ascii_case("DestroyBlocks");
            let positions = if multiple {
                value
                    .get("positions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(position)
                    .collect()
            } else {
                vec![position(value.get("pos").unwrap_or(&value))]
            };
            let team = integer(&value, "team", 2) as u8;
            (
                if multiple {
                    "DestroyBlocks"
                } else {
                    "DestroyBlock"
                },
                DestroyBlocks {
                    positions,
                    team,
                    block: block("router"),
                },
            )
        }
        _ => ("Flag", Unknown),
    };
    let parents: Vec<_> = value
        .get("parents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter_map(|n| usize::try_from(n).ok())
        .filter(|n| *n < len)
        .collect();
    // Normalize the early Oxide type/all shorthand on output. Native
    // JsonIO requires a class tag and a parents array, even for roots.
    value["parents"] = json!(parents);
    value["class"] = json!(tag);
    if tag == "DestroyBlock" && value.get("pos").is_none() {
        value["pos"] = json!({"x":integer(&value,"x",0),"y":integer(&value,"y",0)});
    }
    if !matches!(kind, WinWave(_) | Unknown) {
        value.as_object_mut().unwrap().remove("type");
    }
    Objective {
        complete: value
            .get("completed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        progress: float(&value, "countup", 0.),
        data: Arc::new(Definition {
            parents,
            kind,
            added: list(value.get("flagsAdded")),
            removed: list(value.get("flagsRemoved")),
            code: value
                .get("completionLogicCode")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            raw: {
                let fields = value.as_object_mut().unwrap();
                fields.remove("completed");
                fields.remove("countup");
                value
            },
        }),
    }
}

pub(crate) fn read(value: &Value) -> Arc<Vec<Objective>> {
    let Some(entries) = value.get("all").unwrap_or(value).as_array() else {
        return Arc::default();
    };
    // JsonIO rejects maps from the experimental lower-case class format.
    if entries.len() > MAX_OBJECTIVES
        || entries.iter().any(|o| {
            o.get("class")
                .and_then(Value::as_str)
                .and_then(|s| s.chars().next())
                .is_some_and(char::is_lowercase)
        })
    {
        return Arc::default();
    }
    Arc::new(
        entries
            .iter()
            .cloned()
            .map(|v| parse(v, entries.len()))
            .collect(),
    )
}

pub(super) fn editor_flags(value: &Value) -> Result<BTreeSet<String>, &'static str> {
    let entries = value
        .get("values")
        .unwrap_or(value)
        .as_array()
        .ok_or("expected an array of objective flags")?;
    if entries.len() > MAX_FLAGS || !entries.iter().all(Value::is_string) {
        return Err("invalid objective flags");
    }
    Ok(flags(value))
}

/// Operator edits are transactional. The tolerant import path may normalize
/// legacy maps, but an invalid command must keep the live graph intact.
pub(super) fn editor(value: &Value) -> Result<Arc<Vec<Objective>>, &'static str> {
    let rows = value
        .get("all")
        .unwrap_or(value)
        .as_array()
        .ok_or("expected an objective array")?;
    let graph = read(value);
    if graph.len() != rows.len() {
        return Err("invalid objective list");
    }
    for (row, o) in rows.iter().zip(graph.iter()) {
        if matches!(
            o.kind,
            MapObjectiveKind::Unknown | MapObjectiveKind::WinWave(_)
        ) {
            return Err("unknown objective");
        }
        if let Some(parents) = row.get("parents") {
            if parents
                .as_array()
                .is_none_or(|p| p.len() != o.parents.len())
            {
                return Err("invalid objective parent");
            }
        }
        for key in ["flagsAdded", "flagsRemoved"] {
            if let Some(v) = row.get(key) {
                editor_flags(v)?;
            }
        }
        for key in ["duration", "countup"] {
            if row
                .get(key)
                .is_some_and(|n| !n.as_f64().is_some_and(|v| (v as f32).is_finite()))
            {
                return Err("invalid objective timer");
            }
        }
        for key in ["team", "count", "amount"] {
            if row
                .get(key)
                .is_some_and(|v| v.as_i64().and_then(|n| i32::try_from(n).ok()).is_none())
            {
                return Err("invalid objective integer");
            }
        }
        if row.get("item").is_some_and(|v| {
            v.as_str()
                .and_then(crate::logic::try_item_id_from_name)
                .is_none()
        }) || row
            .get("unit")
            .is_some_and(|v| v.as_str().and_then(unit_id_from_name).is_none())
            || row
                .get("block")
                .is_some_and(|v| v.as_str().and_then(block_id_from_name).is_none())
        {
            return Err("unknown objective content");
        }
    }
    Ok(graph)
}
