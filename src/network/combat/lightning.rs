//! Lightning creates independent, short-lived damage bullets. The branch
//! picks units by hitbox and distance. A segment can be intercepted or miss.
use super::{destruction::Chain, secondary::Owner, *};
use crate::game::bullet_catalog::{bullet_collision, bullet_stats, BulletStats};

/// Free wire id for `Bullets.damageLightning` (hits air and ground).
pub(crate) const LIGHTNING_BULLET_ALL: i16 = 1;
/// Free wire id for `Bullets.damageLightningGround` (collidesAir = false).
pub(crate) const LIGHTNING_BULLET_GROUND: i16 = 2;
/// Free wire id for `Bullets.damageLightningAir` (collidesGround = false).
pub(crate) const LIGHTNING_BULLET_AIR: i16 = 3;

/// Official `Lightning.hitRange`.
const CHAIN_HIT_RANGE: f32 = 30.0;
/// Official `Lightning.maxChain`: distinct units one chain may visit.
const MAX_CHAIN_UNITS: usize = 8;
/// Which units a lightning chain may visit (official collidesAir/collidesGround).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LightningTarget {
    /// A discharge without a source bullet can chain through the short
    /// transition between flying and grounded, even if no shot can hit.
    Unrestricted,
    All,
    Ground,
    Air,
}

/// Per-bolt lightning parameters extracted from the official unit table.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LightningSpec {
    /// Official `lightning`: number of separate roots spawned at impact.
    pub(crate) roots: u8,
    /// Official `lightningLength`; each chain walks `length / 2` segments.
    pub(crate) length: u8,
    /// Official `lightningLengthRand` (inclusive extra length).
    pub(crate) length_rand: u8,
    /// Damage dealt by EVERY created segment bullet (official `lightningDamage`
    /// when >= 0, otherwise the host bullet damage).
    pub(crate) damage: f32,
    pub(crate) target: LightningTarget,
}

fn target(air: bool, ground: bool) -> LightningTarget {
    match (air, ground) {
        (false, true) => LightningTarget::Ground,
        (true, false) => LightningTarget::Air,
        _ => LightningTarget::All,
    }
}

pub(crate) fn lightning_spec(bullet_id: i16) -> Option<LightningSpec> {
    let b = bullet_stats(bullet_id)?;
    let c = bullet_collision(bullet_id);
    let roots = if b.lightning_bullet { 1 } else { b.lightning };
    (roots > 0).then_some(LightningSpec {
        roots: roots as u8,
        length: b.lightning_length as u8,
        length_rand: b.lightning_length_rand as u8,
        damage: if b.lightning_damage < 0.0 {
            b.damage
        } else {
            b.lightning_damage
        },
        target: target(c.air, c.ground),
    })
}

/// Local deterministic choices for scripted deaths and wave loadouts.
pub(crate) struct DetRand(u64);

impl DetRand {
    pub(crate) fn new(seed: u64) -> Self {
        DetRand(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform `[0, 1)`.
    pub(crate) fn unit_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u32 << 24) as f32
    }
}

fn chain_bullet_id(target: LightningTarget) -> i16 {
    match target {
        LightningTarget::All | LightningTarget::Unrestricted => LIGHTNING_BULLET_ALL,
        LightningTarget::Ground => LIGHTNING_BULLET_GROUND,
        LightningTarget::Air => LIGHTNING_BULLET_AIR,
    }
}

/// Furthest un-hit enemy inside the official 30 u box around `(x, y)`.
/// Ties break on the lowest unit id so chains stay deterministic.
pub(super) fn furthest_chain_enemy(
    world: &DynamicWorld,
    team: u8,
    x: f32,
    y: f32,
    hit: &[i32],
    target: LightningTarget,
) -> Option<(i32, f32, f32)> {
    if hit.len() >= MAX_CHAIN_UNITS {
        return None;
    }
    let mut best: Option<(i32, f32, f32, f32)> = None;
    let mut consider = |id, kind, ux: f32, uy: f32, air: bool, ground: bool| {
        if hit.contains(&id)
            || (target == LightningTarget::All && !air && !ground)
            || (target == LightningTarget::Air && !air)
            || (target == LightningTarget::Ground && !ground)
        {
            return;
        }
        let dx = ux - x;
        let dy = uy - y;
        let half = (CHAIN_HIT_RANGE + unit_hit_size(kind)) * 0.5;
        if dx.abs() >= half || dy.abs() >= half {
            return;
        }
        let d = dx * dx + dy * dy;
        if d < (CHAIN_HIT_RANGE * 2.0).powi(2)
            && best.is_none_or(|(old, _, _, distance)| d > distance || (d == distance && id < old))
        {
            best = Some((id, ux, uy, d));
        }
    };
    for unit in world.enemies.iter() {
        if unit.team == team || unit.health <= 0.0 {
            continue;
        }
        let air =
            crate::game::content::unit_movement(unit.unit_type).flying || unit.elevation >= 0.09;
        consider(
            unit.id,
            unit.unit_type,
            unit.x,
            unit.y,
            air,
            !air && unit.elevation < 0.001,
        );
    }
    // Dead aircraft disappear from command lists before they leave the
    // team spatial index. A battery discharge can still branch to them.
    {
        let state = world.game_state.extras.destruction.lock();
        for w in &state.wrecks {
            let u = &w.unit;
            if u.team != team {
                consider(
                    u.id,
                    u.kind,
                    u.x,
                    u.y,
                    w.elevation >= 0.09,
                    w.elevation < 0.001,
                );
            }
        }
        for w in &state.landed {
            if w.team != team {
                consider(
                    w.id,
                    w.kind,
                    w.position.0,
                    w.position.1,
                    w.elevation >= 0.09,
                    w.elevation < 0.001,
                );
            }
        }
    }
    if target != LightningTarget::Ground {
        for player in world.players.iter() {
            if player.team == team
                || player.dead
                || possessed_unit_id(world, player.unit_id).is_some()
            {
                continue;
            }
            let kind = crate::network::wire::unit_control::player_core_unit_content_id(
                world,
                player.team,
                player.x,
                player.y,
            );
            consider(player.unit_id, kind, player.x, player.y, true, false);
        }
    }
    best.map(|(id, ux, uy, _)| (id, ux, uy))
}

