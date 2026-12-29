//! Power-network coordination: roles, generator efficiency, graph components,
//! power diode transfers, beam nodes, power connectivity. The economy facade
//! re-exports through crate::network::economy::*. economy_is_power_node is a
//! de-collided wrapper (the authoritative is_power_node lives in
//! buildings::power).

use crate::network::buildings::construction::dynamic_at;
use crate::network::buildings::power as power_nodes;
use crate::network::buildings::snapshot::*;
use crate::network::economy::spec::{
    factory_recipe, inventory_count, inventory_total, offset_position,
};
use crate::network::world::*;
use crate::state::{game_state::GameState, power::Reading};
use dashmap::DashMap;

use super::*;
mod batteries;
pub(super) mod carried;
mod graph;
mod inputs;
use batteries::Bank;
pub(super) use inputs::ready as inputs_ready;

pub(crate) fn power_role(block: i16) -> Option<PowerRole> {
    let stats = crate::game::content::block_stats(block);
    if !stats.has_power {
        return None;
    }
    // PowerSource extends PowerNode. Its nominal output is separate
    // from the PowerGenerator production column.
    let production = match block {
        410 => 1_000_000. / 60.,
        _ => stats.power_production,
    };
    // Only auto-linking uses a radius. Beam nodes have cardinal links.
    let node_range = match block {
        302 | 410 => 6. * 8.,
        303 => 15. * 8.,
        304 => 40. * 8.,
        _ => 0.,
    };
    let demand = match block {
        REGEN_PROJECTOR_BLOCK => crate::game::building::REGEN.power,
        SHOCKWAVE_TOWER_BLOCK => crate::game::building::SHOCKWAVE.power,
        _ => crate::game::building::repair_station(block).map_or(stats.power_usage, |s| s.power),
    };
    Some(PowerRole {
        production,
        demand,
        inputs_ready: true,
        node_range,
        battery_capacity: stats.power_capacity,
    })
}

pub(crate) fn stored_liquid_amount(tile: &DynamicTile, liquid: i16) -> f32 {
    // Transport uses the active slot for pressure and sync. Older saves
    // can also have an outdated copy of the slot in the residual list.
    if matches!(tile.block, 286..=294 | 296..=301 | 408 | 409) && tile.stored_liquid == liquid {
        return tile.liquid_amount.max(0.);
    }
    tile.liquid_inventory
        .iter()
        .find_map(|(stored, amount)| (*stored == liquid).then_some(*amount))
        .or_else(|| (tile.stored_liquid == liquid).then_some(tile.liquid_amount))
        .unwrap_or(0.0)
        .max(0.0)
}

pub(crate) fn continuous_liquid_efficiency(
    tile: &DynamicTile,
    liquid: i16,
    amount_per_tick: f32,
    scaled_delta: f32,
) -> f32 {
    if amount_per_tick <= 0.0 {
        return 1.0;
    }
    (stored_liquid_amount(tile, liquid) / (amount_per_tick * scaled_delta.max(0.000_001)))
        .clamp(0.0, 1.0)
}

pub(crate) fn item_explosiveness(item: i16) -> f32 {
    crate::game::content::item_stats(item).map_or(0.0, |stats| stats.explosiveness)
}

pub(crate) fn active_cycle_item(tile: &DynamicTile, accepted: impl Fn(i16) -> bool) -> Option<i16> {
    if tile.production_progress > 0.0 && accepted(tile.stored_item) {
        return Some(tile.stored_item);
    }
    tile.inventory
        .iter()
        .find_map(|(item, amount)| (*amount > 0 && accepted(*item)).then_some(*item))
}

/// Keep a single production sample for the entire power graph update.
pub(crate) fn generator_efficiency(
    world: &DynamicWorld,
    tile: &DynamicTile,
    scaled_delta: f32,
) -> f32 {
    match tile.block {
        id if super::generators::handles(id) => {
            super::generators::production(world, tile, scaled_delta)
        }
        409 => tile.output_liquid_amount.max(0.0),
        410 => 1.0,
        _ => 1.0,
    }
}

pub(crate) fn output_item_fits(
    tile: &DynamicTile,
    inputs: &[(i16, i32)],
    output: (i16, i32),
    cap: i32,
) -> bool {
    inventory_total(&tile.inventory) - inputs.iter().map(|(_, amount)| *amount).sum::<i32>()
        + output.1
        <= cap
}

