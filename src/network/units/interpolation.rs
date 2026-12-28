//! Remote players and their units are separate sync entities. The player
//! samples its body after contacts, then the body interpolates from the last
//! accepted control packet. A possession resets both ends of that motion.
use super::{ControlledUnit, DynamicWorld, SessionPlayer};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub position: (f32, f32),
    pub rotation: f32,
    pub base: f32,
}

impl Pose {
    pub fn of(player: &SessionPlayer, base: f32) -> Self {
        Self {
            position: (player.x, player.y),
            rotation: player.rotation,
            base,
        }
    }

    fn between(self, end: Self, t: f32) -> Self {
        let linear = |a: f32, b: f32| a + (b - a) * t;
        let angle = |a: f32, b: f32| {
            let turn = (b - a + 360. + 180.) % 360. - 180.;
            (a + turn * t + 360.) % 360.
        };
        Self {
            position: (
                linear(self.position.0, end.position.0),
                linear(self.position.1, end.position.1),
            ),
            rotation: angle(self.rotation, end.rotation),
            base: angle(self.base, end.base),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    slot: i32,
    body: ControlledUnit,
    observed: (f32, f32),
    from: Pose,
    target: Pose,
    received: Instant,
    spacing: f32,
}

impl Motion {
    fn new(player: &SessionPlayer, pose: Pose, now: Instant) -> Self {
        Self {
            slot: player.unit_id,
            body: player.controlled_unit,
            observed: pose.position,
            from: pose,
            target: pose,
            received: now,
            spacing: 16.,
        }
    }

    fn matches(self, player: &SessionPlayer) -> bool {
        self.slot == player.unit_id && self.body == player.controlled_unit
    }

    fn sample(self, now: Instant) -> Pose {
        if self.spacing == 0. {
            return self.target;
        }
        let elapsed = now.saturating_duration_since(self.received).as_millis() as f32;
        self.from
            .between(self.target, (elapsed / self.spacing).min(2.))
    }
}

/// Called for new bodies only. A /sync on the same body leaves the clock intact.
pub(crate) fn reset(world: &DynamicWorld, player: &SessionPlayer, now: Instant) {
    let base = match player.controlled_unit {
        ControlledUnit::Core => 0.,
        ControlledUnit::Standard(id) => world
            .enemies
            .get(&id)
            .and_then(|u| u.mech_base_rotation)
            .unwrap_or_default(),
        ControlledUnit::Building(_) => {
            world.strategy.motion.remove(&player.id);
            return;
        }
    };
    let pose = Pose::of(player, base);
    world
        .strategy
        .motion
        .insert(player.id, Motion::new(player, pose, now));
}

pub(crate) fn receive(
    world: &DynamicWorld,
    player: &SessionPlayer,
    current: Pose,
    target: Pose,
    now: Instant,
) {
    let mut live = world
        .strategy
        .motion
        .entry(player.id)
        .or_insert_with(|| Motion::new(player, current, now));
    if !live.matches(player) {
        *live = Motion::new(player, current, now);
    }
    live.spacing = now.saturating_duration_since(live.received).as_millis() as f32;
    live.received = now;
    live.from = current;
    live.target = target;
}

/// A remote player can send a cursor and trigger while still downloading
/// the world. Its new body has no aim until it receives its own first input.
/// Detached sessions without a remote body clock retain their direct controls.
pub(crate) fn awaiting_input(world: &DynamicWorld, player: &SessionPlayer) -> bool {
    player.weapon_aim.is_none()
        && player.controlled_unit == ControlledUnit::Core
        && observed(world, player).is_some()
}

pub(crate) fn observed(world: &DynamicWorld, player: &SessionPlayer) -> Option<(f32, f32)> {
    world
        .strategy
        .motion
        .get(&player.id)
        .filter(|m| m.matches(player))
        .map(|m| m.observed)
}

/// The caller owns the simulation turn. Do not hold a session or physics
/// guard while reading a second entity. A dead player's camera has no body.
pub(crate) fn advance(world: &DynamicWorld, now: Instant) -> bool {
    if world.strategy.motion.is_empty() {
        return false;
    }
    let actors: Vec<_> = world
        .strategy
        .motion
        .iter()
        .map(|p| (*p.key(), *p))
        .collect();
    let mut changed = false;
    for (id, motion) in actors {
        let Some((x, y)) = world
            .players
            .get(&motion.slot)
            .filter(|p| p.player_id == id && !p.dead)
            .map(|p| (p.x, p.y))
        else {
            continue;
        };
        if !world
            .player_sessions
            .get(&motion.slot)
            .is_some_and(|p| p.id == id && motion.matches(&p))
        {
            continue;
        }
        let pose = motion.sample(now);
        let observed = match motion.body {
            ControlledUnit::Building(_) => continue,
            ControlledUnit::Core => (x, y),
            ControlledUnit::Standard(body) => {
                let Some(mut u) = world.enemies.get_mut(&body) else {
                    continue;
                };
                let point = (u.x, u.y);
                changed |= point != pose.position || u.rotation != pose.rotation;
                (u.x, u.y) = pose.position;
                u.rotation = pose.rotation;
                if u.mech_base_rotation.is_some() {
                    u.mech_base_rotation = Some(pose.base);
                }
                point
            }
        };
        if motion.observed != observed {
            if let Some(mut p) = world.strategy.motion.get_mut(&id) {
                p.observed = observed;
            }
        }
        if (x, y) != pose.position {
            if let Some(mut p) = world.players.get_mut(&motion.slot) {
                (p.x, p.y) = pose.position;
                changed = true;
            }
        }
        if let Some(mut p) = world.player_sessions.get_mut(&motion.slot) {
            (p.x, p.y) = pose.position;
            p.rotation = pose.rotation;
        }
    }
    changed
}
