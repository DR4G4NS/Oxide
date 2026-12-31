//! Command batches are keyed by the issuing player, independently from
//! the team that authorizes the action. Offsets belong to the controller,
//! the shared target is still the one sent in command and save data.
use super::{
    nearby::{self, Entry},
    steering::scale,
    unit_command_ai_reachable, unit_is_grounded,
};
use crate::{
    game::unit_types::unit_stats,
    network::{
        buildings::construction::dynamic_at,
        combat::{
            enemy::{base_building_at, control_costs, navigation_index},
            unit_collision_layer, unit_hit_size, world_to_tile, NavigationClass,
        },
        world::{DynamicWorld, UnitOrderTarget},
    },
    state::game_state::{CommandBatch, FormationSlot},
};

type Point = (f32, f32);
type Member = Entry<(i32, i16)>;

/// All three order RPCs and the final multi-packet formation require
/// command authority. Recheck it when a batch closes, since another
/// player may have taken control or an aircraft may have landed.
fn actor(world: &DynamicWorld, team: u8, id: i32) -> Option<(usize, Member)> {
    let read = |unit: &crate::network::world::EnemyUnit| {
        (unit.team == team && unit_command_ai_reachable(world, unit)).then(|| {
            (
                unit_collision_layer(unit) as usize,
                Member {
                    x: unit.x,
                    y: unit.y,
                    size: unit_hit_size(unit.unit_type),
                    value: (id, unit.unit_type),
                },
            )
        })
    };
    if let Some(unit) = world.enemies.get(&id) {
        return read(&unit);
    }
    // A native read resets the transient death flag. The controller
    // can still receive orders while the aircraft is descending.
    world.descending_controller(id).as_ref().and_then(read)
}

pub(crate) fn command_type(world: &DynamicWorld, team: u8, id: i32) -> Option<i16> {
    let (_, unit) = actor(world, team, id)?;
    Some(unit.value.1)
}

#[derive(Clone, Copy)]
pub(crate) enum Eligible {
    Ground,
    Air,
    Position,
}

impl Eligible {
    pub(crate) fn allows(self, kind: i16) -> bool {
        unit_stats(kind).is_some_and(|s| match self {
            Self::Ground => s.target_ground,
            Self::Air => s.target_air,
            Self::Position => false,
        })
    }
}

pub(crate) fn eligible_target(
    world: &DynamicWorld,
    team: u8,
    target: &UnitOrderTarget,
) -> Eligible {
    match target.kind {
        1 => {
            let owner = dynamic_at(world, target.id)
                .map(|b| b.team)
                .or_else(|| base_building_at(world, target.id).map(|b| b.team));
            if owner.is_some_and(|owner| owner != team) {
                return Eligible::Ground;
            }
        }
        2 => {
            if let Some(u) =
                super::unit_orders::order_target_unit(world, target.id).filter(|u| u.team != team)
            {
                if unit_is_grounded(u.elevation) {
                    return Eligible::Ground;
                }
                if u.elevation >= 0.09 {
                    return Eligible::Air;
                }
            }
        }
        _ => {}
    }
    Eligible::Position
}

pub(crate) fn disconnected(world: &DynamicWorld, id: i32) {
    world
        .game_state
        .extras
        .command_batches
        .lock()
        .retain(|key, _| key.0 != id);
}

pub(crate) fn resume(world: &DynamicWorld, key: (i32, u8), target: Point) -> CommandBatch {
    world
        .game_state
        .extras
        .command_batches
        .lock()
        .remove(&key)
        .filter(|b| b.target == target)
        .unwrap_or_else(|| CommandBatch {
            target,
            ..Default::default()
        })
}

/// Resolve intersections with the unit positions seen at the beginning
/// of the query, then distribute each correction by relative hit size.
fn separate(world: &DynamicWorld, slots: &mut [Member]) {
    let index = nearby::Index::formation(world, slots);
    let mut touching = Vec::new();
    for i in 0..slots.len() {
        let a = slots[i];
        touching.clear();
        index.intersect(slots, &a, &mut touching);
        for &j in &touching {
            if i == j {
                continue;
            }
            let b = slots[j];
            let (dx, dy) = (a.x - b.x, a.y - b.y);
            let d = (dx * dx + dy * dy).sqrt();
            let overlap = (a.size / 2. + b.size / 2.) * 1.2 - d;
            if overlap > 0. {
                let (x, y) = scale((dx, dy), overlap);
                let mass = a.size + b.size;
                let (wa, wb) = (b.size / mass, a.size / mass);
                slots[i].x += x * wa;
                slots[i].y += y * wa;
                slots[j].x -= x * wb;
                slots[j].y -= y * wb;
            }
        }
    }
}