fn weapon_request(tile: &DynamicTile) -> bool {
    if let Some(stats) = crate::game::turrets::turret(tile.block) {
        let control = tile.turret.as_ref().map(|state| &state.control);
        let shooting = control.is_some_and(|c| c.shooting);
        if stats.continuous {
            return shooting && (stats.fuel < 0 || stored_liquid_amount(tile, stats.fuel) > 0.0);
        }
        if stats.duration > 0.0 {
            return shooting
                || control.is_some_and(|c| c.fired || c.beam.is_some() || c.target.is_some());
        }
        return (shooting || tile.production_progress < stats.reload)
            && (!stats.item_turret() || tile.ammo_units >= f32::from(stats.ammo_per_shot));
    }
    false
}

/// Demand also depends on output space, target locks and cooldowns.
/// Idle buildings can still have all their mandatory inputs.
pub(crate) fn should_consume_power(world: &DynamicWorld, tile: &DynamicTile) -> bool {
    // BuildTurret queries the queue and the previous supply sample.
    // Disabling clears that sample during updateConsumption.
    if tile.block == 252 {
        return crate::network::buildings::build_tower::requests_power(world, tile);
    }
    if !tile.enabled {
        return false;
    }
    if crate::game::building::repair_station(tile.block).is_some() {
        return super::stations::requests_power(tile);
    }
    if tile.block == 281 {
        return tile.stored_amount <= 0 && super::loader::supplied(world, tile);
    }
    if tile.block == REGEN_PROJECTOR_BLOCK {
        return super::regen::requests_power(tile);
    }
    if tile.block == SHOCKWAVE_TOWER_BLOCK {
        return crate::network::combat::shockwave::requests_power(tile);
    }
    if is_pump(tile.block) {
        return super::pumps::requests_power(world, tile);
    }
    if matches!(tile.block, 426 | 427) {
        return crate::network::buildings::landing::requests_power(tile);
    }
    if matches!(tile.block, 263 | 294) {
        return crate::network::buildings::bridge::consumes_power(tile);
    }
    if let Some(s) = crate::game::building::projector(tile.block) {
        return s.has_boost || crate::network::buildings::projector::supplied(tile, s);
    }
    if crate::game::turrets::support(tile.block).is_some() {
        return tile
            .turret
            .as_ref()
            .is_some_and(|s| s.control.target.is_some() || s.control.threat.is_some());
    }
    if crate::game::turrets::turret(tile.block).is_some() {
        return weapon_request(tile);
    }
    if super::drilling::handles(tile.block) {
        return super::drilling::requests_power(world, tile);
    }
    if matches!(tile.block, 404 | 405) {
        return tile.payload.is_some()
            && !crate::network::buildings::payload::Motion::get(tile).inbound;
    }
    if matches!(tile.block, 406 | 407) {
        return crate::network::buildings::payload_production::recipe(world, tile).is_some();
    }
    if matches!(tile.block, 408 | 409) {
        return tile.payload.is_some();
    }
    if tile.block == 316 {
        return world.wave_rules.read().team_rule(tile.team).cheat
            || ((inventory_count(&tile.inventory, 14) > 0
                || (tile.stored_item == 14
                    && tile.production_progress > 0.
                    && super::generators::Run::get(tile).is_none()))
                && stored_liquid_amount(tile, 3) > 0.000_000_025);
    }
    if super::crafting::handles(tile.block) {
        return super::crafting::requests_power(world, tile);
    }
    if matches!(tile.block, 193 | 194) {
        return super::separation::requests_power(world, tile);
    }
    match tile.block {
        429 => inputs_ready(world, tile, 1.),
        393..=395 => super::assembly::requests_power(world, tile),
        377..=383 | 386..=392 => unit_block_consumption_ready(
            Some(world),
            tile,
            &world.wave_rules.read(),
            *world.game_state.simulation_time.read(),
        ),
        _ => true,
    }
}

