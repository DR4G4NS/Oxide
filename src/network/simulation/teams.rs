//! Global rules for active teams run before individual controllers.
//! Keep the ordering intact when multiple providers can create core ships.
pub(crate) mod assignment;
mod growth;
use crate::{
    game::{content::item_stats, unit_types::core_block_unit_type},
    network::{
        buildings::construction::building_world_center,
        combat::rts,
        core_inventory::{core_item_capacity, ITEM_COUNT},
        economy::items_for_team_mut,
        outbound::FrameEmit,
        units::{reinforce, spawn_unit_world},
        wire::encode::encode_unit_spawn_frame,
        world::{team_core_snapshot, DynamicWorld, TeamCore},
    },
};

/// A unit or building is enough to make a team present, even before
/// it acquires a core. Player records alone do not qualify. The wave
/// team is present for the entire time that waves are enabled.
pub(super) fn sample(world: &DynamicWorld) -> u32 {
    let mut present = [false; 256];
    let mut add = |team: u8| present[usize::from(team)] = true;
    let count = crate::network::combat::enemy::sample_hostiles(world, &mut add);
    {
        let rules = world.wave_rules.read();
        if rules.waves_enabled {
            add(rules.wave_team);
        }
    }
    for core in world.cores.iter() {
        add(*core.key());
    }
    for b in world.tiles.iter() {
        if b.block > 0 {
            add(b.team);
        }
    }
    for b in world.base_buildings.iter() {
        if b.block > 0 {
            add(b.team);
        }
    }
    for p in world.players.iter() {
        if !p.dead {
            add(p.team);
        }
    }
    *world.strategy.present_teams.write() = Some(present);
    count
}

fn fill(world: &DynamicWorld, team: u8, all: bool) -> bool {
    let (burn, planet) = {
        let r = world.wave_rules.read();
        (r.core_incinerates, r.planet.clone())
    };
    // The rule asks for CoreBuild.getMaximumAccepted, which is deliberately
    // larger than storage capacity when excess deliveries are incinerated.
    let cap = if burn {
        i32::MAX / 2
    } else {
        core_item_capacity(world, team)
    };
    let mut items = items_for_team_mut(world, team);
    let mut dirty = items.len() < ITEM_COUNT;
    if dirty {
        items.resize(ITEM_COUNT, 0);
    }
    for (index, amount) in items.iter_mut().take(ITEM_COUNT).enumerate() {
        let visible = all
            || item_stats(index as i16).is_some_and(|s| match planet.as_str() {
                "serpulo" => s.serpulo,
                "erekir" => s.erekir,
                _ => s.sun,
            });
        if visible {
            dirty |= *amount != cap;
            *amount = cap;
        }
    }
    dirty
}

fn prebuild(world: &DynamicWorld, out: &dyn FrameEmit, team: u8, cores: &[TeamCore]) -> bool {
    let mut created = false;
    for core in cores {
        let Some(kind) = core_block_unit_type(core.block) else {
            continue;
        };
        let flag = f64::from(core.position);
        if world
            .enemies
            .iter()
            .any(|u| u.team == team && u.unit_type == kind && u.flag == flag)
        {
            continue;
        }
        let (x, y) = building_world_center(core.position, core.block);
        let mut additions = crate::network::combat::limits::Additions::new(world, team, kind);
        let Some(id) = spawn_unit_world(world, kind, team, x, y, 0.) else {
            continue;
        };
        additions.added(world, out, id);
        let unit = {
            let Some(mut u) = world.enemies.get_mut(&id) else {
                continue;
            };
            u.flag = flag;
            u.clone()
        };
        created = true;
        if let Ok(frame) = encode_unit_spawn_frame(world, &unit) {
            out.broadcast(frame);
        }
    }
    created
}

pub(crate) fn update(world: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    let mut teams = {
        let rules = world.wave_rules.read();
        if rules.editor {
            return false;
        }
        rules
            .team_rules
            .iter()
            .filter_map(|(&team, r)| {
                let design = rules.team_build_ai_enabled(team, rules.pvp);
                (design || r.rts_ai || r.fill_items || r.prebuild_ai)
                    .then(|| (team, r.clone(), design))
            })
            .collect::<Vec<_>>()
    };
    if teams.is_empty() {
        return false;
    }
    teams.sort_by_key(|v| v.0);
    let now = *world.game_state.simulation_time.read();
    let mut changed = false;
    for (team, rule, design) in teams {
        let cores = team_core_snapshot(world, team);
        if cores.is_empty() && !active_without_core(world, team) {
            continue;
        }
        if (rule.fill_items || design) && !cores.is_empty() {
            changed |= fill(world, team, design);
        }
        if design {
            let spawn = {
                let mut entries = world.strategy.bases.lock();
                let base = entries.entry(team).or_default();
                rule.ai_core_spawn
                    && crate::network::combat::aim::command::support::due(
                        &mut base.last_spawn,
                        now,
                        360.,
                    )
            };
            if spawn {
                changed |= reinforce(world, out, team, 2);
            }
            changed |= growth::update(world, team, &cores, rule.build_ai_tier, now);
        }
        if rule.rts_ai {
            changed |= rts::update_team(world, out, team, &rule, now);
        }
        if rule.prebuild_ai {
            changed |= prebuild(world, out, team, &cores);
        }
    }
    changed
}

pub(super) fn active_without_core(world: &DynamicWorld, team: u8) -> bool {
    let waves = {
        let rules = world.wave_rules.read();
        rules.waves_enabled && team == rules.wave_team
    };
    waves
        || world.tiles.iter().any(|b| b.team == team && b.block > 0)
        || world
            .base_buildings
            .iter()
            .any(|b| b.team == team && b.block > 0)
        || team == 6 && world.enemies.iter().any(|u| u.team == team)
}