fn length(world: &DynamicWorld, base: i16, extra: i16) -> i32 {
    let add = world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .below(extra.max(0) as u32 + 1);
    i32::from(base) + add as i32
}

pub(super) fn strike(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    owner: Owner,
    b: &BulletStats,
    at: (f32, f32),
    angle: f32,
) {
    let c = bullet_collision(b.lightning_type);
    let roots = if b.lightning_bullet { 1 } else { b.lightning };
    for _ in 0..roots {
        let angle = if b.lightning_bullet {
            angle
        } else {
            angle
                + world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .range(b.lightning_cone * 0.5)
                + b.lightning_angle
        };
        let arc = Chain {
            owner,
            bullet: b.lightning_type,
            damage: if b.lightning_damage < 0.0 || b.lightning_bullet {
                b.damage
            } else {
                b.lightning_damage
            },
            length: length(world, b.lightning_length, b.lightning_length_rand),
            target: target(c.air, c.ground),
            pierce_cap: b.pierce_cap,
        };
        arc.create(world, out, at, angle);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_impact_lightning(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    spec: LightningSpec,
    _projectile_id: i32,
    source_x: f32,
    source_y: f32,
    impact_x: f32,
    impact_y: f32,
) -> bool {
    let heading = crate::game::arc_angle(impact_x - source_x, impact_y - source_y);
    for _ in 0..spec.roots {
        let angle = heading + world.game_state.extras.destruction.lock().rand.range(180.0);
        let arc = Chain {
            owner: Owner::team(team),
            bullet: chain_bullet_id(spec.target),
            damage: spec.damage,
            length: length(world, i16::from(spec.length), i16::from(spec.length_rand)),
            target: spec.target,
            pierce_cap: -1,
        };
        arc.create(world, out, (impact_x, impact_y), angle);
    }
    spec.roots > 0
}

pub(crate) fn shock_mine_lightning(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    team: u8,
    x: f32,
    y: f32,
) {
    for _ in 0..4 {
        let angle = world.game_state.extras.destruction.lock().rand.next_float() * 360.0;
        Chain {
            bullet: LIGHTNING_BULLET_GROUND,
            ..Chain::neutral(team, 25.0, 10)
        }
        .create(world, out, (x, y), angle);
    }
}

pub(super) fn laser_arcs(
    world: &DynamicWorld,
    parent: i32,
    b: &BulletStats,
    kind: i16,
    at: (f32, f32),
    angle: f32,
    distance: f32,
) {
    let mut arcs = world.game_state.extras.laser_arcs.lock();
    let mut offset = 0.0;
    let mut index = 0;
    while offset <= distance && b.lightning_spacing > 0.0 {
        let (x, y) = crate::game::offset_degrees(angle, offset);
        for side in [-90.0, 90.0] {
            arcs.push(crate::state::weapons::LaserArc {
                parent,
                kind,
                at: (at.0 + x, at.1 + y),
                angle: angle + side,
                delay: index as f32 * b.lightning_delay,
            });
        }
        offset += b.lightning_spacing;
        index += 1;
    }
}

pub(super) fn advance_laser_arcs(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
) -> bool {
    let mut ready = Vec::new();
    world.game_state.extras.laser_arcs.lock().retain_mut(|arc| {
        arc.delay -= delta;
        if arc.delay <= 0.0 {
            ready.push(*arc);
            false
        } else {
            true
        }
    });
    let mut changed = false;
    for arc in ready {
        let Some(owner) = world
            .projectiles
            .get(&arc.parent)
            .filter(|p| p.bullet_id == arc.kind)
            .map(|p| Owner::of(&p))
        else {
            continue;
        };
        let Some(b) = bullet_stats(arc.kind) else {
            continue;
        };
        let heading = arc.angle
            + world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .range(b.lightning_angle_rand);
        let c = bullet_collision(b.lightning_type);
        Chain {
            owner,
            bullet: b.lightning_type,
            damage: if b.lightning_damage < 0.0 {
                b.damage
            } else {
                b.lightning_damage
            },
            length: length(world, b.lightning_length, b.lightning_length_rand),
            target: target(c.air, c.ground),
            pierce_cap: b.pierce_cap,
        }
        .create(world, out, arc.at, heading);
        changed = true;
    }
    changed
}