pub(crate) fn effective_power_role(
    world: &DynamicWorld,
    tile: &DynamicTile,
    delta_ticks: f32,
) -> Option<PowerRole> {
    sample_role(
        world,
        tile,
        delta_ticks,
        power_role(tile.block)?,
        Sample::Immediate,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Sample {
    Immediate,
    BeforeBuildings,
}

fn admitted(w: &DynamicWorld, t: &DynamicTile, dt: f32) -> bool {
    inputs_ready(w, t, dt) || w.wave_rules.read().team_rule(t.team).cheat
}

/// Capture this building's mandatory inputs before it consumes them. An
/// earlier source in the same group can already have delivered a stack.
pub(crate) fn sample_consumption(w: &DynamicWorld, t: &mut DynamicTile, dt: f32) -> bool {
    // These consumers determine admission inside their own
    // consumption cycle, even if they have no current target. Reading
    // their previous cycle here adds a tick after power or fuel returns.
    if matches!(t.block, 252..=254 | 384 | 385 | 393..=395 | 397)
        || !crate::game::content::block_stats(t.block).unbuffered_consumer
    {
        return false;
    }
    let value = Some(admitted(w, t, dt));
    if value == t.modifiers.power_ready {
        return false;
    }
    let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|q| q.identity() == t.identity())
    else {
        return false;
    };
    live.modifiers.power_ready = value;
    t.modifiers.power_ready = value;
    true
}

// requestedPower consults the current shouldConsume override even though
// shouldConsumePower was latched during the last building pass. SolidPump,
// WallCrafter and weapon overrides do not all test the enabled bit.
fn current_request(world: &DynamicWorld, tile: &DynamicTile) -> bool {
    match tile.block {
        316 | 429 => tile.enabled,
        377..=383 | 386..=392 => super::unit_power_request(world, tile),
        426 | 427 => crate::game::building::pad(tile.block)
            .is_some_and(|spec| tile.production_progress < spec.duration),
        193 | 194 => super::separation::wants_output(tile),
        b if super::crafting::handles(b) => super::crafting::wants_output(world, tile),
        b if super::drilling::handles(b) => {
            (tile.enabled || matches!(b, 333 | 334)) && super::drilling::wants_output(world, tile)
        }
        b if is_pump(b) => {
            (tile.enabled || crate::game::content::block_stats(b).pump_liquid >= 0)
                && super::pumps::wants_output(world, tile)
        }
        b if crate::game::turrets::turret(b).is_some() => weapon_request(tile),
        _ => should_consume_power(world, tile),
    }
}

fn sample_role(
    world: &DynamicWorld,
    tile: &DynamicTile,
    delta_ticks: f32,
    mut role: PowerRole,
    sample: Sample,
) -> Option<PowerRole> {
    let previous = sample == Sample::BeforeBuildings;
    role.inputs_ready = !crate::game::content::block_stats(tile.block).unbuffered_consumer
        || if previous {
            tile.modifiers.power_ready.unwrap_or(false)
        } else {
            admitted(world, tile, delta_ticks)
        };
    let wants_power = if previous {
        current_request(world, tile)
    } else {
        should_consume_power(world, tile)
    };
    if !role.inputs_ready || !wants_power {
        role.demand = 0.0;
    } else if tile.block == 408 {
        let stats = crate::game::building::payload(408)?;
        role.demand = if let Some(value) = tile.payload.as_deref() {
            let battery = matches!(value,CarriedPayload::Build(b) if crate::game::content::block_stats(b.tile.block).buffered_power);
            stats.base_power
                + if battery && tile.production_progress < 1. {
                    stats.power_rate
                } else {
                    0.
                }
        } else {
            0.
        };
    }
    if !tile.enabled {
        role.production = 0.;
        role.battery_capacity = 0.;
        return Some(role);
    }
    if tile.block == 409 {
        role.production = tile.output_liquid_amount.max(0.0);
    } else if role.production > 0.0 {
        let scaled_delta = delta_ticks.max(0.000_001) * tile.modifiers.time_scale;
        role.production *= if previous && super::generators::handles(tile.block) {
            crate::network::buildings::base::generator_state(tile).map_or(0., |s| s.0)
        } else {
            generator_efficiency(world, tile, scaled_delta)
        };
    }
    if role.production > 0.0 {
        role.production *= tile.modifiers.time_scale;
    }
    Some(role)
}

pub(crate) fn compute_power_efficiency(
    world: &DynamicWorld,
) -> std::collections::HashMap<i32, f32> {
    if world.wave_rules.read_recursive().editor {
        // No PowerGraph updates in the editor. Keep the last reading even
        // if a source has just been removed. A replacement starts from its
        // own PowerModule, identified by the building's generation.
        let values = world.game_state.extras.power_meter.read().values.clone();
        return world
            .tiles
            .iter()
            .filter(|t| crate::game::content::block_stats(t.block).has_power)
            .map(|t| {
                (
                    t.position,
                    values
                        .get(&(t.position, t.generation))
                        .map_or(t.power_stored, |reading| reading.status),
                )
            })
            .collect();
    }
    calculate_power_network(world, None)
}

pub(crate) fn advance_grid(world: &DynamicWorld, delta_ticks: f32) -> HashMap<i32, f32> {
    advance(world, delta_ticks, Sample::BeforeBuildings)
}

#[cfg(test)]
pub(crate) fn update_power_network(world: &DynamicWorld, delta_ticks: f32) -> HashMap<i32, f32> {
    advance(world, delta_ticks, Sample::Immediate)
}

fn advance(
    world: &DynamicWorld,
    delta_ticks: f32,
    sample: Sample,
) -> std::collections::HashMap<i32, f32> {
    let efficiency = calculate(world, Some(delta_ticks.max(0.0)), sample);
    // P1: PowerDiode (305) — insulated block that transfers battery energy
    // from its BACK PowerGraph component to its FRONT component when the
    // back is more charged (PowerDiodeBuild.updateTile). The diode itself
    // never joins the two networks (it has no PowerRole and power_connected
    // only links power-role vertices).
    apply_power_diode_transfers(world);
    refresh_beam_power_links(world);
    efficiency
}

pub(crate) fn power_graph_components(
    world: &DynamicWorld,
    vertices: &[(DynamicTile, PowerRole)],
) -> Vec<usize> {
    let mut components = vec![usize::MAX; vertices.len()];
    for (id, group) in graph::components(world, vertices).into_iter().enumerate() {
        for member in group {
            components[member] = id;
        }
    }
    components
}

/// P1-01: semantic view of one power component without Java `PowerGraph`
/// identity. `members` are tile origins in the connected set.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct PowerComponentSnapshot {
    pub members: Vec<i32>,
    pub battery_stored: f32,
    pub battery_capacity: f32,
}

