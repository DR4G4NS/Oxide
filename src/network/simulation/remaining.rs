//! Remaining audit-register simulation: fog, weather, map objectives,
//! pending construction recovery and ground items.

use crate::game::content::{block_build_time, block_size};
use crate::network::outbound::FrameEmit;
#[cfg(test)]
use crate::network::units::rules::objectives::MapObjectiveKind;
use crate::network::world::{
    ControlledUnit, DynamicTile, DynamicWorld, PendingBuild, SessionPlayer,
};

pub(crate) fn simulate_remaining(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let mut changed = false;
    changed |= super::weather::advance(world, delta);
    changed |= crate::network::fog::update(world, delta);
    changed |= crate::network::buildings::landing::advance(world, out, delta, power);
    for id in world.game_state.extras.take_unit_kills() {
        crate::network::combat::kill_enemy(world, out, id);
        changed = true;
    }
    for frame in world.game_state.extras.take_calls() {
        out.broadcast(frame);
        changed = true;
    }
    changed |= tick_ground_items(world, delta);
    changed
}

fn tick_ground_items(world: &DynamicWorld, delta: f32) -> bool {
    let drops = std::mem::take(&mut *world.game_state.extras.ground_items.lock());
    if drops.is_empty() {
        return false;
    }
    let units: Vec<(i32, f32, f32, f32)> = world
        .enemies
        .iter()
        .map(|unit| {
            let reach = crate::network::combat::unit_hit_size(unit.unit_type) + 4.0;
            (*unit.key(), unit.x, unit.y, reach)
        })
        .collect();
    let players: Vec<(i32, f32, f32)> = world
        .player_sessions
        .iter()
        .map(|session| (*session.key(), session.x, session.y))
        .collect();
    let mut changed = false;
    let mut kept = Vec::with_capacity(drops.len());
    for mut drop in drops {
        drop.life -= delta;
        if drop.life <= 0.0 {
            changed = true;
            continue;
        }
        let mut best_unit: Option<(i32, f32)> = None;
        for &(id, x, y, reach) in &units {
            let dist = (x - drop.x).hypot(y - drop.y);
            if dist <= reach && best_unit.is_none_or(|(_, d)| dist < d) {
                best_unit = Some((id, dist));
            }
        }
        let mut best_player: Option<(i32, f32)> = None;
        for &(id, x, y) in &players {
            let dist = (x - drop.x).hypot(y - drop.y);
            if dist <= 16.0 && best_player.is_none_or(|(_, d)| dist < d) {
                best_player = Some((id, dist));
            }
        }
        let picked = match (best_unit, best_player) {
            (Some((uid, ud)), Some((pid, pd))) if pd <= ud => {
                player_take_item(world, pid, drop.item, drop.amount)
                    || unit_take_item(world, uid, drop.item, drop.amount)
            }
            (Some((uid, _)), _) => unit_take_item(world, uid, drop.item, drop.amount),
            (_, Some((pid, _))) => player_take_item(world, pid, drop.item, drop.amount),
            _ => false,
        };
        if picked {
            changed = true;
        } else {
            kept.push(drop);
        }
    }
    world
        .game_state
        .extras
        .ground_items
        .lock()
        .append(&mut kept);
    changed
}

fn unit_take_item(world: &DynamicWorld, id: i32, item: i16, amount: i32) -> bool {
    let Some(mut unit) = world.enemies.get_mut(&id) else {
        return false;
    };
    if let Some(entry) = unit.items.iter_mut().find(|(id, _)| *id == item) {
        entry.1 = entry.1.saturating_add(amount);
    } else {
        unit.items.push((item, amount));
    }
    true
}

fn player_take_item(world: &DynamicWorld, id: i32, item: i16, amount: i32) -> bool {
    let Some(mut session) = world.player_sessions.get_mut(&id) else {
        return false;
    };
    if session.carried_item >= 0 && session.carried_item != item {
        return false;
    }
    session.carried_item = item;
    session.carried_amount = session.carried_amount.saturating_add(amount);
    true
}

fn ghost_tile(position: i32, block: i16, team: u8) -> DynamicTile {
    serde_json::from_value(serde_json::json!({
        "position": position,
        "block": block,
        "team": team,
        "rotation": 0,
        "config": []
    }))
    .expect("DynamicTile serde defaults")
}

