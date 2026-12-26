//! Logic ControlI dispatch. An object operand calls the configured content
//! handler. Numeric input is a separate overload used by payload routers.
use super::{lvar_bool, LObject, LVar, LookupKind, WorldView};
use crate::{
    game::content::{block_stats, valid_content_id},
    network::{
        buildings::{config, payload_conveyor},
        economy::{assembler_plan, assembler_tier, reconstructor_upgrade},
        wire::tile_config::{
            apply_authorized_config, control_door, factory_plan_config, resolved_unit_factory_plan,
            unit_factory_plan,
        },
        world::{CarriedPayload, DynamicTile},
    },
};
use std::sync::atomic::Ordering;

struct ColorStats {
    block: u32,
    item: u32,
    liquid: u32,
    team: u32,
}

static COLORS: &[ColorStats] = &include!(concat!(env!("OUT_DIR"), "/color_stats.rs"));

pub(super) fn color(kind: LookupKind, id: i16) -> Option<f64> {
    let row = COLORS.get(id as usize)?;
    let bits = match kind {
        LookupKind::Team if id <= 255 => row.team,
        LookupKind::Item if valid_content_id(0, id) => row.item,
        LookupKind::Liquid if valid_content_id(4, id) => row.liquid,
        LookupKind::Block if valid_content_id(1, id) => row.block,
        _ => return None,
    };
    Some(f64::from_bits(u64::from(bits)))
}

pub(super) fn team_color(team: u8) -> f64 {
    f64::from_bits(u64::from(COLORS[usize::from(team)].team | 255))
}

fn content_config(tile: &DynamicTile) -> LObject {
    if block_stats(tile.block).logic_config == 0 {
        return LObject::Null;
    }
    match config::selection(&tile.config) {
        Some((config::CONTENT_ITEM, id)) => LObject::Item(id),
        Some((config::CONTENT_LIQUID, id)) => LObject::Liquid(id),
        Some((config::CONTENT_BLOCK, id)) => LObject::Block(id),
        Some((config::CONTENT_UNIT, id)) => LObject::UnitType(id),
        _ => LObject::Null,
    }
}

fn selection(mask: u8, v: &LObject) -> Option<Vec<u8>> {
    let (kind, id, bit) = match *v {
        LObject::Item(id) => (config::CONTENT_ITEM, id, 1),
        LObject::Block(id) => (config::CONTENT_BLOCK, id, 2),
        LObject::Liquid(id) => (config::CONTENT_LIQUID, id, 4),
        LObject::UnitType(id) => (config::CONTENT_UNIT, id, 8),
        LObject::Null if mask & 16 != 0 => return Some(vec![config::TYPEIO_NULL]),
        _ => return None,
    };
    if mask & bit == 0 || !valid_content_id(kind, id) {
        return None;
    }
    let [hi, lo] = id.to_be_bytes();
    Some(vec![config::TYPEIO_CONTENT, kind, hi, lo])
}

impl WorldView<'_> {
    pub(super) fn sensed_config(&self, t: &DynamicTile) -> LObject {
        let unit = match t.block {
            377..=379 | 386..=388 => resolved_unit_factory_plan(t.block, &t.config).map(|(_, u)| u),
            380..=383 | 389..=392 => match t.payload.as_deref() {
                Some(CarriedPayload::Unit(u)) => reconstructor_upgrade(t.block, u.unit_type),
                _ => None,
            },
            393..=395 => assembler_plan(t.block, assembler_tier(self.world, t)).map(|(u, ..)| u),
            _ => return content_config(t),
        };
        unit.map_or(LObject::Null, LObject::UnitType)
    }

    fn controlled(&self, target: &LVar, privileged: bool) -> Option<DynamicTile> {
        let LObject::Building(pos) = target.objval else {
            return None;
        };
        if !target.isobj || !privileged && !self.valid_target(pos) {
            return None;
        }
        self.world.tiles.get(&pos).map(|b| b.clone())
    }

    fn changed(&self) {
        self.world.persistence_dirty.store(true, Ordering::Relaxed);
    }

    pub(super) fn control_enabled(&self, target: &LVar, value: &LVar, privileged: bool) {
        let Some(tile) = self.controlled(target, privileged) else {
            return;
        };
        let amount = value.num();
        let door = matches!(tile.block, 228 | 229);
        let enable = if door {
            amount.abs() > f64::from(0.000001_f32)
        } else {
            (amount as f32).abs() > 0.000001
        };
        let mut changed = false;
        if let Some(mut t) = self
            .world
            .tiles
            .get_mut(&tile.position)
            .filter(|t| t.identity() == tile.identity())
        {
            if !lvar_bool(value) && t.modifiers.disabled_by != Some(self.processor_pos) {
                t.modifiers.disabled_by = Some(self.processor_pos);
                changed = true;
            }
            if !door && t.enabled != enable {
                t.enabled = enable;
                changed = true;
            }
        }
        if door && control_door(self.world, &tile, enable) {
            changed = true;
            if let Ok(frame) = crate::network::wire::tile_config::encode_tile_config_broadcast(
                -1,
                tile.position,
                &[config::TYPEIO_BOOLEAN, u8::from(enable)],
            ) {
                self.out.broadcast(frame);
            }
        }
        if changed {
            self.changed()
        }
    }

    pub(super) fn control_color(&self, target: &LVar, value: f64, privileged: bool) {
        let Some(tile) = self
            .controlled(target, privileged)
            .filter(|t| t.block == 420)
        else {
            return;
        };
        let mut data = vec![1];
        data.extend_from_slice(&(value.to_bits() as i32).to_be_bytes());
        if apply_authorized_config(self.world, &tile, &data) {
            self.changed()
        }
    }

    fn copied_config(&self, source: i32, target: &DynamicTile) -> Option<Vec<u8>> {
        let source = self.world.tiles.get(&source)?.clone();
        // UnitFactory.config() returns an Integer plan, while its @config
        // sensor returns the corresponding UnitType. Copy the original type.
        if matches!(source.block,377..=379|386..=388) && matches!(target.block, 377..=379) {
            let plan = resolved_unit_factory_plan(source.block, &source.config)
                .map_or(-1, |(plan, _)| plan);
            let bytes = factory_plan_config(plan);
            return Some(if unit_factory_plan(target.block, &bytes).is_some() {
                bytes
            } else {
                factory_plan_config(-1)
            });
        }
        let obj = content_config(&source);
        if obj == LObject::Null {
            return None;
        }
        selection(block_stats(target.block).logic_config, &obj)
    }

    pub(super) fn control_config(&self, target: &LVar, value: &LVar, privileged: bool) {
        let Some(tile) = self.controlled(target, privileged) else {
            return;
        };
        if !value.isobj {
            if matches!(tile.block, 399 | 401) {
                if let Some(mut t) = self
                    .world
                    .tiles
                    .get_mut(&tile.position)
                    .filter(|b| b.identity() == tile.identity())
                {
                    payload_conveyor::set_direction(&mut t, value.num() as i32);
                    self.changed();
                }
            }
            return;
        }
        let mask = block_stats(tile.block).logic_config;
        if mask == 0 {
            return;
        }
        let Some(mut data) = (match value.objval {
            LObject::Building(pos) => self.copied_config(pos, &tile),
            _ => selection(mask, &value.objval),
        }) else {
            return;
        };
        if matches!(tile.block, 377..=379)
            && matches!(data.as_slice(), [5, 6, _, _])
            && unit_factory_plan(tile.block, &data).is_none()
        {
            data = factory_plan_config(-1);
        }
        if apply_authorized_config(self.world, &tile, &data) {
            self.changed()
        }
    }
}
