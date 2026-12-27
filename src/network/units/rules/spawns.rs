//! Shared stock waves, map groups, operator updates and joining-client state.
use super::{
    legacy_unit_id_from_name, parse_spawn_group, parse_unit_type, MapSpawnGroup, SpawnGroupParse,
};
use crate::game::unit_types::{unit_id_from_name, unit_name_from_id};
use serde_json::{json, Value};
use std::sync::LazyLock;

pub(super) fn stock() -> &'static [MapSpawnGroup] {
    static TABLE: LazyLock<Vec<MapSpawnGroup>> = LazyLock::new(|| {
        include_str!("../../../game/default_spawns.tsv").lines().skip(1).map(|row|{
            let fields: [&str;12]=row.split('\t').collect::<Vec<_>>().try_into().expect("ExportWaves row");
            let [kind,begin,end,spacing,max,scaling,shields,shield_scaling,amount,effect,item,count]=fields;
            let item:i16=item.parse().unwrap();
            MapSpawnGroup{
                unit_type:kind.parse().unwrap(),
                begin:begin.parse().unwrap(),
                end:end.parse().unwrap(),
                spacing:spacing.parse().unwrap(),max:max.parse().unwrap(),
                scaling:scaling.parse().unwrap(),shields:shields.parse().unwrap(),
                shield_scaling:shield_scaling.parse().unwrap(),
                unit_amount:amount.parse().unwrap(),effect:effect.parse().unwrap(),
                items:if item<0{Vec::new()}else{vec![(item,count.parse().unwrap())]},
                team:None,payloads:Vec::new(),spawn:-1,
            }
        }).collect()
    });
    &TABLE
}

pub(super) fn editor(value: &Value) -> Result<Vec<MapSpawnGroup>, &'static str> {
    let rows = value.as_array().ok_or("expected a spawn group array")?;
    rows.iter()
        .map(|row| {
            if !row.is_object() {
                return Err("expected a spawn group object");
            }
            if let Some(kind) = row.get("type") {
                let name = kind.as_str().ok_or("expected a unit name")?;
                if parse_unit_type(name)
                    .or_else(|| legacy_unit_id_from_name(name))
                    .is_none()
                {
                    return Err("unknown spawn unit");
                }
            }
            for key in [
                "begin",
                "end",
                "spacing",
                "max",
                "amount",
                "unitAmount",
                "team",
                "spawn",
            ] {
                if let Some(n) = row.get(key) {
                    let n = n
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .ok_or("expected an integer spawn field")?;
                    if (!matches!(key, "spawn" | "begin" | "end") && n < 0)
                        || (key == "team" && n > 255)
                    {
                        return Err("spawn group field out of range");
                    }
                }
            }
            for key in ["scaling", "unitScaling", "shields", "shieldScaling"] {
                if row
                    .get(key)
                    .is_some_and(|n| !n.as_f64().is_some_and(|v| (v as f32).is_finite()))
                {
                    return Err("expected a finite spawn field");
                }
            }
            if let Some(v) = row.get("items") {
                if v.get("item")
                    .and_then(Value::as_str)
                    .and_then(crate::logic::try_item_id_from_name)
                    .is_none()
                    || v.get("amount").is_some_and(|a| {
                        !a.as_i64()
                            .is_some_and(|n| (0..=i32::MAX as i64).contains(&n))
                    })
                {
                    return Err("invalid spawn items");
                }
            }
            if let Some(v) = row.get("payloads") {
                if v.as_array().is_none_or(|p| {
                    p.iter()
                        .any(|id| id.as_str().and_then(unit_id_from_name).is_none())
                }) {
                    return Err("invalid spawn payloads");
                }
            }
            if row.get("effect").is_some_and(|v| {
                v.as_i64() != Some(8)
                    && v.as_str().is_none_or(|name| {
                        name != "none" && super::status_effect_id_by_name(name) < 0
                    })
            }) {
                return Err("unknown spawn effect");
            }
            match parse_spawn_group(row) {
                SpawnGroupParse::Supported(group) => Ok(group),
                SpawnGroupParse::Skipped(_) => Err("unsupported spawn unit"),
            }
        })
        .collect()
}

impl MapSpawnGroup {
    pub(super) fn json(&self) -> Value {
        let mut v = json!({"type":unit_name_from_id(self.unit_type).unwrap_or("dagger")});
        if self.begin != 0 {
            v["begin"] = json!(self.begin);
        }
        if self.end != i32::MAX {
            v["end"] = json!(self.end);
        }
        for (key, n, default) in [
            ("spacing", self.spacing, 1),
            ("max", self.max, 40),
            ("amount", self.unit_amount, 1),
        ] {
            if n != default {
                v[key] = json!(n);
            }
        }
        for (key, n, default) in [
            ("scaling", self.scaling, i32::MAX as f32),
            ("shields", self.shields, 0.),
            ("shieldScaling", self.shield_scaling, 0.),
        ] {
            if n.is_infinite() {
                v[key] = json!(if n.is_sign_positive() {
                    "Infinity"
                } else {
                    "-Infinity"
                });
            } else if n != default {
                v[key] = json!(n);
            }
        }
        if self.spawn != -1 {
            v["spawn"] = json!(self.spawn);
        }
        if let Some(team) = self.team {
            v["team"] = json!(team);
        }
        if let Some(name) = crate::game::status::status_name(self.effect) {
            v["effect"] = json!(name);
        }
        if let Some(&(item, count)) = self.items.first() {
            if let Some(name) = crate::logic::item_name_from_id(item) {
                v["items"] = json!({"item":name,"amount":count});
            }
        }
        if !self.payloads.is_empty() {
            v["payloads"] = json!(self
                .payloads
                .iter()
                .copied()
                .filter_map(unit_name_from_id)
                .collect::<Vec<_>>());
        }
        v
    }
}
