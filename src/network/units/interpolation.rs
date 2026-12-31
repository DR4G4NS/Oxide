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

/// Player.update reads the post-contact position before the units run.
/// Keep the server-side session here until the body reaches its sync turn.
/// Do not hold a session or physics guard while reading another entity.
pub(crate) fn observe(world: &DynamicWorld) {
    if world.strategy.motion.is_empty() {
        return;
    }
    let actors: Vec<_> = world
        .strategy
        .motion
        .iter()
        .map(|p| (*p.key(), *p))
        .collect();
    for (id, motion) in actors {
        let Some(at) = world
            .players
            .get(&motion.slot)
            .filter(|p| p.player_id == id && !p.dead)
            .map(|p| (p.x, p.y))
        else {
            continue;
        };
        let observed = match motion.body {
            ControlledUnit::Building(_) => continue,
            ControlledUnit::Core => at,
            ControlledUnit::Standard(body) => {
                let Some(u) = world.enemies.get(&body) else {
                    continue;
                };
                (u.x, u.y)
            }
        };
        {
            let Some(mut p) = world
                .player_sessions
                .get_mut(&motion.slot)
                .filter(|p| p.id == id && motion.matches(p))
            else {
                continue;
            };
            (p.x, p.y) = observed;
        }
        if motion.observed != observed {
            if let Some(mut m) = world
                .strategy
                .motion
                .get_mut(&id)
                .filter(|m| m.slot == motion.slot && m.body == motion.body)
            {
                m.observed = observed;
            }
        }
    }
}

/// SyncComp moves the remote body after its build and mine checks. The
/// player record keeps the position observed at the start of this tick.
pub(crate) fn apply_pose(world: &DynamicWorld, p: &mut SessionPlayer, now: Instant) -> bool {
    let Some(motion) = world
        .strategy
        .motion
        .get(&p.id)
        .filter(|m| m.matches(p))
        .map(|m| *m)
    else {
        return false;
    };
    let pose = motion.sample(now);
    let mut changed;
    {
        let Some(mut profile) = world
            .players
            .get_mut(&motion.slot)
            .filter(|b| b.player_id == p.id && !b.dead)
        else {
            return false;
        };
        changed = (profile.x, profile.y) != pose.position;
        (profile.x, profile.y) = pose.position;
    }
    if let ControlledUnit::Standard(body) = motion.body {
        let Some(mut u) = world.enemies.get_mut(&body) else {
            return changed;
        };
        changed |= (u.x, u.y) != pose.position || u.rotation != pose.rotation;
        (u.x, u.y) = pose.position;
        u.rotation = pose.rotation;
        if u.mech_base_rotation.is_some() {
            u.mech_base_rotation = Some(pose.base);
        }
    }
    if let Some(mut live) = world
        .player_sessions
        .get_mut(&motion.slot)
        .filter(|s| s.id == p.id && motion.matches(s))
    {
        (live.x, live.y) = pose.position;
        live.rotation = pose.rotation;
        (p.x, p.y) = pose.position;
        p.rotation = pose.rotation;
    }
    changed
}

#[cfg(test)]
pub(crate) fn advance(world: &DynamicWorld, now: Instant) -> bool {
    observe(world);
    let actors: Vec<_> = world.player_sessions.iter().map(|p| p.clone()).collect();
    let mut changed = false;
    for mut p in actors {
        changed |= apply_pose(world, &mut p, now);
    }
    changed
}
