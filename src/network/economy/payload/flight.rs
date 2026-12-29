//! The payload component runs on AI and piloted units, regardless of the
//! current order. A carried building cannot transfer into its former tiles.
use super::edit_hold;
use crate::network::{
    combat::avatar,
    economy::{crafting, generators, power::carried},
    world::{CarriedPayload, DynamicWorld, EnemyUnit},
};

pub(crate) fn tick(w: &DynamicWorld, dt: f32) -> bool {
    let mut changed = false;
    for id in w.updating_unit_ids() {
        let carrier = w
            .enemies
            .get(&id)
            .filter(|u| !u.payloads.is_empty() && u.health > 0.)
            .map(|u| u.clone());
        if let Some(u) = carrier {
            changed |= apply(w, &u, dt);
        }
    }
    changed | pilots(w, dt)
}

pub(crate) fn pilots(w: &DynamicWorld, dt: f32) -> bool {
    let mut changed = false;
    let mut pilots: Vec<_> = w
        .players
        .iter()
        .filter(|p| !p.payloads.is_empty() && !p.dead)
        .map(|p| p.unit_id)
        .collect();
    pilots.sort_unstable();
    for id in pilots {
        if let Some(u) = avatar::body(w, id) {
            changed |= apply(w, &u, dt);
        }
    }
    changed
}

fn same(a: &CarriedPayload, b: &CarriedPayload) -> bool {
    match (a, b) {
        (CarriedPayload::Unit(u), CarriedPayload::Unit(v)) => {
            u.id == v.id && u.team == v.team && u.unit_type == v.unit_type
        }
        (CarriedPayload::Build(u), CarriedPayload::Build(v)) => {
            u.tile.identity() == v.tile.identity()
                && u.tile.block == v.tile.block
                && u.tile.team == v.tile.team
                && u.version == v.version
                && u.sync == v.sync
        }
        _ => false,
    }
}

pub(crate) fn apply(w: &DynamicWorld, u: &EnemyUnit, dt: f32) -> bool {
    let mut next = u.payloads.clone();
    if !step(w, u, &mut next, dt) {
        return false;
    }
    // Power and production can query world state. Revalidate after those
    // reads, then publish the changes to this hold and profile together.
    edit_hold(w, u, |live| {
        if live.len() != u.payloads.len() || !live.iter().zip(&u.payloads).all(|(a, b)| same(a, b))
        {
            return false;
        }
        *live = next;
        true
    })
}

fn step(w: &DynamicWorld, u: &EnemyUnit, hold: &mut Vec<CarriedPayload>, dt: f32) -> bool {
    // VelComp runs before PayloadComp and the controller turns afterward.
    // Sample that pose without applying movement twice or boarding early.
    let (x, y) =
        crate::network::units::collision::slide(w, u, u.velocity_x * dt, u.velocity_y * dt);
    advance_hold(w, hold, (x, y, u.rotation), dt)
}

/// The same PayloadComp follows a falling carrier. A wreck already has
/// its position after velocity integration and needs no extra slide.
pub(crate) fn advance_hold(
    w: &DynamicWorld,
    hold: &mut Vec<CarriedPayload>,
    (x, y, rotation): (f32, f32, f32),
    dt: f32,
) -> bool {
    let mut changed = carried::distribute(w, hold, dt);
    let update = w.wave_rules.read().unit_payload_update;
    hold.retain_mut(|payload| {
        match payload {
            CarriedPayload::Unit(p) => {
                changed |= (p.x, p.y, p.rotation) != (x, y, rotation);
                (p.x, p.y, p.rotation) = (x, y, rotation);
            }
            CarriedPayload::Build(b) if update => {
                let t = &mut b.tile;
                let before = t.modifiers;
                t.modifiers.update(dt);
                let Some(progress) = advance_build(w, t, dt, (x, y)) else {
                    changed = true;
                    return false;
                };
                if progress || before != t.modifiers {
                    b.sync.clear();
                    changed = true;
                }
            }
            _ => {}
        }
        true
    });
    changed
}

fn advance_build(
    w: &DynamicWorld,
    t: &mut crate::network::world::DynamicTile,
    dt: f32,
    center: (f32, f32),
) -> Option<bool> {
    use crate::game::{building::CarriedConsumption, content::block_stats};
    let stats = block_stats(t.block);
    if !stats.has_power && !crafting::handles(t.block) {
        crate::network::buildings::payload_production::observe_tank(w, t);
        return Some(false);
    }
    t.modifiers.carried.get_or_insert_default();
    let power_ready = carried::ready(w, t);
    let (eff, optional, progress) = if crafting::handles(t.block) {
        let (e, progress) = crafting::in_flight(w, t, dt);
        (e, e, progress)
    } else if matches!(t.block, 315 | 316) {
        let status = t.power_stored;
        let (changed, overheated) =
            crate::network::buildings::reactor::advance_module(w, t, dt, status);
        if overheated {
            return None;
        }
        let efficiency = generators::Run::get(t)?.efficiency;
        (efficiency, efficiency, changed)
    } else if generators::handles(t.block) {
        let (s, progress) = generators::in_flight(w, t, dt)?;
        (
            s.efficiency,
            if t.block == 323 {
                s.optional
            } else {
                s.efficiency
            },
            progress,
        )
    } else {
        let e = if !t.enabled || !power_ready {
            0.
        } else if stats.unbuffered_consumer {
            if carried::active(w, t) {
                t.power_stored
            } else {
                0.
            }
        } else {
            1.
        };
        let advanced = matches!(t.block, 404 | 405)
            && crate::network::buildings::payload_production::recycle_step(
                w, t, dt, e, center, None,
            );
        (e, e, advanced)
    };
    let efficiency = [eff, optional].map(|e| (e.clamp(0., 1.) * 255.) as u8);
    t.modifiers.carried = Some(CarriedConsumption {
        power_ready,
        efficiency,
    });
    Some(progress)
}