pub(crate) fn power_role_vertices(world: &DynamicWorld) -> Vec<(DynamicTile, PowerRole)> {
    let mut vertices: Vec<_> = world
        .tiles
        .iter()
        .filter_map(|tile| power_role(tile.block).map(|role| (tile.clone(), role)))
        .collect();
    vertices.sort_unstable_by_key(|(t, _)| (t.generation, t.position));
    vertices
}

pub(crate) fn snapshot_for_component(
    world: &DynamicWorld,
    vertices: &[(DynamicTile, PowerRole)],
    components: &[usize],
    component_id: usize,
) -> PowerComponentSnapshot {
    let mut members = Vec::new();
    let mut battery_stored = 0.0;
    let mut battery_capacity = 0.0;
    for (index, (tile, role)) in vertices.iter().enumerate() {
        if components[index] != component_id {
            continue;
        }
        members.push(tile.position);
        if tile.enabled && role.battery_capacity > 0.0 {
            battery_capacity += role.battery_capacity;
            battery_stored += world
                .tiles
                .get(&tile.position)
                .map(|live| live.power_stored.clamp(0.0, role.battery_capacity))
                .unwrap_or(0.0);
        }
    }
    members.sort_unstable();
    PowerComponentSnapshot {
        members,
        battery_stored,
        battery_capacity,
    }
}

/// Lookup the component that contains `position`, if that tile has a power
/// role. Distinct members of the same component return identical totals.
pub(crate) fn power_component_at(
    world: &DynamicWorld,
    position: i32,
) -> Option<PowerComponentSnapshot> {
    let tile = dynamic_at(world, position)?;
    let vertices = power_role_vertices(world);
    let index = vertices
        .iter()
        .position(|(candidate, _)| candidate.position == tile.position)?;
    let components = power_graph_components(world, &vertices);
    Some(snapshot_for_component(
        world,
        &vertices,
        &components,
        components[index],
    ))
}