pub(crate) fn restore_pending_from_construct(world: &DynamicWorld) {
    let constructs: Vec<DynamicTile> = world
        .tiles
        .iter()
        .filter(|tile| (5..=20).contains(&tile.block))
        .map(|tile| tile.clone())
        .collect();
    for tile in constructs {
        if matches!(
            tile.building_data.as_deref(),
            Some(crate::network::buildings::data::BuildingData::Deconstruction)
        ) {
            continue;
        }
        // ConstructBuild.write: progress, previous.id, current.id.
        // DynamicTile: stored_item = previous, stored_amount = current.
        let current = i16::try_from(tile.stored_amount).unwrap_or(0);
        if !(1..447).contains(&current)
            || (5..=20).contains(&current)
            || crate::network::buildings::construct_block_id(current) != tile.block
            || !tile.production_progress.is_finite()
        {
            continue;
        }
        let cost_mult = world.wave_rules.read().build_cost_multiplier;
        let build_time =
            crate::network::buildings::construction::construction_ticks(current, cost_mult);
        let remaining = (1.0 - tile.production_progress.clamp(0.0, 1.0)) * build_time;
        world.pending_builds.insert(
            tile.position,
            PendingBuild {
                position: tile.position,
                block: current,
                previous_block: tile.stored_item.max(0),
                rotation: tile.rotation,
                config: tile.config.clone(),
                occupied: tile.occupied.clone(),
                team: tile.team,
                builder: synthetic_builder(),
                last_seen: std::time::Instant::now(),
                assist_progress: 0.0,
                remaining_ticks: remaining,
                activity: crate::network::world::BuildActivity::Idle,
                applied_assist: 0.0,
            },
        );
    }
}

pub(crate) fn inject_construct_tiles_from_pending(world: &DynamicWorld) {
    let pendings: Vec<_> = world
        .pending_builds
        .iter()
        .map(|pending| pending.value().clone())
        .collect();
    for pending in pendings {
        if world.tiles.contains_key(&pending.position) {
            continue;
        }
        let size = block_size(pending.block).max(1);
        let construct = 4i16 + i16::from(size).clamp(1, 16);
        let mut tile = ghost_tile(pending.position, construct, pending.team);
        tile.rotation = pending.rotation;
        tile.config = pending.config.clone();
        tile.occupied = pending.occupied.clone();
        tile.stored_item = pending.previous_block.max(0);
        tile.stored_amount = i32::from(pending.block);
        let cost_mult = world.wave_rules.read().build_cost_multiplier.max(0.0);
        let build_time = (block_build_time(pending.block) * cost_mult / 0.5).max(1.0);
        tile.production_progress = (1.0 - pending.remaining_ticks / build_time).clamp(0.0, 1.0);
        world.tiles.insert(pending.position, tile);
        for cell in &pending.occupied {
            world.tile_footprint.insert(*cell, pending.position);
        }
    }
}

fn synthetic_builder() -> SessionPlayer {
    SessionPlayer {
        id: -1,
        controlled_unit: ControlledUnit::Core,
        unit_id: -1,
        uuid: String::new(),
        name: String::new(),
        color: 0,
        last_snapshot: 0,
        x: 0.0,
        y: 0.0,
        mouse_x: 0.0,
        mouse_y: 0.0,
        rotation: 0.0,
        velocity_x: 0.0,
        velocity_y: 0.0,
        boosting: false,
        shooting: false,
        building: false,
        last_command: None,
        docked_type: None,
        active_plans: std::collections::HashSet::new(),
        mining_position: None,
        mining_progress: 0.0,
        mining_updated: std::time::Instant::now(),
        carried_item: -1,
        carried_amount: 0,
        preview_plan_group: -1,
        preview_plans: Vec::new(),
        weapon_aim: None,
        selection: Default::default(),
        admin: false,
        chat_rate: crate::network::wire::ChatRateLimiter::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hexagon_contains_center_and_rejects_corner() {
        assert!(crate::game::inside_regular_polygon(
            (0., 0.),
            100.,
            6,
            0.,
            (0.0, 0.)
        ));
        assert!(crate::game::inside_regular_polygon(
            (0., 0.),
            100.,
            6,
            0.,
            (50.0, 0.)
        ));
        assert!(!crate::game::inside_regular_polygon(
            (0., 0.),
            100.,
            6,
            0.,
            (200.0, 0.)
        ));
    }

    #[test]
    fn parse_map_objectives_reads_destroy_core_item_and_timer() {
        let parsed = crate::network::units::parse_wave_rules(
            r#"{"objectives":{"all":[
                {"type":"destroyCore"},
                {"type":"item","item":"copper","amount":50},
                {"type":"timer","duration":120}
            ]}}"#,
        );
        let parsed = parsed.objectives;
        assert_eq!(parsed.len(), 3);
        assert!(matches!(parsed[0].kind, MapObjectiveKind::DestroyCores));
        assert!(matches!(
            parsed[1].kind,
            MapObjectiveKind::Item {
                item: 0,
                amount: 50
            }
        ));
        assert!(matches!(
            parsed[2].kind,
            MapObjectiveKind::Timer { duration } if (duration - 120.0).abs() < f32::EPSILON
        ));
    }
}
