//! One update per processor in building order. No DashMap guard survives
//! execution of a program. It may read or write another processor, including
//! one that hashes to the same shard.
use super::logic_config_hash;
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

struct BuildingTurn {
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
    state.config_hash = tile.hash;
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
        for (name, (x, y)) in code.names.into_iter().zip(code.links) {
            let Some(x) = ((tile.position >> 16) as i16).checked_add(x) else {
                continue;
            };
            let Some(y) = (tile.position as i16).checked_add(y) else {
                continue;
            };
            if (0..world.width).contains(&i32::from(x)) && (0..world.height).contains(&i32::from(y))
            {
                state
                    .link_targets
                    .push((name, (i32::from(x) << 16) | i32::from(y)));
            }
        }
    }
    if let Some(p) = saved {
        p.restore(&mut state);
    }
    state
}

fn update_links(world: &DynamicWorld, tile: &BuildingTurn, state: &mut ExecutorState) {
    if state.link_targets.is_empty() {
        return;
    }
    let access = processor::links::LinkAccess::new(world, tile.position, tile.block, tile.team);
    state.links.clear();
    for (name, pos) in &state.link_targets {
        let current = dynamic_at(world, *pos).filter(|other| access.valid(other));
        let index = state.vars.iter().position(|var| var.name == *name);
        let Some(target) = current else {
            if let Some(i) = index.filter(|&i| state.vars[i].constant && !name.starts_with('@')) {
                state.vars[i].objval = LObject::Null;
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

pub fn simulate_logic(world: &DynamicWorld, out: &dyn FrameEmit, delta_ticks: f32) -> bool {
    if !delta_ticks.is_finite() || delta_ticks <= 0. {
        return false;
    }
    let strict = world.game_state.strict_mode.load(Ordering::Relaxed);
    let mut tiles: Vec<_> = world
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
            hash: logic_config_hash(&t.config),
        })
        .collect();
    if tiles.is_empty() {
        return false;
    }
    tiles.sort_unstable_by_key(|t| (t.generation, t.position));
    for t in &tiles {
        if is_construct_block(t.block) {
            continue;
        }
        let cached = world.logic_executors.get(&t.position).is_some_and(|s| {
            s.config_hash == t.hash
                && s.generation == t.generation
                && s.strict == strict
                && s.privileged == (t.block == 443)
        });
        if !cached {
            let mut state = load(world, t, strict);
            if !state.rejected {
                update_links(world, t, &mut state);
            }
            world.logic_executors.insert(t.position, state);
        }
    }
    let mut changed = false;
    let mut remaining = delta_ticks;
    while remaining > 0. {
        let delta = remaining.min(1.);
        for tile in &tiles {
            if is_construct_block(tile.block) {
                changed |= world
                    .tiles
                    .get_mut(&tile.position)
                    .is_some_and(|mut current| {
                        current.generation == tile.generation && current.finish_site_update()
                    });
            } else {
                changed |= process(world, tile, out, delta);
            }
        }
        remaining -= delta;
    }
    changed
}