/// Official PowerDiodeBuild.updateTile (158.1): compare the complete power
/// graphs touching the back/front ports, then use PowerGraph.transferPower on
/// every enabled battery in those components. Only flows back -> front.
pub(crate) fn apply_power_diode_transfers(world: &DynamicWorld) {
    let mut diodes: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|tile| tile.block == 305 && tile.enabled)
        .map(|tile| {
            let back = offset_position(tile.position, tile.rotation.wrapping_add(2) % 4);
            let front = offset_position(tile.position, tile.rotation);
            (tile.generation, tile.position, back, front, tile.team)
        })
        .collect();
    if diodes.is_empty() {
        return;
    }
    diodes.sort_unstable();
    let vertices = power_role_vertices(world);
    let components = power_graph_components(world, &vertices);
    let index_by_position: HashMap<i32, usize> = vertices
        .iter()
        .enumerate()
        .map(|(index, (tile, _))| (tile.position, index))
        .collect();

    for (_, _, back, front, team) in diodes {
        let Some(back_tile) = dynamic_at(world, back) else {
            continue;
        };
        let Some(front_tile) = dynamic_at(world, front) else {
            continue;
        };
        if back_tile.team != team || front_tile.team != team {
            continue;
        }
        let Some(&back_index) = index_by_position.get(&back_tile.position) else {
            continue;
        };
        let Some(&front_index) = index_by_position.get(&front_tile.position) else {
            continue;
        };
        let back_component = components[back_index];
        let front_component = components[front_index];
        if back_component == front_component {
            continue;
        }
        let bank = |id| {
            Bank::collect(
                world,
                vertices
                    .iter()
                    .enumerate()
                    .filter_map(|(index, member)| (components[index] == id).then_some(member)),
            )
        };
        let back_bank = bank(back_component);
        let front_bank = bank(front_component);
        let (back_capacity, back_stored) = (back_bank.capacity, back_bank.stored);
        let (front_capacity, front_stored) = (front_bank.capacity, front_bank.stored);
        if back_capacity <= 0.0 || front_capacity <= 0.0 {
            continue;
        }
        // Official guard: only transfer when the back graph is MORE charged.
        if back_stored / back_capacity <= front_stored / front_capacity {
            continue;
        }
        let target_percentage = (front_stored + back_stored) / (front_capacity + back_capacity);
        let amount = (target_percentage * front_capacity - front_stored) / 2.0;
        let amount = amount.clamp(0., (front_capacity - front_stored).max(0.));
        let mut meter = world.game_state.extras.power_meter.write();
        *meter
            .transfers
            .entry((back_tile.position, back_tile.generation))
            .or_default() -= amount;
        *meter
            .transfers
            .entry((front_tile.position, front_tile.generation))
            .or_default() += amount;
        drop(meter);
        back_bank.transfer(Some(world), -amount);
        front_bank.transfer(Some(world), amount);
    }
}

/// A consumer with missing inputs gets a hypothetical power level. It
/// draws no current until those inputs are present on another update.
struct Supply {
    demand: f32,
    available: f32,
    status: f32,
}

impl Supply {
    fn resolve(produced: f32, demand: f32, stored: f32, transfer: impl FnOnce(f32) -> f32) -> Self {
        let diff = produced - demand;
        let transferred = if diff.abs() > 1e-6 {
            transfer(diff)
        } else {
            0.
        };
        let available = produced - transferred;
        let status = if demand.abs() <= 0.000001 {
            f32::from(diff > 1e-6 || available.abs() > 0.000001 || stored.abs() > 0.000001)
        } else {
            (available / demand).clamp(0., 1.)
        };
        Self {
            demand,
            available,
            status,
        }
    }

    fn estimate(&self, extra: f32) -> f32 {
        if self.demand + extra > 0. || self.available > 0. {
            (self.available / (self.demand + extra)).clamp(0., 1.)
        } else {
            0.
        }
    }
}

pub(crate) fn calculate_power_network(
    world: &DynamicWorld,
    delta_ticks: Option<f32>,
) -> std::collections::HashMap<i32, f32> {
    calculate(world, delta_ticks, Sample::Immediate)
}

