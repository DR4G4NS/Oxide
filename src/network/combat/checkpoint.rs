//! JSON checkpoints keep the private state needed to continue the next
//! weapon update. A native MSAV starts fresh mounts on read instead.
use crate::{
    engine::arc_rand::ArcRand,
    game::{mounts::weapon_mounts, unit_types::unit_stats},
    network::{
        combat::bolts,
        units::{physics::checkpoint::Contacts, unit_orders::flow::checkpoint::Routes},
        world::{DynamicTile, DynamicWorld, EnemyUnit, UnitOrder},
    },
    state::{
        game_state::GameState,
        weapons::{Armament, Lock, Mount, ProjectileHit, ScheduledShot},
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io};

mod builders;
mod callbacks;
mod effects;
mod flights;
mod formation;
mod healing;
mod logic;
mod mining;
#[cfg(test)]
pub(crate) mod replay;
mod transport;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Saved {
    random: (u64, u64),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contacts: Option<Contacts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flights: Option<flights::Flights>,
    #[serde(default, skip_serializing_if = "effects::Effects::empty")]
    effects: effects::Effects,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    units: Vec<(i32, Armament)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    builders: Vec<builders::Builder>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    formation: Vec<formation::Member>,
    #[serde(default, skip_serializing_if = "Routes::empty")]
    routes: Routes,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    logic: Vec<logic::Control>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    transport: Vec<transport::Pending>,
    #[serde(default, skip_serializing_if = "mining::Mining::empty")]
    mining: mining::Mining,
    #[serde(default, skip_serializing_if = "healing::Healing::empty")]
    healing: healing::Healing,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rounds: Vec<ScheduledShot>,
}

fn durable(lock: &Lock) -> bool {
    !matches!(lock.hit, ProjectileHit::Player(_))
}

fn point((x, y): (f32, f32)) -> bool {
    x.is_finite() && y.is_finite()
}

fn valid_mount(m: &Mount) -> bool {
    m.lock.as_ref().is_none_or(durable)
        && m.logic_point.is_none_or(|p| point(p) && m.lock.is_none())
        && m.logic_bullet
            .is_none_or(|id| id > 0 && m.lock.is_none() && m.logic_point.is_none())
        && point(m.command.aim)
        && point(m.repair_end)
        && m.reload >= 0.
        && (0.0..=1.0).contains(&m.warmup)
        && [
            m.rotation,
            m.target_rotation,
            m.reload,
            m.idle,
            m.retarget,
            m.last_length,
            m.repair_strength,
        ]
        .into_iter()
        .all(f32::is_finite)
}

pub(crate) fn valid_armament(a: &Armament) -> bool {
    let s = &a.support;
    let g = &a.guidance;
    a.mounts.len() == weapon_mounts(a.kind).len()
        && a.work_command.is_none_or(|c| (1..=3).contains(&c))
        && a.mounts.iter().all(valid_mount)
        && a.tracking.main.as_ref().is_none_or(durable)
        && a.tracking.bomber.as_ref().is_none_or(|lock| {
            durable(lock) && unit_stats(a.kind).is_some_and(|s| s.auto_drop_bombs)
        })
        && a.tracking.ordered.as_ref().is_none_or(|(lock, t)| {
            durable(lock)
                && point(t.point)
                && point(t.velocity)
                && t.radius.is_finite()
                && t.radius >= 0.
                && t.elevation.is_finite()
        })
        && s.goal.is_none_or(point)
        && g.anchor.is_none_or(point)
        && g.last_ally.is_none_or(|(_, position, radius)| {
            point(position) && radius.is_finite() && radius >= 0.
        })
        && [
            s.scan_time,
            s.danger_time,
            s.retreat,
            s.idle,
            g.follow_scan,
            g.stuck,
            a.tracking.scan_time,
            a.tracking.idle,
        ]
        .into_iter()
        .all(f32::is_finite)
}

/// A session ID can be reused by a different player after restart.
pub(crate) fn detach_session_targets(a: &mut Armament) {
    a.tracking.main = a.tracking.main.filter(durable);
    a.tracking.bomber = a.tracking.bomber.filter(durable);
    a.tracking.ordered = a.tracking.ordered.filter(|(lock, _)| durable(lock));
    for m in &mut a.mounts {
        m.lock = m.lock.filter(durable);
    }
}

impl Saved {
    pub(crate) fn capture(
        state: &GameState,
        bodies: &[EnemyUnit],
        orders: &[UnitOrder],
        tiles: &dashmap::DashMap<i32, DynamicTile>,
    ) -> Self {
        let mut units = Vec::new();
        let mut kinds = HashMap::new();
        for body in bodies {
            let Some(mut a) = state
                .extras
                .weapons
                .get(&body.id)
                .filter(|a| a.kind == body.unit_type)
                .map(|v| v.clone())
            else {
                continue;
            };
            detach_session_targets(&mut a);
            kinds.insert(body.id, body.unit_type);
            units.push((body.id, a));
        }
        let mut rounds = state
            .extras
            .rounds
            .lock()
            .iter()
            .copied()
            .filter(|shot| match shot {
                ScheduledShot::Unit(r) => kinds.get(&r.unit) == Some(&r.kind),
                ScheduledShot::Turret(_) | ScheduledShot::Arc(_) => true,
            })
            .collect();
        callbacks::retain_carried(&mut rounds, bodies, tiles);
        let random = state.extras.destruction.lock().rand.state();
        Self {
            random,
            contacts: Some(Contacts::capture(state, bodies)),
            formation: formation::capture(state, bodies, orders),
            flights: None,
            routes: Routes::default(),
            transport: Vec::new(),
            mining: mining::Mining::default(),
            healing: healing::Healing::default(),
            effects: effects::Effects::default(),
            units,
            builders: builders::capture(state, bodies),
            logic: logic::capture(state, bodies),
            rounds,
        }
    }

    pub(crate) fn capture_world(
        &mut self,
        world: &DynamicWorld,
        bodies: &[EnemyUnit],
    ) -> Vec<bolts::Saved> {
        let (flights, deliveries) = flights::Flights::capture(world);
        callbacks::retain_live(&mut self.rounds, world, &flights);
        logic::retain_bullets(&mut self.logic, &mut self.units, &flights);
        self.flights = Some(flights);
        self.effects = effects::Effects::capture(world);
        self.routes = Routes::capture(world, bodies);
        self.transport = transport::capture(world);
        self.mining = mining::Mining::capture(world);
        self.healing = healing::Healing::capture(world);
        deliveries
    }

    pub(crate) fn validate_world(
        &self,
        bodies: &[EnemyUnit],
        orders: &[UnitOrder],
        deliveries: usize,
        tiles: &dashmap::DashMap<i32, DynamicTile>,
        dimensions: (i32, i32),
    ) -> io::Result<()> {
        let within = |p: i32| {
            (0..dimensions.0).contains(&(p >> 16))
                && (0..dimensions.1).contains(&i32::from(p as i16))
        };
        if !self.healing.valid(within) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid building healing checkpoint",
            ));
        }
        if !self.routes.valid(bodies, dimensions) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid navigation checkpoint",
            ));
        }
        if self.flights.as_ref().is_some_and(|f| !f.valid(deliveries))
            || !callbacks::valid(&self.rounds, tiles, self.flights.as_ref(), bodies)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid projectile checkpoint",
            ));
        }
        if !self.mining.valid(bodies, orders, within) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid mining checkpoint",
            ));
        }
        if !formation::valid(&self.formation, bodies, orders) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid command formation",
            ));
        }
        if !transport::valid(&self.transport, bodies, orders, tiles) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid transport controller",
            ));
        }
        if !logic::valid(&self.logic, bodies, within)
            || !logic::missing_bullets(&self.logic, &self.units, self.flights.as_ref()).is_empty()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid logic controller",
            ));
        }
        if !builders::valid(&self.builders, bodies, within) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid builder controller",
            ));
        }
        if !self.effects.valid(bodies, tiles, within) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid pending destruction",
            ));
        }
        self.validate(bodies)
    }

    pub(crate) fn restore_world(mut self, world: &DynamicWorld, deliveries: Vec<bolts::Saved>) {
        if let Some(group) = self.flights.take() {
            group.restore(world, deliveries);
        } else {
            bolts::restore_driver_bolts(world, deliveries);
        }
        std::mem::take(&mut self.effects).restore(&mut world.game_state.extras.destruction.lock());
        callbacks::install(&self.rounds, world);
        std::mem::take(&mut self.mining).install(world);
        std::mem::take(&mut self.healing).install(world);
        std::mem::take(&mut self.routes).install(world);
        self.restore(&world.game_state);
    }

    pub(crate) fn validate(&self, bodies: &[EnemyUnit]) -> io::Result<()> {
        if self.contacts.as_ref().is_some_and(|c| !c.valid(bodies)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid contact checkpoint",
            ));
        }
        let mut available: HashMap<_, _> = bodies.iter().map(|u| (u.id, u.unit_type)).collect();
        let mut armed = HashMap::new();
        if self.random == (0, 0)
            || self.units.iter().any(|(id, a)| {
                armed.insert(*id, a.kind);
                available.remove(id) != Some(a.kind) || !valid_armament(a)
            })
            || !callbacks::valid_units(&self.rounds, &armed)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid weapon checkpoint",
            ));
        }
        Ok(())
    }

    pub(crate) fn restore(self, state: &GameState) {
        if let Some(contacts) = self.contacts {
            contacts.install(state);
        }
        let extras = &state.extras;
        extras.destruction.lock().rand = ArcRand::from_state(self.random.0, self.random.1);
        for (id, armament) in self.units {
            extras.weapons.insert(id, armament);
        }
        builders::install(self.builders, state);
        formation::install(self.formation, state);
        logic::install(self.logic, state);
        transport::install(self.transport, state);
        extras.rounds.lock().extend(self.rounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::weapons::ScheduledRound;

    #[test]
    fn logic_mount_target_is_optional_finite_and_exclusive() {
        let mut a = Armament::new(17);
        let cold = serde_json::to_value(&a).unwrap();
        assert!(cold["mounts"][0].get("logic_point").is_none());
        a = serde_json::from_value(cold).unwrap();
        assert!(a.mounts[0].logic_point.is_none());
        assert!(a.mounts[0].logic_bullet.is_none());
        a.mounts[0].logic_bullet = Some(0);
        assert!(!valid_armament(&a));
        a.mounts[0].logic_bullet = Some(1);
        assert!(valid_armament(&a));
        a.mounts[0].logic_point = Some((96., 88.));
        assert!(!valid_armament(&a));
        a.mounts[0].logic_bullet = None;
        a.mounts[0].logic_point = Some((f32::INFINITY, 1.));
        assert!(!valid_armament(&a));
        a.mounts[0].logic_point = Some((96., 88.));
        assert!(valid_armament(&a));
        a.mounts[0].lock = Some(Lock {
            hit: ProjectileHit::Unit(2),
            generation: 0,
        });
        assert!(!valid_armament(&a));
    }

    #[test]
    fn command_search_geometry_is_optional_validated_and_detached_from_players() {
        use crate::state::weapons::{Target, Tracking};
        let mut a = Armament::new(15);
        let legacy = serde_json::to_value(a.tracking).unwrap();
        assert!(legacy.get("ordered").is_none());
        assert!(legacy.get("bomber").is_none());
        assert!(serde_json::from_value::<Tracking>(legacy)
            .unwrap()
            .ordered
            .is_none());
        let mut lock = Lock {
            hit: ProjectileHit::Unit(3),
            generation: 0,
        };
        let body = Target::position(162., 76.);
        a.tracking.ordered = Some((lock, body));
        detach_session_targets(&mut a);
        assert!(valid_armament(&a));
        assert_eq!(a.tracking.ordered.unwrap().1.point, body.point);
        for invalid in [
            Target {
                radius: -1.,
                ..body
            },
            Target {
                radius: f32::INFINITY,
                ..body
            },
            Target {
                elevation: f32::NAN,
                ..body
            },
            Target {
                point: (0., f32::NAN),
                ..body
            },
            Target {
                velocity: (f32::INFINITY, 0.),
                ..body
            },
        ] {
            a.tracking.ordered = Some((lock, invalid));
            assert!(!valid_armament(&a));
        }
        lock.hit = ProjectileHit::Player(3);
        a.tracking.ordered = Some((lock, body));
        assert!(!valid_armament(&a));
        detach_session_targets(&mut a);
        assert!(a.tracking.ordered.is_none());
        assert!(valid_armament(&a));
        a.tracking.bomber = Some(Lock {
            hit: ProjectileHit::Unit(3),
            generation: 0,
        });
        assert!(!valid_armament(&a));
        let mut a = Armament::new(16);
        a.tracking.bomber = Some(lock);
        assert!(!valid_armament(&a));
        detach_session_targets(&mut a);
        assert!(a.tracking.bomber.is_none());
        assert!(valid_armament(&a));
    }

    #[test]
    fn checkpoint_binds_delayed_bursts_to_the_original_aircraft_and_weapon() {
        let mut flare = super::super::tests::enemy_unit(420);
        flare.unit_type = 15;
        let bodies = [flare];
        let state = GameState::new();
        let mut a = Armament::new(15);
        a.mounts[0].lock = Some(Lock {
            generation: 0,
            hit: ProjectileHit::Player(88),
        });
        a.tracking.main = a.mounts[0].lock;
        state.extras.weapons.insert(420, a.clone());
        state.extras.weapons.insert(421, a);
        for (unit, delay) in [(420, 1.75), (421, 4.75), (420, 4.75)] {
            state
                .extras
                .rounds
                .lock()
                .push(ScheduledShot::Unit(ScheduledRound {
                    unit,
                    kind: 15,
                    delay,
                    ..ScheduledRound::default()
                }));
        }
        let saved = Saved::capture(&state, &bodies, &[], &dashmap::DashMap::new());
        assert_eq!(saved.units.len(), 1);
        assert_eq!(saved.rounds.len(), 2);
        assert!(saved.units[0].1.mounts[0].lock.is_none());
        assert!(saved.units[0].1.tracking.main.is_none());
        saved.validate(&bodies).unwrap();
        for case in 0..14 {
            let mut bad = saved.clone();
            let ScheduledShot::Unit(shot) = &mut bad.rounds[0] else {
                unreachable!()
            };
            match case {
                0 => bad.random = (0, 0),
                1 => bad.units.push(saved.units[0].clone()),
                2 => bad.units[0].0 = 421,
                3 => bad.units[0].1.kind = 16,
                4 => bad.units[0].1.mounts.clear(),
                5 => bad.units[0].1.mounts[0].reload = -1.,
                6 => bad.units[0].1.mounts[0].warmup = 1.1,
                7 => shot.unit = 421,
                8 => shot.kind = 16,
                9 => shot.mount = 1,
                10 => shot.delay = 6.25,
                11 => shot.delay = 0.,
                12 => shot.spread = 1.,
                _ => shot.helix = -1,
            }
            assert!(bad.validate(&bodies).is_err(), "case {case}");
        }
        let next = GameState::new();
        saved.restore(&next);
        let queue = next.extras.rounds.lock();
        let [ScheduledShot::Unit(first), ScheduledShot::Unit(last)] = queue.as_slice() else {
            panic!("unexpected callbacks")
        };
        assert_eq!((first.delay, last.delay), (1.75, 4.75));
    }
}
