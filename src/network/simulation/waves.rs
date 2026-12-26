//! Enemy/wave status + attack passes.

use crate::network::{
    combat::{
        aim, attack_elimination_winner,
        enemy::{apply_enemy_support_abilities, hostile_unit_count, spawn_wave},
        kill_enemy,
    },
    economy::simulate_navanax_suppression,
    wire::bootstrap::emit_game_over_packet_with_winner,
    world::DynamicWorld,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

pub use crate::network::combat::abilities::energy::advance as simulate_aegires_energy_fields;

pub use crate::network::combat::mounts::defense::update as simulate_enemy_point_defense;

pub fn simulate_enemy_statuses(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let mut dead = Vec::new();
    let mut changed = false;
    for mut unit in world.enemies.iter_mut() {
        changed |=
            crate::network::units::tick_unit_statuses_with_floor(&mut unit, world, delta_ticks);
        if unit.health <= 0.0 {
            dead.push(unit.id);
        }
    }
    for id in dead {
        kill_enemy(world, out, id);
    }
    changed
}

/// P1-B2: official `StatusComp.update` for every live unit before movement
/// and weapons (`Groups.unit.update` precedes `Groups.bullet.collide`).
pub fn simulate_waves_and_enemies(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    if !world.game_state.is_active() || world.game_state.game_over.load(Ordering::Relaxed) {
        return (false, Vec::new(), Vec::new());
    }

    // ASTRA W01: flags, not GameMode, decide the clock and the spawn. Sandbox
    // still simulates units; `waveTimer` is the only auto-countdown gate.
    // Manual `waves` / AdminRequest set wavetime to 0 and must fire one wave
    // when `waves` is on, even with `waveTimer=false`.
    let (waves_enabled, wave_timer, wait_enemies, wave_spacing, win_wave, can_game_over) = {
        let rules = world.wave_rules.read();
        (
            rules.waves_enabled,
            rules.wave_timer,
            rules.wait_enemies,
            rules.wave_spacing,
            rules.win_wave,
            rules.can_game_over,
        )
    };
    let hostiles = hostile_unit_count(world);
    let wave = world.game_state.wave.load(Ordering::Relaxed);
    let freeze_clock = hostiles > 0 && (wait_enemies || (win_wave > 0 && wave >= win_wave as u32));
    let should_spawn = waves_enabled && {
        if wave_timer {
            if freeze_clock {
                false
            } else {
                let mut time = world.game_state.wave_time.write();
                *time = (*time - delta_ticks).max(0.0);
                *time <= 0.0
            }
        } else {
            *world.game_state.wave_time.read() <= 0.0
        }
    };
    if should_spawn {
        spawn_wave(world, out);
        *world.game_state.wave_time.write() = wave_spacing;
    }

    // ASTRA W06: wave-count victory is inside canGameOver, requires waves,
    // waits until WaveSpawner.isSpawning() (121 ticks) is false, and uses
    // isEnemy() counts — not every unit on waveTeam.
    let attack_mode = world.wave_rules.read().attack_mode;
    let spawning = (*world.game_state.simulation_time.read() as u32)
        < world
            .game_state
            .extras
            .spawner_until
            .load(Ordering::Relaxed);
    if can_game_over
        && waves_enabled
        && !attack_mode
        && win_wave > 0
        && wave >= win_wave as u32
        && hostile_unit_count(world) == 0
        && !spawning
    {
        world.game_state.game_over.store(true, Ordering::Relaxed);
        emit_game_over_packet_with_winner(world, out, world.wave_rules.read().default_team);
    }

    if attack_mode
        && can_game_over
        && *world.game_state.mode.read() != crate::state::game_state::GameMode::Sandbox
    {
        if let Some(winner) = attack_elimination_winner(world) {
            if !world.game_state.game_over.swap(true, Ordering::Relaxed) {
                emit_game_over_packet_with_winner(world, out, winner);
            }
        }
    }

    apply_enemy_support_abilities(world, out, delta_ticks);
    simulate_aegires_energy_fields(world, out, delta_ticks);
    simulate_navanax_suppression(world, delta_ticks);
    simulate_enemy_point_defense(world, out, delta_ticks);
    let mut exploded = Vec::new();
    let mut lanes = aim::command::wave::Lanes::new(world);
    // A beam may destroy another unit immediately. Re-read each body
    // when its turn arrives so an earlier kill is never undone by a stale copy.
    for id in world.active_unit_ids() {
        let Some(enemy) = world.enemies.get(&id).map(|u| u.clone()) else {
            continue;
        };
        if enemy.entity_class == 39 {
            continue;
        }
        if matches!(
            enemy.authority,
            crate::network::world::UnitAuthority::Player { .. }
                | crate::network::world::UnitAuthority::Logic { .. }
        ) {
            continue;
        }
        if crate::network::units::controller::unit_is_player_controlled(world, enemy.id) {
            continue;
        }
        // CommandAI units (any non-AI team, or an AI team with rtsAi) belong
        // on the allied path, not GroundAI (ASTRA E01).
        if crate::network::units::unit_uses_command_ai(Some(world), &enemy) {
            continue;
        }
        let id = enemy.id;
        if aim::command::wave::drive(world, out, &mut lanes, enemy, delta_ticks) {
            exploded.push(id);
        }
    }
    // A missile created by a weapon joins the tail of the current
    // entity group. Both immediate and delayed shots move in this tick.
    crate::network::combat::unit_combat::simulate_missile_units(world, out, delta_ticks);
    for id in exploded {
        kill_enemy(world, out, id);
    }
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    // Hits dispatch their own health and destruction frames.
    (true, Vec::new(), Vec::new())
}

pub(crate) fn squad_target_assignments(world: &DynamicWorld) -> HashMap<i32, (i32, f32, f32)> {
    let wave_team = world.wave_rules.read().wave_team;
    // Members snapshot: id, unit_type, flag, x, y.
    let members: Vec<(i32, i16, f64, f32, f32)> = world
        .enemies
        .iter()
        .filter(|enemy| enemy.team == wave_team)
        .map(|enemy| (*enemy.key(), enemy.unit_type, enemy.flag, enemy.x, enemy.y))
        .collect();

    /// Block ids of every vanilla core (shard/foundation/nucleus/bastion/
    /// citadel/acropolis). RtsAI weights a core at -999999 so any squad
    /// defends/rushes an exposed core first.
    const CORE_BLOCKS: std::ops::RangeInclusive<i16> = 339..=344;

    // Buildings owned by each side: team-1 (players) are attack candidates,
    // wave-team ones feed the defend branch, exactly like RtsAI's indexer
    // getEnemy/getOwn split.
    struct Building {
        position: i32,
        block: i16,
        x: f32,
        y: f32,
        damaged: bool,
    }
    let mut player_buildings: Vec<Building> = Vec::new();
    let mut own_damaged: Vec<(i32, f32, f32)> = Vec::new();
    for tile in world.tiles.iter() {
        if tile.block == 0 || (tile.team != 1 && tile.team != wave_team) {
            continue;
        }
        let bx = (tile.position >> 16) as i16 as f32 * 8.0;
        let by = tile.position as i16 as f32 * 8.0;
        let damaged = tile.health < crate::game::content::block_health(tile.block);
        if tile.team == wave_team {
            if damaged {
                own_damaged.push((tile.position, bx, by));
            }
        } else {
            player_buildings.push(Building {
                position: tile.position,
                block: tile.block,
                x: bx,
                y: by,
                damaged,
            });
        }
    }
    for building in &world.base_buildings {
        if building.team != 1 && building.team != wave_team {
            continue;
        }
        let bx = (building.position >> 16) as i16 as f32 * 8.0;
        let by = building.position as i16 as f32 * 8.0;
        let damaged = building.health < crate::game::content::block_health(building.block);
        if building.team == wave_team {
            if damaged {
                own_damaged.push((building.position, bx, by));
            }
        } else {
            player_buildings.push(Building {
                position: building.position,
                block: building.block,
                x: bx,
                y: by,
                damaged,
            });
        }
    }

    let mut assignments = HashMap::new();
    let mut assigned: HashSet<i32> = HashSet::new();
    // Buildings already handed to an earlier squad (RtsAI.assignedTargets):
    // later squads pick different objectives instead of stacking.
    let mut claimed: HashSet<i32> = HashSet::new();
    let (min_squad, max_squad, min_weight) = {
        let rules = world.wave_rules.read();
        let rule = rules.team_rule(wave_team);
        (
            rule.rts_min_squad.max(2) as usize,
            rule.rts_max_squad.max(1) as usize,
            rule.rts_min_weight,
        )
    };

    for &(seed_id, _, seed_flag, ..) in &members {
        if assigned.contains(&seed_id) {
            continue;
        }
        // Flood fill exactly like assignSquads: each popped unit queries a
        // SQUARE of side rad = squadRadius + its own hitSize*1.5 centered on
        // itself; membership requires the seed's flag parity, NOT same type.
        let mut group: Vec<(i32, f32, f32)> = Vec::new();
        let mut queue = vec![seed_id];
        assigned.insert(seed_id);
        while let Some(id) = queue.pop() {
            let Some(&(_, utype, _, x, y)) = members.iter().find(|m| m.0 == id) else {
                continue;
            };
            group.push((id, x, y));
            let half =
                (60.0 + crate::network::combat::unit_combat::unit_hit_size(utype) * 1.5) / 2.0;
            for &(other_id, _, other_flag, other_x, other_y) in &members {
                if assigned.contains(&other_id)
                    || (other_flag == 0.0) != (seed_flag == 0.0)
                    || (other_x - x).abs() > half
                    || (other_y - y).abs() > half
                {
                    continue;
                }
                assigned.insert(other_id);
                queue.push(other_id);
            }
        }

        let count = group.len();
        if count < 2 {
            continue;
        }
        let centroid_x = group.iter().map(|(_, x, _)| x).sum::<f32>() / count as f32;
        let centroid_y = group.iter().map(|&(_, _, y)| y).sum::<f32>() / count as f32;
        let weight: f32 = group
            .iter()
            .map(|(id, _, _)| {
                let unit_type = members
                    .iter()
                    .find(|member| member.0 == *id)
                    .map(|member| member.1)
                    .unwrap_or(0);
                crate::network::units::enemy_spec(unit_type)
                    .map(|spec| spec.health)
                    .unwrap_or(0.0)
            })
            .sum();

        // handleSquad defend branch: only OWN recently damaged buildings pull
        // a squad back; cores always qualify, anything else needs rtsMinSquad
        // units or proximity. Without own damage, squads run the attack path.
        // Only buildings damaged inside the rolling BuildDamageEvent window
        // pull a squad back (damagedSet drains every assignSquads pass).
        let defend = own_damaged
            .iter()
            .filter(|(position, _, _)| {
                crate::network::combat::enemy::recently_damaged(world, *position)
            })
            .copied()
            .min_by_key(|&(position, bx, by)| {
                (
                    if CORE_BLOCKS.contains(&((position >> 16) as i16)) {
                        -999_999i64
                    } else {
                        ((bx - centroid_x).hypot(by - centroid_y)) as i64
                    },
                    position,
                )
            });
        let target: Option<(i32, f32, f32)> = match defend {
            Some((position, bx, by)) => Some((position, bx, by)),
            None => {
                // findTarget attack path: needs rtsMinSquad; rtsMinWeight
                // blocks under-strength squads unless they already hit
                // rtsMaxSquad (RtsAI.java handleSquad).
                if count < min_squad || (weight < min_weight && count < max_squad) {
                    None
                } else {
                    let mut candidates: Vec<&Building> = player_buildings
                        .iter()
                        .filter(|b| !claimed.contains(&b.position))
                        .collect();
                    // Core rush beats everything else.
                    let core_first = candidates.iter().any(|b| CORE_BLOCKS.contains(&b.block));
                    if core_first {
                        candidates.retain(|b| CORE_BLOCKS.contains(&b.block));
                    }
                    match candidates.into_iter().min_by(|l, r| {
                        let ld = (l.x - centroid_x).hypot(l.y - centroid_y);
                        let rd = (r.x - centroid_x).hypot(r.y - centroid_y);
                        ld.total_cmp(&rd).then_with(|| l.position.cmp(&r.position))
                    }) {
                        Some(best) => {
                            claimed.insert(best.position);
                            Some((best.position, best.x, best.y))
                        }
                        None => None,
                    }
                }
            }
        };
        if let Some((position, bx, by)) = target {
            for (id, _, _) in group {
                assignments.insert(id, (position, bx, by));
            }
        }
    }
    assignments
}
