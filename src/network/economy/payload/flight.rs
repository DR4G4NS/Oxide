//! The payload component runs on AI and piloted units, regardless of the
//! current order. A carried building cannot transfer into its former tiles.
use super::edit_hold;
use crate::network::{
    combat::avatar,
    economy::factories::production::airborne::Pending,
    economy::{crafting, drilling, generators, is_pump, power::carried, pumps, separation},
    outbound::FrameEmit,
    world::{CarriedBuildPayload, CarriedPayload, DynamicTile, DynamicWorld, EnemyUnit},
};

#[cfg(test)]
pub(crate) fn tick(w: &DynamicWorld, dt: f32) -> bool {
    let out = &crate::network::outbound::NOOP;
    let mut ids = w.updating_unit_ids();
    ids.extend(w.players.iter().map(|p| p.unit_id));
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .fold(false, |changed, id| pilot(w, out, id, dt) | changed)
}

/// A possessed unit keeps its own body. A core ship keeps cargo in the
/// profile keyed by its body ID. Skip the detached copy for empty holds.
pub(crate) fn pilot(w: &DynamicWorld, out: &dyn FrameEmit, id: i32, dt: f32) -> bool {
    let carrier = if let Some(unit) = w.enemies.get(&id) {
        (!unit.payloads.is_empty() && unit.health > 0.).then(|| unit.clone())
    } else if w.players.get(&id).is_some_and(|p| !p.payloads.is_empty()) {
        avatar::body(w, id)
    } else {
        None
    };
    carrier.is_some_and(|u| apply(w, out, &u, dt))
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

pub(crate) fn apply(w: &DynamicWorld, out: &dyn FrameEmit, u: &EnemyUnit, dt: f32) -> bool {
    let mut next = u.payloads.clone();
    let mut work = Pending::default();
    // VelComp runs before PayloadComp and the controller turns afterward.
    let (x, y) =
        crate::network::units::collision::slide(w, u, u.velocity_x * dt, u.velocity_y * dt);
    if !prepare(w, out, &mut work, &mut next, (x, y, u.rotation), dt) {
        return false;
    }
    // Power and production can query world state. Revalidate after those
    // reads, then publish the changes to this hold and profile together.
    let committed = edit_hold(w, u, |live| {
        if live.len() != u.payloads.len() || !live.iter().zip(&u.payloads).all(|(a, b)| same(a, b))
        {
            return false;
        }
        *live = next;
        true
    });
    if committed {
        work.commit(w, out);
    }
    committed
}

#[cfg(test)]
pub(crate) fn advance_hold(
    w: &DynamicWorld,
    hold: &mut Vec<CarriedPayload>,
    pose: (f32, f32, f32),
    dt: f32,
) -> bool {
    update(w, &crate::network::outbound::NOOP, hold, pose, dt)
}

/// The same PayloadComp follows a falling carrier. A wreck already has
/// its position after velocity integration and needs no extra slide.
pub(crate) fn update(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    hold: &mut Vec<CarriedPayload>,
    pose: (f32, f32, f32),
    dt: f32,
) -> bool {
    let mut work = Pending::default();
    let changed = prepare(w, out, &mut work, hold, pose, dt);
    work.commit(w, out);
    changed
}

fn prepare(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    work: &mut Pending,
    hold: &mut Vec<CarriedPayload>,
    (x, y, rotation): (f32, f32, f32),
    dt: f32,
) -> bool {
    let mut changed = carried::distribute(w, hold, dt);
    let update = w.wave_rules.read().unit_payload_update;
    hold.retain_mut(|payload| {
        match payload {
            CarriedPayload::Unit(p) => {
                if p.live_output() {
                    let Some(body) = w.enemies.get(&p.id).filter(|u| {
                        u.team == p.team && u.unit_type == p.unit_type && u.health > 0.
                    }) else {
                        changed = true;
                        return false;
                    };
                    p.clone_from(&body);
                    p.mark_live_output();
                    (p.x, p.y, p.rotation) = (x, y, rotation);
                    work.follow(p);
                    changed = true;
                    return true;
                }
                changed |= (p.x, p.y, p.rotation) != (x, y, rotation);
                (p.x, p.y, p.rotation) = (x, y, rotation);
            }
            CarriedPayload::Build(b) if update => {
                match advance_machine(w, out, work, b, dt, (x, y)) {
                    Some(progress) => changed |= progress,
                    None => {
                        changed = true;
                        return false;
                    }
                }
            }
            _ => {}
        }
        true
    });
    changed
}

/// A payload on a line has neither a unit's power graph nor its update
/// rule. Run the machine on a detached copy before moving its holder.
/// Defer spawns until that holder has accepted the result.
#[derive(Default)]
pub(crate) struct LineTurn(Pending);

impl LineTurn {
    pub(crate) fn slider(
        w: &DynamicWorld,
        out: &dyn FrameEmit,
        t: &mut DynamicTile,
        dt: f32,
    ) -> Self {
        if !matches!(t.payload.as_deref(), Some(CarriedPayload::Build(_))) {
            return Self::default();
        }
        let center = crate::network::buildings::payload::Motion::get(t).center(t);
        Self::step(w, out, &mut t.payload, dt, center)
    }

    pub(crate) fn step(
        w: &DynamicWorld,
        out: &dyn FrameEmit,
        cargo: &mut Option<Box<CarriedPayload>>,
        dt: f32,
        center: (f32, f32),
    ) -> Self {
        let mut work = Pending::default();
        advance_inner(w, out, &mut work, cargo, dt, center);
        Self(work)
    }

    pub(crate) fn commit(self, w: &DynamicWorld, out: &dyn FrameEmit) {
        self.0.commit(w, out)
    }
}

fn advance_inner(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    work: &mut Pending,
    cargo: &mut Option<Box<CarriedPayload>>,
    dt: f32,
    center: (f32, f32),
) {
    if let Some(CarriedPayload::Build(b)) = cargo.as_deref_mut() {
        if advance_machine(w, out, work, b, dt, center).is_none() {
            *cargo = None;
        }
    }
}

fn advance_machine(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    work: &mut Pending,
    b: &mut CarriedBuildPayload,
    dt: f32,
    center: (f32, f32),
) -> Option<bool> {
    let t = &mut b.tile;
    let before = t.modifiers;
    t.modifiers.update(dt);
    let progress = advance_build(w, out, work, t, dt, center)?;
    let changed = progress || before != t.modifiers;
    if changed {
        b.sync.clear();
    }
    Some(changed)
}

fn advance_build(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    work: &mut Pending,
    t: &mut DynamicTile,
    dt: f32,
    center: (f32, f32),
) -> Option<bool> {
    use crate::game::content::block_stats;
    let stats = block_stats(t.block);
    if !stats.has_power && !crafting::handles(t.block) {
        crate::network::buildings::payload_production::observe_tank(w, t);
    }
    t.modifiers.carried.get_or_insert_default();
    let machine = super::is_unit_payload_block(t.block);
    let mut power_ready = carried::ready(w, t, dt);
    let (eff, optional, progress) = if machine {
        let (e, progress) = work.step(w, t, dt, center);
        (e, e, progress)
    } else if let Some(spec) = crate::game::turrets::turret(t.block) {
        let (e, optional) = crate::network::combat::carried_turret(w, out, t, spec, dt, center);
        (e, optional, true)
    } else if let Some(spec) = crate::game::turrets::support(t.block) {
        let (e, optional) = crate::network::combat::carried_defense(w, out, t, spec, dt, center);
        (e, optional, true)
    } else if let Some(spec) = crate::game::building::projector(t.block) {
        let (e, optional) = crate::network::economy::projectors::in_flight(w, t, spec, dt, center);
        (e, optional, true)
    } else if let Some(spec) = crate::game::building::repair_station(t.block) {
        let (e, optional, supplied) =
            crate::network::economy::stations::sample(w, t, spec, dt, center);
        power_ready = supplied;
        (e, optional, true)
    } else if t.block == 249 {
        let (e, optional) = crate::network::combat::force::in_flight(w, out, t, dt, center);
        (e, optional, true)
    } else if t.block == crate::game::building::REGEN.block {
        let (e, extra, supplied) = crate::network::economy::regen::in_flight(w, t, dt, center);
        power_ready = supplied;
        (e, extra, true)
    } else if t.block == crate::game::building::SHOCKWAVE.block {
        let e = crate::network::combat::shockwave::in_flight(w, out, t, dt, center);
        power_ready = crate::network::combat::shockwave::supplied(t);
        (e, e, true)
    } else if t.block == 428 {
        let e = crate::network::buildings::landing::carried::update(w, out, t, dt);
        (e, e, true)
    } else if matches!(t.block, 426 | 427) {
        let (e, active) = crate::network::buildings::landing::in_flight(w, t, dt, center);
        (e, e, active)
    } else if drilling::handles(t.block) {
        let (e, optional) = drilling::in_flight(w, t, dt);
        (e, optional, true)
    } else if matches!(t.block, 193 | 194) {
        let (e, progress) = separation::in_flight(w, t, dt);
        (e, e, progress)
    } else if is_pump(t.block) {
        let (e, progress) = pumps::cycle(w, t, dt, t.power_stored);
        (e, e, progress)
    } else if t.block == 281 {
        let e = work.loader(w, t, dt, center);
        (e, e, true)
    } else if crafting::handles(t.block) {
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
        let e = if !t.enabled || !power_ready || !carried::active(w, t) {
            0.
        } else if stats.unbuffered_consumer {
            t.power_stored
        } else {
            1.
        };
        let advanced = if matches!(t.block, 257..=260 | 266 | 267 | 272..=276 | 279 | 280) {
            crate::network::economy::transport::isolated(w, t, dt, e)
        } else if matches!(t.block, 398..=401) && t.enabled {
            let time = *w.game_state.simulation_time.read();
            let progress = time % crate::game::building::payload(t.block).unwrap().move_time;
            let changed = progress != t.payload_progress;
            t.payload_progress = progress;
            changed
        } else if t.block == 418 {
            crate::network::economy::update_heat_source(t, dt);
            true
        } else if matches!(t.block, 404 | 405) {
            let motion = crate::network::buildings::payload::Motion::get(t);
            if motion.inbound {
                let (dx, dy) = motion.cargo_offset.unwrap_or((motion.x, motion.y));
                advance_inner(
                    w,
                    out,
                    work,
                    &mut t.payload,
                    dt,
                    (center.0 + dx, center.1 + dy),
                );
            }
            crate::network::buildings::payload_production::recycle_step(w, t, dt, e, center, None)
        } else {
            false
        };
        (e, e, advanced)
    };
    let efficiency = [eff, optional].map(|e| (e.clamp(0., 1.) * 255.) as u8);
    if matches!(t.block, 306 | 307 | 345..=348) {
        // Passive storage keeps this sample after the hold is removed.
        t.modifiers.storage_efficiency = efficiency;
    }
    let sample = t.modifiers.carried.get_or_insert_default();
    sample.power_ready = power_ready;
    sample.efficiency = efficiency;
    Some(progress)
}