fn arrange(world: &DynamicWorld, group: &mut [Member]) {
    use std::f32::consts::PI;
    let n = group.len() as f32;
    let cx = group.iter().map(|a| a.x).sum::<f32>() / n;
    let cy = group.iter().map(|a| a.y).sum::<f32>() / n;
    for slot in &mut *group {
        slot.x -= cx;
        slot.y -= cy;
    }
    let mut passes = (1 + (f64::from(n).powf(0.65) / 10.) as u32).min(6);
    for round in 1..=20 {
        let mut radius = 1f32;
        let mut area = 0.;
        for slot in &mut *group {
            slot.x *= 0.7;
            slot.y *= 0.7;
            let r = slot.size * 0.6;
            area += PI * r * r;
            radius = radius.max((slot.x * slot.x + slot.y * slot.y).sqrt() + r);
        }
        let coverage = area / (PI * radius * radius);
        if round == 20 || coverage > 0.7 {
            break;
        }
        if coverage > 0.5 {
            separate(world, group);
            passes -= 1;
            if passes == 0 {
                return;
            }
        }
    }
    for _ in 0..passes {
        separate(world, group);
    }
}

/// The formation ray uses cardinal steps even along diagonals. Stop
/// twelve pixels short of the first tile with elevated traversal cost.
fn clipped(
    world: &DynamicWorld,
    team: u8,
    class: NavigationClass,
    goal: Point,
    slot: FormationSlot,
) -> Point {
    if slot.airborne {
        return slot.offset;
    }
    let costs = control_costs(world, class, team);
    let (mut x, mut y) = (world_to_tile(goal.0), world_to_tile(goal.1));
    let (tx, ty) = (
        world_to_tile(goal.0 + slot.original.0),
        world_to_tile(goal.1 + slot.original.1),
    );
    let (dx, dy) = (
        (i64::from(tx) - i64::from(x)).abs(),
        (i64::from(ty) - i64::from(y)).abs(),
    );
    let mut bias = dx - dy;
    while let Some(i) = navigation_index(world, x, y) {
        if costs.terrain[i] >= 2 {
            if x == 0 && y == 0 {
                break;
            }
            let p = (x as f32 * 8. - goal.0, y as f32 * 8. - goal.1);
            let distance = (p.0 * p.0 + p.1 * p.1).sqrt();
            return scale(p, (distance - 12.).max(0.));
        }
        if x == tx && y == ty {
            break;
        }
        if 4 * bias > dx - dy {
            bias -= dy;
            x += if x < tx { 1 } else { -1 };
        } else {
            bias += dx;
            y += if y < ty { 1 } else { -1 };
        }
    }
    slot.offset
}

pub(crate) fn assign(world: &DynamicWorld, team: u8, batch: CommandBatch) {
    let mut layers: [Vec<Member>; 4] = Default::default();
    for id in batch.members {
        if world
            .unit_orders
            .get(&id)
            .is_none_or(|o| !o.queue.is_empty())
        {
            continue;
        }
        if let Some((layer, member)) = actor(world, team, id) {
            layers[layer].push(member);
        }
    }
    for (layer, mut group) in layers
        .into_iter()
        .enumerate()
        .filter(|(_, g)| !g.is_empty())
    {
        arrange(world, &mut group);
        for p in group {
            let (id, kind) = p.value;
            let original = (p.x, p.y);
            let mut slot = FormationSlot {
                original,
                offset: original,
                airborne: layer == 2,
            };
            slot.offset = clipped(
                world,
                team,
                NavigationClass::for_control(kind),
                batch.target,
                slot,
            );
            world.game_state.extras.formation_slots.insert(id, slot);
        }
    }
}

pub(crate) fn destination(world: &DynamicWorld, id: i32, p: Point) -> Point {
    world
        .game_state
        .extras
        .formation_slots
        .get(&id)
        .map_or(p, |slot| (p.0 + slot.offset.0, p.1 + slot.offset.1))
}

pub(crate) fn retarget(world: &DynamicWorld, id: i32, target: Point) {
    let slots = &world.game_state.extras.formation_slots;
    let Some(slot) = slots.get(&id).map(|s| *s) else {
        return;
    };
    let Some((kind, team)) = world.enemies.get(&id).map(|u| (u.unit_type, u.team)) else {
        return;
    };
    let next = clipped(
        world,
        team,
        NavigationClass::for_control(kind),
        target,
        slot,
    );
    if let Some(mut s) = slots.get_mut(&id) {
        s.offset = next;
    }
}
