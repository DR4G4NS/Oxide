//! Sensor contracts of building subclasses. Unsupported scalar measurements
//! yield null, including progress on a block without a production cycle.
use super::{num, DynamicTile, LAccess, LObject, SensorValue, WorldView, NULL};
use crate::game::{building, turrets};
use crate::network::{
    buildings::{data::BuildingData, driver::Driver, payload::Motion, projector::Projector},
    economy,
};

/// Deconstruction moves the payload into a dedicated work slot at the
/// centre. The input is then empty, but a content sensor can still query
/// the material being dismantled.
pub(super) fn processing_payload(t: &DynamicTile) -> bool {
    matches!(t.block, 404 | 405) && t.payload.is_some() && !Motion::get(t).inbound
}

pub(super) fn weapon(tile: &DynamicTile, item: LAccess) -> Option<SensorValue> {
    use LAccess::*;
    let stats = turrets::turret(tile.block)?;
    let state = tile.turret.as_deref();
    let control = state.map(|t| &t.control);
    let aim = control.map_or((0., 0.), |c| c.aim);
    let powered = !stats.item_turret() && !stats.liquid_turret() && !stats.continuous;
    Some(match item {
        Ammo if powered => num(tile.power_stored),
        Ammo => num(tile.ammo_units),
        AmmoCapacity if powered => num(1),
        AmmoCapacity => num(stats.max_ammo),
        CurrentAmmoType if stats.item_turret() => state
            .and_then(|t| t.magazine.last())
            .map(|x| x.0)
            .or_else(|| (tile.ammo_units > 0. && tile.stored_item >= 0).then_some(tile.stored_item))
            .map_or(NULL, |id| SensorValue::Obj(LObject::Item(id))),
        CurrentAmmoType if stats.liquid_turret() => {
            SensorValue::Obj(LObject::Liquid(tile.stored_liquid.max(0)))
        }
        Rotation => num(state.map_or(90., |t| t.rotation)),
        ShootX => num(aim.0 / 8.),
        ShootY => num(aim.1 / 8.),
        Shooting => num(control.is_some_and(|c| c.shooting)),
        Heat if stats.heat > 0. => num(control.map_or(0., |c| c.heat)),
        Efficiency => num(control.map_or(0., |c| c.efficiency)),
        Progress => {
            let load = (tile.production_progress / stats.reload).clamp(0., 1.);
            num(if tile.block == 366 { 1. - load } else { load })
        }
        _ => return None,
    })
}

pub(super) fn progress(t: &DynamicTile) -> SensorValue {
    let fraction = |time: f32| (t.production_progress / time).clamp(0., 1.);
    num(match t.block {
        404 | 405 => t.payload_progress,
        5..=20 | 406 | 407 | 418 => t.production_progress,
        245 | 246 => {
            let Some(spec) = building::projector(t.block) else {
                return NULL;
            };
            (Projector::of(t).charge.unwrap_or(0.) / spec.reload).clamp(0., 1.)
        }
        257 | 258 | 260 => t.conveyor_items.first().map_or(0., |&(_, p)| p),
        271 => 1. - Driver::of(t).reload,
        272 | 273 => t.transport_progress,
        377..=379 | 386..=388 => {
            economy::unit_factory_recipe(t.block, &t.config).map_or(0., |p| fraction(p.build_time))
        }
        380..=383 | 389..=392 => {
            economy::reconstructor_recipe(t.block).map_or(0., |p| fraction(p.build_time))
        }
        402 | 403 => {
            let time = building::driver(t.block).unwrap().reload;
            let reload = Motion::get(t).launcher.map_or(0., |s| s.reload);
            (1. - reload / time).clamp(0., 1.)
        }
        _ => return NULL,
    })
}

pub(super) fn efficiency(t: &DynamicTile) -> f32 {
    if let Some(value) = t.modifiers.base_efficiency {
        return value;
    }
    match t.block {
        262 | 263 | 293 | 294 => crate::network::buildings::bridge::efficiency(t),
        281 => match t.building_data.as_deref() {
            Some(BuildingData::CargoLoader { efficiency }) => *efficiency,
            _ => 0.,
        },
        306 | 307 | 345..=348 => f32::from(t.modifiers.storage_efficiency[0]) / 255.,
        426..=428 => crate::network::buildings::landing::sample(t, 0.),
        198 | 209 => economy::disposal::sample(t).map_or(0., |s| s.1),
        244 | 251 => t.transport_progress,
        245..=248 => Projector::of(t).consumption.map_or(0., |v| v.0),
        393..=395 => economy::assembly::sample(t),
        402..=409 | 416 | 417 => Motion::get(t).sample.unwrap_or(0.),
        432..=434 | 443 => t.processor().map_or(0., |p| p.efficiency),
        _ => 0.,
    }
}

pub(super) fn constructing(t: &DynamicTile, item: LAccess) -> SensorValue {
    match item {
        LAccess::Building => SensorValue::Obj(LObject::Block(t.stored_amount as i16)),
        LAccess::Breaking => num(t.actively_breaking()),
        _ => NULL,
    }
}

pub(super) fn display(view: &WorldView, t: &DynamicTile, item: LAccess) -> SensorValue {
    let (root, _, _) =
        crate::network::buildings::logic_io::display_layout(view.world, t.position, t.block);
    let generation = view.world.tiles.get(&root).map(|t| t.generation);
    let Some(data) = view
        .world
        .logic_display_commands
        .get(&root)
        .filter(|d| Some(d.generation) == generation)
    else {
        return num(0);
    };
    if item == LAccess::Operations {
        num(data.operations as f64)
    } else {
        num(data.commands.len() as f64)
    }
}
