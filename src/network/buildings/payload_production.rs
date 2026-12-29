//! Construction consumes a whole scaled recipe when the cargo is created.
//! Deconstruction keeps incoming cargo separate from the work in progress.
//! Each item has its own refund accumulator and storage limit.
use super::{data::BuildingData, payload::Motion, router, spills};
use crate::{
    game::{
        building::{construction, payload, ConstructionStats},
        content::{block_health, block_requirements, block_stats},
        turn,
    },
    network::{
        economy::{
            carried_payload_requirements, decode_constructor_recipe, inventory_add,
            inventory_count, inventory_remove, inventory_total, move_in_at, move_out_payload,
            payload_block_accepts, payload_fits_limit,
        },
        outbound::FrameEmit,
        world::{BuildingIdentity, CarriedBuildPayload, CarriedPayload, DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

pub(crate) fn allowed(world: &DynamicWorld, producer: i16, selection: &[u8]) -> bool {
    let Some(spec) = decode_constructor_recipe(producer, selection)
        .and_then(|block| construction(producer, block))
    else {
        return false;
    };
    let rules = world.wave_rules.read();
    let on_planet = match rules.planet.as_str() {
        "serpulo" => spec.serpulo,
        "erekir" => spec.erekir,
        "sun" => true,
        _ => spec.serpulo && spec.erekir,
    };
    on_planet
        && !rules.block_banned(spec.block)
        && (spec.normal
            || rules.infinite_resources && spec.sandbox
            || rules.fog && spec.fog
            || rules.editor && spec.editor)
}

fn inputs(block: i16, multiplier: f32) -> impl Iterator<Item = (i16, i32)> {
    block_requirements(block)
        .iter()
        .map(move |&(item, amount)| (item as i16, (amount as f32 * multiplier).ceil() as i32))
}

pub(crate) fn supplied(world: &DynamicWorld, t: &DynamicTile) -> bool {
    decode_constructor_recipe(t.block, &t.config).is_none_or(|block| {
        let cost = world.wave_rules.read().build_cost_multiplier.max(0.);
        inputs(block, cost).all(|(id, amount)| inventory_count(&t.inventory, id) >= amount)
    })
}

pub(crate) fn recipe(
    world: &DynamicWorld,
    t: &DynamicTile,
) -> Option<(&'static ConstructionStats, f32)> {
    if !t.enabled || t.payload.is_some() {
        return None;
    }
    let block = decode_constructor_recipe(t.block, &t.config)?;
    let cost = world.wave_rules.read().build_cost_multiplier.max(0.);
    inputs(block, cost)
        .all(|(id, amount)| inventory_count(&t.inventory, id) >= amount)
        .then_some((construction(t.block, block)?, cost))
}

/// Payload.update runs even on a stationary conveyor. Storage that
/// normally has no Building.update pass samples both base efficiencies.
pub(crate) fn update_storage_payload(world: &DynamicWorld, tile: &mut DynamicTile) {
    if let Some(CarriedPayload::Build(b)) = tile.payload.as_deref_mut() {
        if matches!(b.tile.block, 306 | 307 | 345..=348) {
            sample_storage(&mut b.tile);
            b.sync.clear();
        } else {
            observe_tank(world, &b.tile);
        }
    }
}

/// A carried liquid router updates on the empty tile. Its dump has no
/// neighbours, but can unlock the contents before unloading begins.
pub(crate) fn observe_tank(world: &DynamicWorld, tank: &DynamicTile) {
    if tank.enabled
        && tank.liquid_amount > 0.0001
        && crate::network::economy::is_liquid_router(tank.block)
    {
        crate::network::simulation::campaign::produced(world, tank.team, 4, tank.stored_liquid, 1);
    }
}

pub(crate) fn sample_storage(tile: &mut DynamicTile) {
    tile.modifiers.storage_efficiency = if tile.enabled { [255; 2] } else { [0; 2] };
}

/// A fresh payload has not yet run Building.updateConsumption. Its empty
/// modules are followed by two zero efficiency bytes until the next tick.
pub(crate) fn fresh_build(world: &DynamicWorld, team: u8, block: i16) -> Option<CarriedPayload> {
    let s = block_stats(block);
    if !s.has_building {
        return None;
    }
    super::placement::create_controller(world, block);
    let mut tile = DynamicTile {
        block,
        team,
        health: block_health(block),
        config: vec![0],
        ..Default::default()
    };
    crate::network::economy::stations::initialize(&mut tile, &world.game_state);
    crate::network::economy::doors::initialize(&mut tile, &world.game_state);
    match block {
        // A constructed payload has not received Building.created on a
        // world tile. Its separator seed stays zero while carried.
        193 | 194 => {
            tile.building_data = Some(Box::new(BuildingData::Separator(Default::default())))
        }
        308..=314 | 320..=322 => {
            tile.building_data = Some(Box::new(BuildingData::Generation {
                efficiency: 0.,
                time: 0.,
            }))
        }
        315 | 316 | 323 | 324 => {
            tile.building_data = Some(Box::new(BuildingData::LiveGenerator(Default::default())))
        }
        244 => tile.shield = s.shield_health,
        249 => crate::network::combat::force::set_force_broken(&mut tile, true),
        281 => tile.stored_amount = -1,
        377..=379 | 386..=388 => {
            tile.config = crate::network::wire::tile_config::factory_plan_config(-1)
        }
        428 => {
            let p = world.game_state.extras.destruction.lock().rand.next_long() as i32;
            tile.building_data = Some(Box::new(BuildingData::LandingPriority(p)));
        }
        _ => {}
    }
    let mut sync = crate::engine::save_io::write_building_all_body(&tile).ok()?;
    let offset = 9
        + usize::from(s.has_items) * 2
        + usize::from(s.has_power) * 6
        + usize::from(s.has_liquids) * 2;
    sync.get_mut(offset..offset + 2)?.fill(0);
    Some(CarriedPayload::Build(CarriedBuildPayload {
        tile,
        version: s.revision,
        sync,
    }))
}

/// Empty buildings are live even before placement. In particular, belts
/// use global Time.time, while generators run on their own unboosted delta.
pub(crate) fn update_empty(world: &DynamicWorld, b: &mut CarriedBuildPayload, dt: f32) {
    let t = &mut b.tile;
    match t.block {
        306 | 307 | 345..=348 => sample_storage(t),
        418 => crate::network::economy::update_heat_source(t, dt),
        249 => crate::network::combat::force::set_force_broken(t, false),
        308..=314 | 320..=322 => {
            let duration = block_stats(t.block).fuel_duration;
            let mut time = super::base::generator_state(t).map_or(0., |q| q.1);
            if duration > 0. {
                time -= dt / duration;
            }
            let efficiency = f32::from(matches!(t.block, 313 | 314));
            t.building_data = Some(Box::new(BuildingData::Generation { efficiency, time }));
        }
        324 => {
            let mut run = crate::network::economy::generators::Run::get(t).unwrap_or_default();
            run.time -= dt / block_stats(t.block).fuel_duration;
            t.building_data = Some(Box::new(BuildingData::LiveGenerator(run)));
        }
        386..=388 => t.config = crate::network::wire::tile_config::factory_plan_config(0),
        398..=401 => {
            t.payload_progress =
                *world.game_state.simulation_time.read() % payload(t.block).unwrap().move_time
        }
        _ if crate::game::turrets::turret(t.block).is_some()
            && crate::game::content::block_placement(t.block).rotate =>
        {
            t.rotation = ((t.mass_driver_rotation / 90.).round() as i32).rem_euclid(4) as u8;
        }
        _ => {}
    }
    b.sync.clear();
}

fn keys(world: &DynamicWorld, first: i16) -> Vec<BuildingIdentity> {
    let mut order: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|v| v.block == first || v.block == first + 1)
        .map(|v| v.identity())
        .collect();
    order.sort_unstable_by_key(|k| (k.generation, k.position));
    order
}
fn supply(t: &DynamicTile, power: &HashMap<i32, f32>) -> f32 {
    if t.enabled {
        power.get(&t.position).copied().unwrap_or(0.).clamp(0., 1.)
    } else {
        0.
    }
}

pub(crate) fn construct(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut changed = false;
    for key in keys(world, 406) {
        let Some(t) = world
            .tiles
            .get(&key.position)
            .filter(|t| t.identity() == key && matches!(t.block, 406 | 407))
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= build(world, out, t, dt, power);
    }
    changed
}

pub(super) fn build(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let key = t.identity();
    let delta = dt * t.modifiers.time_scale;
    let mut state = Motion::get(&t);
    let progress = t.production_progress;
    let was_busy = t.payload.is_some();
    let mut consume = None;
    let mut active = 0.;
    if let Some((plan, multiplier)) = recipe(world, &t) {
        active = supply(&t, power);
        if active > 0. {
            t.production_progress += payload(t.block).unwrap().build_speed * (active * delta);
            if t.production_progress >= plan.build_time {
                let Some(built) = fresh_build(world, t.team, plan.block) else {
                    return false;
                };
                consume = Some((plan.block, multiplier));
                t.payload = Some(Box::new(built));
                state.x = 0.;
                state.y = 0.;
                t.production_progress %= 1.;
            }
        }
    } else if let Some(CarriedPayload::Build(b)) = t.payload.as_deref_mut() {
        update_empty(world, b, dt);
    }
    let moving = t.payload.is_some();
    if !moving && active == 0. && state.sample.unwrap_or(0.) == 0. {
        return false;
    }
    let Some(mut live) = world.tiles.get_mut(&key.position).filter(|q| {
        q.identity() == key
            && q.team == t.team
            && q.block == t.block
            && q.enabled == t.enabled
            && q.config == t.config
            && q.inventory == t.inventory
            && q.production_progress == progress
            && q.payload.is_some() == was_busy
    }) else {
        return false;
    };
    if let Some((block, cost)) = consume {
        for (id, amount) in inputs(block, cost) {
            if amount > 0 {
                inventory_remove(&mut live.inventory, id, amount);
            }
        }
    }
    live.production_progress = t.production_progress;
    live.payload = t.payload;
    state.sample = Some(active);
    state.store(&mut live);
    drop(live);
    if moving {
        move_out_payload(world, out, key.position, delta);
    }
    true
}

fn cost(world: &DynamicWorld, t: &DynamicTile, item: &CarriedPayload) -> f32 {
    let rules = world.wave_rules.read();
    match item {
        CarriedPayload::Unit(_) => {
            rules.unit_cost_multiplier * rules.team_rule(t.team).unit_cost_multiplier
        }
        CarriedPayload::Build(_) => rules.build_cost_multiplier,
    }
    .max(0.)
}

pub(crate) fn accepts(
    world: &DynamicWorld,
    t: &DynamicTile,
    local: bool,
    item: &CarriedPayload,
) -> bool {
    let Some(spec) = payload(t.block) else {
        return false;
    };
    if t.payload.is_some()
        || !payload_fits_limit(item, spec.payload_limit)
        || !payload_block_accepts(t.block, item)
    {
        return false;
    }
    let Some((_, requirements)) = carried_payload_requirements(item) else {
        return false;
    };
    if requirements.is_empty() {
        return false;
    }
    if local {
        return true;
    }
    let cap = block_stats(t.block).item_capacity as f32;
    let multiplier = cost(world, t, item);
    let mut full = false;
    for (id, amount) in requirements {
        let amount = amount as f32 * multiplier;
        if amount >= spec.item_buffer as f32 {
            return true;
        }
        full |= inventory_count(&t.inventory, id) as f32 + amount >= cap;
    }
    !full
}

fn reclaim(world: &DynamicWorld, out: Option<&dyn FrameEmit>, t: &mut DynamicTile, work: f32) {
    let Some(item) = t.payload.as_deref() else {
        return;
    };
    let Some((time, items)) = carried_payload_requirements(item) else {
        return;
    };
    if items.is_empty() || time <= 0. {
        return;
    }
    let multiplier = cost(world, t, item);
    let cap = block_stats(t.block).item_capacity;
    if t.payload_accum.len() != items.len() {
        t.payload_accum = vec![0.; items.len()];
    }
    if items
        .iter()
        .all(|&(id, _)| inventory_count(&t.inventory, id) < cap)
    {
        let shift = work / time;
        let portion = shift.min(1. - t.payload_progress);
        if t.payload_progress == 0. && shift > 0. {
            if let (Some(out), CarriedPayload::Build(b)) = (out, item) {
                if b.tile.stored_liquid >= 0 && b.tile.liquid_amount > 0. {
                    let size = f32::from(block_stats(t.block).size);
                    let per_cell = b.tile.liquid_amount / (size * size) * 2.;
                    for &pos in &t.occupied {
                        spills::deposit(world, out, pos, pos, b.tile.stored_liquid, per_cell);
                    }
                }
            }
        }
        t.payload_progress += shift;
        for (acc, &(_, amount)) in t.payload_accum.iter_mut().zip(&items) {
            *acc += amount as f32 * multiplier * portion;
        }
    }
    for (acc, &(id, _)) in t.payload_accum.iter_mut().zip(&items) {
        let amount = (*acc as i32).min(cap - inventory_count(&t.inventory, id));
        if amount > 0 {
            inventory_add(&mut t.inventory, id, amount);
            *acc -= amount as f32;
        }
    }
    if t.payload_progress >= 1. {
        for (acc, &(id, _)) in t.payload_accum.iter_mut().zip(&items) {
            if (*acc - 1.).abs() <= 0.0001 {
                if inventory_total(&t.inventory) >= cap {
                    return;
                }
                inventory_add(&mut t.inventory, id, 1);
                *acc = 0.;
            }
        }
        t.payload = None;
        t.payload_accum.clear();
    }
}

pub(crate) fn deconstruct(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut changed = false;
    for key in keys(world, 404) {
        let Some(t) = world
            .tiles
            .get(&key.position)
            .filter(|t| t.identity() == key && matches!(t.block, 404 | 405))
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= recycle(world, out, t, dt, power);
    }
    changed
}

pub(super) fn recycle(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let key = t.identity();
    let center = crate::network::economy::building_center(t.position, t.block);
    let active = if super::payload::processing_payload(&t) {
        supply(&t, power)
    } else {
        0.
    };
    if !recycle_step(world, &mut t, dt, active, center, Some(out)) {
        return false;
    }
    if let Some(mut live) = world
        .tiles
        .get_mut(&key.position)
        .filter(|v| v.identity() == key && v.team == t.team && v.block == t.block)
    {
        live.inventory = t.inventory;
        live.payload = t.payload;
        live.payload_rotation = t.payload_rotation;
        live.payload_progress = t.payload_progress;
        live.payload_accum = t.payload_accum;
        live.building_data = t.building_data;
        return true;
    }
    false
}

/// A machine in flight uses the carrier's power grid. Its tile is empty
/// and cannot dump items or liquids onto the old footprint.
pub(crate) fn recycle_step(
    world: &DynamicWorld,
    t: &mut DynamicTile,
    dt: f32,
    active: f32,
    center: (f32, f32),
    grid: Option<&dyn FrameEmit>,
) -> bool {
    let spec = payload(t.block).unwrap();
    let delta = dt * t.modifiers.time_scale;
    let mut state = Motion::get(t);
    let work = active * delta;
    if t.payload.is_none()
        && t.inventory.is_empty()
        && t.payload_progress == 0.
        && state.sample.unwrap_or(0.) == 0.
    {
        return false;
    }
    state.sample = Some(active);
    if grid.is_some() && !t.inventory.is_empty() {
        for _ in 0..spec.dump_rate {
            state.dump_clock += delta;
            router::dump(world, t, &mut state.dump_cursor, state.dump_clock as usize);
            state.dump_clock %= 1.;
        }
    }
    t.payload_rotation = turn(t.payload_rotation, 90., spec.rotate_speed * work);
    // PayloadBlock updates the incoming build until the deconstructor
    // moves it into its separate work slot.
    if state.inbound {
        update_storage_payload(world, t);
    }
    if state.inbound || t.payload.is_none() {
        t.payload_progress = 0.;
        t.payload_accum.clear();
        state.store(t);
        let ready = move_in_at(t, delta, center);
        state = Motion::get(t);
        if ready {
            if let Some((_, requirements)) =
                t.payload.as_deref().and_then(carried_payload_requirements)
            {
                t.payload_accum = vec![0.; requirements.len()];
                state.inbound = false;
            }
        }
    } else {
        reclaim(world, grid, t, work * spec.deconstruct_speed);
    }
    state.store(t);
    true
}