fn calculate(world: &DynamicWorld, delta_ticks: Option<f32>, sample: Sample) -> HashMap<i32, f32> {
    let role_delta = delta_ticks.unwrap_or(1.0).max(0.000_001);
    // Sampling demand or heat can inspect another tile. Own the building
    // snapshots and release every map guard before any of those queries.
    let vertices: Vec<_> = power_role_vertices(world)
        .into_iter()
        .filter_map(|(tile, base)| {
            sample_role(world, &tile, role_delta, base, sample).map(|role| (tile, role))
        })
        .collect();
    let mut efficiency = HashMap::with_capacity(vertices.len());
    let mut measured = delta_ticks.map(|_| HashMap::with_capacity(vertices.len()));
    let transferred = if measured.is_some() {
        std::mem::take(&mut world.game_state.extras.power_meter.write().transfers)
    } else {
        HashMap::new()
    };
    for mut component in graph::components(world, &vertices) {
        let start = component[0];
        let delta = delta_ticks.unwrap_or(1.);
        if world
            .wave_rules
            .read()
            .team_rule(vertices[start].0.team)
            .cheat
            && component.iter().any(|&i| {
                crate::game::content::block_stats(vertices[i].0.block).unbuffered_consumer
            })
        {
            for i in component {
                let tile = &vertices[i].0;
                efficiency.insert(tile.position, 1.);
                if let Some(values) = &mut measured {
                    let mut value = world
                        .game_state
                        .extras
                        .power_meter
                        .read()
                        .values
                        .get(&(tile.position, tile.generation))
                        .copied()
                        .unwrap_or_default();
                    value.status = 1.;
                    values.insert((tile.position, tile.generation), value);
                }
            }
            continue;
        }
        // Vertices follow placement order. The graph walk may visit a
        // consumer via several links, which must not reorder float sums.
        component.sort_unstable();
        let produced_energy: f32 = component
            .iter()
            .map(|&i| vertices[i].1.production * delta)
            .sum();
        // ConsumePower charges usage times Building.delta(), including
        // a local boost or slowdown, for each consumer separately.
        let demanded_energy: f32 = component
            .iter()
            .map(|&i| vertices[i].1.demand * (delta * vertices[i].0.modifiers.time_scale))
            .sum();
        let bank = Bank::collect(world, component.iter().map(|&i| &vertices[i]));
        let mut incoming = 0.;
        if !transferred.is_empty() {
            for &index in &component {
                let t = &vertices[index].0;
                if let Some(energy) = transferred.get(&(t.position, t.generation)) {
                    incoming += energy;
                }
            }
        }
        let supply = Supply::resolve(produced_energy, demanded_energy, bank.stored, |diff| {
            bank.transfer(delta_ticks.map(|_| world), diff)
        });
        for index in component {
            let tile = &vertices[index].0;
            let mut supplied = supply.status;
            // Unavailable consumers estimate the coverage they would
            // receive if they started drawing power now.
            if !vertices[index].1.inputs_ready {
                let extra = crate::game::content::block_stats(tile.block).power_usage
                    * (delta * tile.modifiers.time_scale);
                supplied = supply.estimate(extra);
            }
            efficiency.insert(tile.position, supplied);
            if let Some(values) = &mut measured {
                values.insert(
                    (tile.position, tile.generation),
                    Reading {
                        input: (produced_energy + incoming) / role_delta * 60.,
                        output: demanded_energy / role_delta * 60.,
                        capacity: bank.capacity,
                        stored: bank.stored,
                        status: supplied,
                    },
                );
            }
        }
    }
    if let Some(values) = measured {
        world.game_state.extras.power_meter.write().values = values;
    }
    efficiency
}

/// Official PowerNode subclasses (power-node, power-node-large, surge-tower).
/// Their `laserRange` is an autolink/placement aid (PowerNode.getPotentialLinks,
/// PowerNode.java:221-233 + placed() 399-409) that materializes into
/// `power.links`; it is NOT a live graph edge in v158.1 (no getPowerConnections
/// override — BuildingComp.java:1189-1207 applies). Live edges are:
/// generic proximity (adjacency) for powered buildings when at least one side
/// can output/conduct power, INCLUDING nodes, plus the configured links
/// (BuildingComp.getPowerConnections lines 1193-1205).
pub(crate) fn economy_is_power_node(block: i16) -> bool {
    crate::network::buildings::power::is_power_node(block)
}

/// `(BeamNode.range, block.size)` for BeamNode subclasses. The range comes
/// from `src/game/block_beam_ranges.tsv` (v159.7 Blocks.java oracle); the
/// footprint from `block_sizes.tsv`.
pub(crate) fn beam_node_spec(block: i16) -> Option<(i32, i32)> {
    let range = crate::game::content::block_beam_range(block)?;
    Some((range, i32::from(crate::game::content::block_size(block))))
}

