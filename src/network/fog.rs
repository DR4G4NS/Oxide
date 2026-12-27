//! Vision comes from the real units, cores and buildings on the map.
//! Never hold a map reference while updating the team bitmaps.
use crate::{
    game::{
        fog::{self, Disc, Sources},
        turrets::{ammunition, turret},
    },
    network::{
        buildings::{data::BuildingData, turret as store},
        units::WaveRules,
        world::{ControlledUnit, DynamicTile, DynamicWorld, EnemyUnit},
    },
};
use std::collections::HashSet;

pub(crate) fn applies(world: &DynamicWorld, r: &WaveRules, team: u8) -> bool {
    r.fog && !r.team_is_ai(team, *world.game_state.mode.read(), r.pvp)
}

fn range_change(t: &DynamicTile, cheat: bool) -> f32 {
    let Some(stats) = turret(t.block) else {
        return 0.;
    };
    let ammo = if stats.item_turret() {
        let mut snapshot = t.clone();
        if !store::select(&mut snapshot, stats) && !cheat {
            return 0.;
        }
        store::item_ammo(t.block, snapshot.stored_item)
    } else if stats.liquid_turret() {
        store::ready_liquid(
            t,
            stats,
            t.turret.as_ref().is_some_and(|u| u.control.active),
        )
    } else {
        ammunition(t.block).first()
    };
    ammo.map_or(0., |a| a.range_change)
}

pub(crate) fn radius(block: i16, tile: Option<&DynamicTile>, cheat: bool) -> Option<i32> {
    let spec = fog::block(block);
    if spec.radius <= 0. {
        return None;
    }
    let r = if spec.discovery_time > 0. {
        tile.map_or(0., |t| {
            let power = match t.building_data.as_deref() {
                Some(BuildingData::Radar { power, .. }) => *power,
                _ => 1.,
            };
            spec.radius * t.production_progress.clamp(0., 1.) * power.clamp(0., 1.)
        })
    } else if spec.multiplier != 0. {
        let extra = tile.map_or(0., |t| range_change(t, cheat));
        (spec.range + extra) / 8. * spec.multiplier
    } else {
        spec.radius
    };
    Some(r.round() as i32)
}

fn structure(sources: &mut Sources, pos: i32, team: u8, radius: Option<i32>) {
    if let Some(radius) = radius {
        sources.entry(team).or_default().insert(Disc {
            x: pos >> 16,
            y: i32::from(pos as i16),
            radius,
        });
    }
}

fn scout(sources: &mut Sources, team: u8, kind: i16, x: f32, y: f32) {
    let radius = fog::unit(kind);
    let team = sources.entry(team).or_default();
    if radius > 0 && x.is_finite() && y.is_finite() {
        team.insert(Disc {
            x: (x / 8. + 0.5).floor() as i16 as i32,
            y: (y / 8. + 0.5).floor() as i16 as i32,
            radius,
        });
    }
}

fn sources(world: &DynamicWorld, r: &WaveRules) -> Sources {
    let mut result = Sources::new();
    let mut occupied = HashSet::new();
    for t in world.tiles.iter() {
        occupied.insert(t.position);
        if t.block != 0 {
            structure(
                &mut result,
                t.position,
                t.team,
                radius(t.block, Some(&t), r.team_rule(t.team).cheat),
            );
        }
    }
    for b in world.base_buildings.iter() {
        if !occupied.contains(&b.position) && b.health > 0. {
            structure(
                &mut result,
                b.position,
                b.team,
                radius(b.block, None, false),
            );
        }
    }
    let mut cores = HashSet::new();
    for entry in world.team_core_lists.iter() {
        let team = *entry.key();
        cores.insert(team);
        for b in entry.value().iter().filter(|b| b.health > 0.) {
            structure(&mut result, b.position, team, radius(b.block, None, false));
        }
    }
    for entry in world.cores.iter() {
        if !cores.contains(entry.key()) && entry.health > 0. {
            structure(
                &mut result,
                entry.position,
                *entry.key(),
                radius(entry.block, None, false),
            );
        }
    }
    for u in world.enemies.iter().filter(|u| u.health > 0.) {
        scout(&mut result, u.team, u.unit_type, u.x, u.y);
    }
    let sessions: Vec<_> = world.player_sessions.iter().map(|s| s.clone()).collect();
    let mut humans = HashSet::new();
    for p in sessions {
        let team = crate::network::wire::auth::player_team(world, &p);
        humans.insert(team);
        result.entry(team).or_default();
        if p.controlled_unit == ControlledUnit::Core {
            if let Some(body) = crate::network::combat::avatar::body(world, p.unit_id) {
                scout(
                    &mut result,
                    team,
                    p.docked_type.unwrap_or(body.unit_type),
                    body.x,
                    body.y,
                );
            }
        }
    }
    let mode = *world.game_state.mode.read();
    result.retain(|team, _| humans.contains(team) || !r.team_is_ai(*team, mode, r.pvp));
    result
}

/// Only static exploration survives a reload. Live coverage must be
/// derived from the current positions of the restored sources.
pub(crate) fn capture(world: &DynamicWorld, rules: &WaveRules) -> std::io::Result<Option<Vec<u8>>> {
    if rules.fog && rules.static_fog {
        let fog = world.strategy.fog.read();
        if fog.initialized() {
            return fog.encode().map(Some);
        }
    }
    Ok(None)
}

pub(crate) fn update(world: &DynamicWorld, delta: f32) -> bool {
    let rules = {
        let r = world.wave_rules.read();
        if !r.fog {
            return false;
        }
        r.clone()
    };
    let now = sources(world, &rules);
    world
        .strategy
        .fog
        .write()
        .update(world.width, world.height, now, rules.static_fog, delta)
}

pub(crate) fn visible(world: &DynamicWorld, team: u8, u: &EnemyUnit) -> bool {
    if u.team == team {
        return true;
    }
    world.strategy.fog.read().sees_unit(
        team,
        u.x,
        u.y,
        crate::game::content::unit_movement(u.unit_type).hit_size,
    )
}

/// An explored building can be targeted outside current vision. Large
/// footprints are discovered from the center or any of the four corners.
pub(crate) fn discovered(world: &DynamicWorld, team: u8, pos: i32, size: u8) -> bool {
    let rules = world.wave_rules.read();
    if rules.limit_map_area
        && crate::network::buildings::construction::sites::dark(world, &rules, pos)
    {
        return false;
    }
    if !rules.static_fog || !applies(world, &rules, team) {
        return true;
    }
    drop(rules);
    let fog = world.strategy.fog.read();
    let (x, y) = (pos >> 16, i32::from(pos as i16));
    let half = i32::from(size) / 2;
    fog.discovered(team, x, y)
        || size > 2
            && [-half, half].into_iter().any(|dx| {
                [-half, half]
                    .into_iter()
                    .any(|dy| fog.discovered(team, x + dx, y + dy))
            })
}
