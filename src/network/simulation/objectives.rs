//! Authoritative MapObjectives pass. An objective may unlock a later
//! entry in this pass. Earlier entries are revisited on the next tick.
//! Release the rules lock before a completion script changes the world.
use crate::{
    logic::{ExecutorState, WorldView},
    network::{
        buildings::construction::{effective_block, effective_building_team},
        combat::avatar,
        economy::count_unit_type_with_payloads,
        outbound::FrameEmit,
        units::rules::objectives::{MapObjectiveKind, Objective, MAX_FLAGS},
        wire::calls::encode_complete_objective_frame,
        world::{team_core_snapshot, DynamicWorld},
    },
};
use std::sync::{atomic::Ordering, Arc};

/// Rules own the flag set. Mirror the names that fit legacy checkpoints
/// for readers which predate live Rules JSON.
fn mirror(w: &DynamicWorld, key: &str, enabled: bool) {
    if key.len() <= 64 {
        if enabled {
            w.logic_flags.insert(key.to_string(), 1.);
        } else {
            w.logic_flags.remove(key);
        }
    }
}
pub(crate) fn set_flag(w: &DynamicWorld, key: &str, enabled: bool) -> bool {
    let mut rules = w.wave_rules.write();
    let flags = &mut rules.objective_flags;
    let changed = if enabled {
        flags.len() < MAX_FLAGS && flags.insert(key.to_string())
    } else {
        flags.remove(key)
    };
    if changed {
        mirror(w, key, enabled);
    }
    changed
}

pub(crate) fn restore_flags(w: &DynamicWorld, legacy: &[(String, f64)]) {
    let mut rules = w.wave_rules.write();
    let flags = &mut rules.objective_flags;
    for (key, val) in legacy {
        if *val == 0. {
            flags.remove(key);
        } else if flags.len() < MAX_FLAGS {
            flags.insert(key.to_owned());
        }
    }
    w.logic_flags.clear();
    for key in flags.iter() {
        mirror(w, key, true);
    }
}

fn count_units(w: &DynamicWorld, team: u8, kind: i16) -> i32 {
    let mut count: usize = w
        .enemies
        .iter()
        .map(|u| count_unit_type_with_payloads(&u, team, kind))
        .sum();
    let players: Vec<_> = w.player_sessions.iter().map(|s| *s.key()).collect();
    for id in players {
        count +=
            usize::from(avatar::body(w, id).is_some_and(|u| u.team == team && u.unit_type == kind));
    }
    count as i32
}

fn update(
    w: &DynamicWorld,
    obj: &mut Objective,
    team: u8,
    wave_team: u8,
    scale: f32,
    delta: f32,
) -> bool {
    use MapObjectiveKind::*;
    match &obj.data.kind {
        Unknown => false,
        Unlocked(name) => w.game_state.extras.campaign.lock().has(name),
        CommandMode => true,
        WinWave(wave) => w.game_state.wave.load(Ordering::Relaxed) as i32 >= *wave,
        DestroyCores => team_core_snapshot(w, wave_team).is_empty(),
        Flag(name) => w.wave_rules.read().objective_flags.contains(name),
        Item { item, amount } => team_item_count(w, team, *item) >= *amount,
        CoreItem { item, amount } => {
            w.game_state
                .game_stats
                .read()
                .core_item_count
                .iter()
                .find(|(k, _)| k == item)
                .map_or(0, |(_, n)| *n as i32)
                >= *amount
        }
        BuildCount { block, count } => {
            w.game_state
                .game_stats
                .read()
                .placed_block_count
                .iter()
                .find(|(k, _)| k == block)
                .map_or(0, |(_, n)| *n as i32)
                >= *count
        }
        UnitCount { unit, count } => count_units(w, team, *unit) >= *count,
        DestroyUnits { count } => {
            w.game_state.game_stats.read().enemy_units_destroyed as i32 >= *count
        }
        Timer { duration } => {
            obj.progress += delta;
            obj.progress >= *duration * scale
        }
        DestroyBlocks {
            positions,
            team,
            block,
        } => positions.iter().all(|&pos| {
            pos < 0
                || (pos >> 16) >= w.width
                || (pos & 65535) >= w.height
                || effective_block(w, pos) != *block
                || effective_building_team(w, pos) != *team
        }),
    }
}

pub(crate) fn advance(w: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let count = {
        let rules = w.wave_rules.read();
        if rules.editor {
            return false;
        }
        rules.objectives.len()
    };
    let mut changed = false;
    for i in 0..count {
        let (mut obj, team, wave_team, scale) = {
            let r = w.wave_rules.read();
            let Some(obj) = r.objectives.get(i).filter(|o| o.ready(&r.objectives)) else {
                continue;
            };
            (
                obj.clone(),
                r.default_team,
                r.wave_team,
                r.objective_timer_multiplier,
            )
        };
        let old = obj.progress;
        let done = update(w, &mut obj, team, wave_team, scale, delta);
        if !done && old == obj.progress {
            continue;
        }
        {
            let mut rules = w.wave_rules.write();
            let Some(current) = rules.objectives.get(i) else {
                continue;
            };
            if !Arc::ptr_eq(&obj.data, &current.data) || current.complete || current.progress != old
            {
                continue;
            }
            let live = &mut Arc::make_mut(&mut rules.objectives)[i];
            live.progress = obj.progress;
            live.complete = done;
            changed = true;
            if !done {
                continue;
            }
            for flag in &obj.removed {
                rules.objective_flags.remove(flag);
                mirror(w, flag, false);
            }
            for flag in &obj.added {
                if rules.objective_flags.len() < MAX_FLAGS {
                    rules.objective_flags.insert(flag.clone());
                    mirror(w, flag, true);
                }
            }
        }
        if let Some(source) = &obj.code {
            ExecutorState::run_script(
                &WorldView {
                    world: w,
                    processor_pos: -1,
                    out,
                },
                source,
            );
        }
        if let Ok(frame) = encode_complete_objective_frame(i as i32) {
            out.broadcast(frame);
        }
    }
    changed
}

fn team_item_count(world: &DynamicWorld, team: u8, item: i16) -> i32 {
    let team = world.game_state.core_item_owner(team);
    if team == 1 {
        world
            .game_state
            .core_items
            .read()
            .get(item as usize)
            .copied()
            .unwrap_or(0)
    } else {
        world
            .game_state
            .team_items
            .get(&team)
            .and_then(|items| items.get(item as usize).copied())
            .unwrap_or(0)
    }
}