/// `BeamNodeBuild.updateDirections`: scan each cardinal ray from just beyond
/// the source footprint and select the first same-team connected-power
/// building that is not a PowerNode. Non-powered buildings are transparent;
/// an insulated building terminates the ray.
pub(crate) fn beam_target(
    world: &DynamicWorld,
    source: &DynamicTile,
    direction: u8,
) -> Option<i32> {
    let (range, size) = beam_node_spec(source.block)?;
    let (dx, dy) = match direction % 4 {
        0 => (1, 0),
        1 => (0, 1),
        2 => (-1, 0),
        _ => (0, -1),
    };
    let source_x = (source.position >> 16) as i16 as i32;
    let source_y = source.position as i16 as i32;
    let half = size / 2;
    for distance in (1 + half)..=(range + half) {
        let x = source_x + dx * distance;
        let y = source_y + dy * distance;
        if x < 0 || y < 0 || x >= world.width || y >= world.height {
            break;
        }
        let position = (x << 16) | (y as u16 as i32);
        let dynamic = dynamic_at(world, position);
        let block = dynamic.as_ref().map_or_else(
            || world.base_blocks[(y * world.width + x) as usize],
            |tile| tile.block,
        );
        if crate::network::buildings::power::is_insulated_block(block) {
            break;
        }
        let Some(other) = dynamic else {
            continue;
        };
        if other.position != source.position
            && other.team == source.team
            && power_role(other.block).is_some()
            && !economy_is_power_node(other.block)
        {
            return Some(other.position);
        }
    }
    None
}

pub(crate) fn beam_nodes_connected(
    _world: &DynamicWorld,
    left: &DynamicTile,
    right: &DynamicTile,
) -> bool {
    // Distribution uses the previous tick's BeamNode scan materialized in
    // `power_links` (Logic.updateEntities: powerGraph then build.update).
    (beam_node_spec(left.block).is_some() && left.power_links.contains(&right.position))
        || (beam_node_spec(right.block).is_some() && right.power_links.contains(&left.position))
}

pub(crate) fn beam_east_target(world: &DynamicWorld, source: &DynamicTile) -> Option<i32> {
    beam_target(world, source, 0)
}

/// Drop materialized links whose target building no longer exists. Java's
/// real cleanup is `powerGraphRemoved` (BuildingComp.java:1172-1183), run
/// from `onProximityRemoved` on EVERY destruction - including `crushFragile`
/// paths that bypass the placement lifecycle - so a vanilla server would not
/// stream dead entries either; `getPowerConnections` only filters reads
/// (BuildingComp.java:1206-1207). The port materializes `power_links` as a
/// plain list, so it prunes eagerly to keep the world stream and graph hints
/// free of phantom lasers with the same net result.
fn prune_dead_power_links(world: &DynamicWorld) {
    let holders: Vec<(i32, Vec<i32>)> = world
        .tiles
        .iter()
        .filter(|tile| !tile.power_links.is_empty())
        .map(|tile| (tile.position, tile.power_links.clone()))
        .collect();
    for (holder, links) in holders {
        let dead: Vec<i32> = links
            .into_iter()
            .filter(|target| !world.tiles.contains_key(target))
            .collect();
        if dead.is_empty() {
            continue;
        }
        if let Some(mut live) = world.tiles.get_mut(&holder) {
            live.power_links.retain(|link| !dead.contains(link));
        }
    }
}

