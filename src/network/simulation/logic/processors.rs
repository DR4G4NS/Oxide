//! One update per processor in building order. No DashMap guard survives
//! execution of a program. It may read or write another processor, including
//! one that hashes to the same shard.
use crate::logic::{ExecutorState, LObject, LVar, WorldView};
use crate::network::{
    buildings::{
        config,
        construction::{dynamic_at, is_construct_block},
        processor,
    },
    economy::{building_time_scale, set_crafter_liquid, stored_liquid_amount},
    outbound::FrameEmit,
    world::DynamicWorld,
};
use std::sync::atomic::Ordering;

pub(crate) struct BuildingTurn {
    position: i32,
    block: i16,
    team: u8,
    generation: u64,
    hash: u64,
}

fn load(world: &DynamicWorld, tile: &BuildingTurn, strict: bool) -> ExecutorState {
    let Some((config, saved)) = world
        .tiles
        .get(&tile.position)
        .map(|t| (t.config.clone(), t.processor().cloned()))
    else {
        return ExecutorState::new(super::empty_logic_program(), Vec::new());
    };
    let raw = config::byte_array_payload(&config).unwrap_or(&config);
    let code = crate::logic::parse_logic_container(raw);
    let (compiled, diagnostics) = match &code {
        Some(code) => crate::logic::compile_for(
            &code.source,
            tile.block == 443,
            world.wave_rules.read().details.allow_logic_data,
            world.game_state.simulation_version,
        ),
        None => (None, vec!["invalid processor config".to_owned()]),
    };
    let rejected = code.is_none() || strict && !diagnostics.is_empty();
    if strict && rejected {
        tracing::error!(
            "strict mode: logic processor at ({},{}) rejected: {}",
            tile.position >> 16,
            tile.position as i16,
            diagnostics.join("; ")
        );
    }
    let mut state = ExecutorState::new(
        compiled.unwrap_or_else(super::empty_logic_program),
        Vec::new(),
    );
    state.strict = strict;
    state.rejected = rejected;
    state.config_hash = Some(tile.hash);
    state.generation = tile.generation;
    state.privileged = tile.block == 443;
    state.ipt_cap = processor::limit(tile.block) as u32;
    state.vars[state.program.counter_var].isobj = false;
    let (x, y) =
        crate::network::buildings::construction::building_world_center(tile.position, tile.block);
    for (name, value) in [("@thisx", x), ("@thisy", y)] {
        if let Some(index) = state.program.var_index(name) {
            state.vars[index] = LVar::new_num(name, f64::from(value / 8.));
        }
    }
    if let Some(code) = code {
        processor::links::set_targets(world, tile.position, &mut state, code);
    }
    if let Some(p) = saved {
        p.restore(&mut state);
    }
    state
}

fn update_links(world: &DynamicWorld, tile: &BuildingTurn, state: &mut ExecutorState) {
    state.links.clear();
    if state.link_targets.is_empty() {
        return;
    }
    let access = processor::links::LinkAccess::new(world, tile.position, tile.block, tile.team);
    for (name, pos) in &state.link_targets {
        let current = dynamic_at(world, *pos).filter(|other| access.valid(other));
        let index = state.vars.iter().position(|var| var.name == *name);
        let Some(target) = current else {
            if let Some(i) = index.filter(|&i| state.vars[i].constant && !name.starts_with('@')) {
                state.vars[i] = LVar::new_var(name);
            }
            continue;
        };
        if !state.links.contains(&target.position) {
            state.links.push(target.position);
        }
        if name.is_empty() || name.starts_with('@') {
            continue;
        }
        let var = LVar::new_obj(name, LObject::Building(target.position));
        if let Some(i) = index {
            state.vars[i] = var;
        } else {
            state.vars.push(var);
        }
    }
}

