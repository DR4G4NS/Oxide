//! A launcher's identity outlasts its presence in the unit group or grid.
//! Preserve its last aim on its own missiles, without retaining the launcher.
use super::projectiles::current_unit_weapon_aim;
use crate::network::{
    economy::payload::EMPTY_TILE,
    world::{next_building_generation, DynamicTile, DynamicWorld, EnemyUnit, MissileIntent},
};

pub(super) fn intent(w: &DynamicWorld, m: &EnemyUnit) -> Option<MissileIntent> {
    if let Some(intent) = m.missile_intent {
        return Some(intent);
    }
    let aim = if let Some(id) = m.missile_shooter {
        let u = w.enemies.get(&id).filter(|u| u.health > 0.)?.clone();
        current_unit_weapon_aim(w, &u)?
    } else {
        let p = m.missile_source_position?;
        let current = w.tiles.get(&p).is_some_and(|t| {
            t.block != 0 && t.health > 0. && Some(t.generation) == m.missile_source_generation
        }) || (m.missile_source_generation == Some(u64::MAX)
            && w.base_buildings.get(&p).is_some_and(|b| b.health > 0.));
        if !current {
            return None;
        }
        *w.weapon_aims.get(&(true, p))?
    };
    Some(MissileIntent { aim, alive: true })
}

fn launcher(kind: i16) -> bool {
    matches!(kind, 45 | 52 | 54) // Anthicus, Quell, Disrupt
}

fn suspend(w: &DynamicWorld, id: i32, to: i32, intent: MissileIntent) {
    for mut m in w.enemies.iter_mut() {
        if m.missile_shooter == Some(id) && m.missile_intent.is_none() {
            m.missile_shooter = Some(to);
            m.missile_intent = Some(intent);
        }
    }
}

pub(super) fn removed(w: &DynamicWorld, u: &EnemyUnit) {
    if launcher(u.unit_type) {
        if let Some(aim) = current_unit_weapon_aim(w, u) {
            suspend(w, u.id, u.id, MissileIntent { aim, alive: false });
        }
    }
}

pub(crate) fn carried(
    w: &DynamicWorld,
    kind: i16,
    id: i32,
    to: i32,
    player: Option<&crate::network::world::SessionPlayer>,
) {
    if launcher(kind) {
        let aim = super::aim::focus(w, id, player);
        suspend(w, id, to, MissileIntent { aim, alive: true });
    }
}

pub(crate) fn released(w: &DynamicWorld, old: i32, u: &EnemyUnit) {
    if !launcher(u.unit_type) {
        return;
    }
    for mut m in w.enemies.iter_mut() {
        if m.missile_shooter == Some(old) && m.missile_intent.is_some_and(|i| i.alive) {
            m.missile_shooter = Some(u.id);
            m.missile_intent = None;
        }
    }
}

pub(crate) fn retire(w: &DynamicWorld, tile: &DynamicTile, alive: bool) {
    // Only Scathe can launch a TimedKillUnit from a building.
    if tile.block != 374 {
        return;
    }
    let Some(aim) = w.weapon_aims.get(&(true, tile.position)).map(|p| *p) else {
        return;
    };
    for mut m in w.enemies.iter_mut() {
        if m.missile_source_position == Some(tile.position)
            && m.missile_source_generation == Some(tile.generation)
            && m.missile_intent.is_none()
        {
            m.missile_intent = Some(MissileIntent { aim, alive });
        }
    }
}

/// A Scathe in a payload has no entry in the world tile map. Its missile
/// holds the last aim directly, including across a save or a split.
pub(super) fn mounted(w: &DynamicWorld, t: &mut DynamicTile, id: i32, aim: (f32, f32)) {
    if t.position != EMPTY_TILE {
        return;
    }
    if t.generation == 0 {
        t.generation = next_building_generation();
    }
    if let Some(mut m) = w.enemies.get_mut(&id) {
        m.missile_source_generation = Some(t.generation);
        m.missile_intent = Some(MissileIntent { aim, alive: true });
    }
}

pub(super) fn aim(w: &DynamicWorld, t: &DynamicTile, previous: (f32, f32), point: (f32, f32)) {
    if t.position != EMPTY_TILE {
        w.weapon_aims.insert((true, t.position), point);
    } else if t.block == 374 && t.generation != 0 && point != previous {
        for mut m in w.enemies.iter_mut() {
            if m.missile_source_position == Some(EMPTY_TILE)
                && m.missile_source_generation == Some(t.generation)
            {
                m.missile_intent = Some(MissileIntent {
                    aim: point,
                    alive: true,
                });
            }
        }
    }
}

pub(super) fn move_launcher(w: &DynamicWorld, t: &DynamicTile, old: u64, from: i32, to: i32) {
    // Pickup has already frozen the last aim. On release the turret can
    // move again and uses its new world address from this point forward.
    let mut released = None;
    for mut m in w.enemies.iter_mut() {
        if m.missile_source_position == Some(from)
            && m.missile_source_generation == Some(old)
            && m.missile_intent.is_some_and(|i| i.alive)
        {
            m.missile_source_position = Some(to);
            m.missile_source_generation = Some(t.generation);
            if to != EMPTY_TILE {
                released = m.missile_intent.take();
            }
        }
    }
    if let Some(i) = released {
        w.weapon_aims.insert((true, to), i.aim);
    }
}