/// Refresh beam links after power distribution. A beam with a shorter range
/// can receive a link from a longer beam and a power node can independently
/// attach a laser. Only retire the old edge if neither beam still targets it.
pub(crate) fn refresh_beam_power_links(world: &DynamicWorld) {
    prune_dead_power_links(world);
    let mut beams: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| beam_node_spec(t.block).is_some())
        .map(|t| t.clone())
        .collect();
    if beams.is_empty() {
        return;
    }
    // A newly observed destination appends to the power module in scan
    // order (east, north, west, south). Leave steady links in place.
    beams.sort_unstable_by_key(|t| (t.generation, t.position));
    let mut connected = HashSet::new();
    let mut links = Vec::new();
    for beam in &beams {
        for direction in 0..4 {
            if let Some(to) = beam_target(world, beam, direction) {
                if connected.insert((beam.position, to)) {
                    connected.insert((to, beam.position));
                    links.push((beam.position, to));
                }
            }
        }
    }
    for beam in &beams {
        for &old in &beam.power_links {
            if connected.contains(&(beam.position, old))
                || world.tiles.get(&old).is_some_and(|other| {
                    // Standalone batteries stay outside Groups.build.
                    // BeamNode only unlinks an old, still-added target.
                    // A PowerNode is never a ray target and owns its laser.
                    other.team == beam.team
                        && (economy_is_power_node(other.block)
                            || !crate::game::content::block_stats(other.block).update)
                })
            {
                continue;
            }
            power_nodes::remove_bidirectional_link(world, beam.position, old);
        }
    }
    for (from, to) in links {
        power_nodes::add_bidirectional(world, from, to);
    }
}

/// Whether `left` and `right` share a power graph edge. Mirrors official
/// BuildingComp.getPowerConnections (BuildingComp.java:1189-1207):
///   1. explicit `power.links` (PowerNode config, both directions, same team)
///      are edges at any distance — checked first;
///   2. generic proximity: same-team powered buildings whose occupied
///      footprints are orthogonally adjacent share an edge when the pair is
///      not two non-conductive consumers — this INCLUDES power nodes;
///   3. radius fallback stays ONLY for non-power-node blocks that expose a
///      node range. Beam nodes use their materialized directional links.
pub(crate) fn power_connected(
    world: &DynamicWorld,
    left: &(DynamicTile, PowerRole),
    right: &(DynamicTile, PowerRole),
) -> bool {
    if left.0.team != right.0.team {
        return false;
    }
    let left_explicit = left.0.power_links.contains(&right.0.position);
    let right_explicit = right.0.power_links.contains(&left.0.position);
    // A beam uses the directional links observed on its previous update.
    // Already-materialized PowerModule.links are live edges, matching
    // BuildingComp.getPowerConnections (it walks `power.links` without
    // re-running PowerNode.linkValid / maxNodes). Re-validating capacity
    // here dropped reverse-only consumer→node lasers: the factory still
    // listed the node, the node was at maxNodes, the graph split, and the
    // 6 s BlockSnapshot wrote status=0 / progress=0 over the client's
    // prediction.
    if beam_node_spec(left.0.block).is_none()
        && beam_node_spec(right.0.block).is_none()
        && (left_explicit || right_explicit)
    {
        return true;
    }
    if beam_nodes_connected(world, &left.0, &right.0) {
        return true;
    }
    // Eligibility depends on the block definitions, even when disabled
    // buildings have no demand this tick. Direct links bypass proximity.
    let a = crate::game::content::block_stats(left.0.block);
    let b = crate::game::content::block_stats(right.0.block);
    if a.insulated || b.insulated || (a.power_consumer_only && b.power_consumer_only) {
        return false;
    }
    // Generic proximity edge after the output/conduction gate, including
    // power nodes (BuildingComp.getPowerConnections proximity loop).
    let adjacent = left.0.occupied.iter().any(|left_position| {
        right.0.occupied.iter().any(|right_position| {
            let lx = (*left_position >> 16) as i16 as i32;
            let ly = *left_position as i16 as i32;
            let rx = (*right_position >> 16) as i16 as i32;
            let ry = *right_position as i16 as i32;
            (lx - rx).abs() + (ly - ry).abs() == 1
        })
    });
    if adjacent {
        return true;
    }
    // No live radius edge for power nodes: their laser range is an autolink
    // placement aid, not a connection (PowerNode.getPotentialLinks excludes
    // adjacent buildings; the links loop covers distance).
    if economy_is_power_node(left.0.block) || economy_is_power_node(right.0.block) {
        return false;
    }
    let lx = (left.0.position >> 16) as i16 as f32 * 8.0;
    let ly = left.0.position as i16 as f32 * 8.0;
    let rx = (right.0.position >> 16) as i16 as f32 * 8.0;
    let ry = right.0.position as i16 as f32 * 8.0;
    let distance = (lx - rx).hypot(ly - ry);
    (left.1.node_range > 0.0 && distance <= left.1.node_range)
        || (right.1.node_range > 0.0 && distance <= right.1.node_range)
}