fn process(world: &DynamicWorld, tile: &BuildingTurn, out: &dyn FrameEmit, delta: f32) -> bool {
    let Some((_, mut state)) = world.logic_executors.remove(&tile.position) else {
        return false;
    };
    if state.rejected {
        world.logic_executors.insert(tile.position, state);
        return false;
    }
    update_links(world, tile, &mut state);
    let disabled = state.privileged && world.wave_rules.read().disable_world_processors;
    let scale = if state.privileged {
        1.
    } else {
        building_time_scale(world, tile.position)
    };
    let enabled = world.tiles.get(&tile.position).is_some_and(|t| t.enabled);
    let changed = enabled && !disabled;
    let mut last_efficiency = 0.;
    if changed {
        let efficiency = if tile.block == 434 {
            let Some(mut t) = world.tiles.get_mut(&tile.position) else {
                return false;
            };
            let amount = stored_liquid_amount(&t, 3);
            let demand = 0.08 * delta * scale;
            let taken = demand.min(amount);
            if taken > 0. {
                set_crafter_liquid(&mut t, 3, amount - taken);
            }
            taken / demand.max(f32::EPSILON)
        } else {
            1.
        };
        last_efficiency = efficiency;
        let view = WorldView {
            world,
            processor_pos: tile.position,
            out,
        };
        state.update_processor(
            &view,
            crate::game::logic_blocks::logic_stats(tile.block),
            delta,
            efficiency * scale,
        );
    }
    let keep = if let Some(mut active) = world.tiles.get_mut(&tile.position) {
        let keep = active.block == tile.block && active.generation == tile.generation;
        if keep {
            active.record_processor(&state);
            if let Some(crate::network::buildings::data::BuildingData::Processor(p)) =
                active.building_data.as_deref_mut()
            {
                p.efficiency = last_efficiency;
            }
        }
        keep
    } else {
        false
    };
    if keep {
        world.logic_executors.insert(tile.position, state);
    }
    changed
}

// Load every program before the first instruction can read or write a
// different processor. The actual execution belongs to the building turn.
fn prepare(world: &DynamicWorld) -> Vec<BuildingTurn> {
    let strict = world.game_state.strict_mode.load(Ordering::Relaxed);
    let tiles: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        // ConstructBuild clears @breaking in its own update. Processors
        // before that building can still see the most recent work turn.
        .filter(|t| {
            t.actively_breaking()
                || processor::budget(t.block) > 0 && !t.config.is_empty() && t.config != [0]
        })
        .map(|t| BuildingTurn {
            position: t.position,
            block: t.block,
            team: t.team,
            generation: t.generation,
            hash: processor::links::config_hash(&t.config),
        })
        .collect();
    for t in &tiles {
        if is_construct_block(t.block) {
            continue;
        }
        let cached = world.logic_executors.get(&t.position).is_some_and(|s| {
            s.config_hash == Some(t.hash)
                && s.generation == t.generation
                && s.strict == strict
                && s.privileged == (t.block == 443)
        });
        if !cached {
            let mut state = load(world, t, strict);
            if let Some((_, old)) = world.logic_executors.remove(&t.position) {
                if old.generation == t.generation && old.privileged == state.privileged {
                    state.bind_cursors = old.bind_cursors;
                }
            }
            if !state.rejected {
                update_links(world, t, &mut state);
            }
            world.logic_executors.insert(t.position, state);
        }
    }
    tiles
}

impl BuildingTurn {
    pub(crate) fn run(&self, world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
        if is_construct_block(self.block) {
            world
                .tiles
                .get_mut(&self.position)
                .is_some_and(|mut current| {
                    current.generation == self.generation && current.finish_site_update()
                })
        } else {
            process(world, self, out, delta)
        }
    }
}

pub(crate) fn building_turns(
    world: &DynamicWorld,
) -> std::collections::HashMap<(i32, u64), BuildingTurn> {
    prepare(world)
        .into_iter()
        .map(|t| ((t.position, t.generation), t))
        .collect()
}

/// Standalone logic stepping for tools that advance several ticks at once.
/// Live frames dispatch the same turns from the shared building group.
pub fn simulate_logic(world: &DynamicWorld, out: &dyn FrameEmit, delta_ticks: f32) -> bool {
    if !delta_ticks.is_finite() || delta_ticks <= 0. {
        return false;
    }
    let mut tiles = prepare(world);
    if tiles.is_empty() {
        return false;
    }
    tiles.sort_unstable_by_key(|t| (t.generation, t.position & 0xffff, t.position >> 16));
    let mut changed = false;
    let mut remaining = delta_ticks;
    while remaining > 0. {
        let delta = remaining.min(1.);
        for tile in &tiles {
            changed |= tile.run(world, out, delta);
        }
        remaining -= delta;
    }
    changed
}
