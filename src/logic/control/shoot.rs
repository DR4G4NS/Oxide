//! The processor and the turret have distinct turns. The sensors expose
//! a new aim as soon as the instruction runs. The firing flag changes only
//! when the turret updates.
use super::{LObject, LVar, WorldView};
use crate::{
    game::turrets::turret,
    network::{
        buildings::{construction::building_world_center, turret as store},
        combat::aim::{self, Target},
        units::{collision::displacement, controller::controlling_player_for_building},
    },
};

enum Request<'a> {
    Point((f32, f32)),
    Object(&'a LObject),
}

impl WorldView<'_> {
    fn gun_target(&self, source: &LObject) -> Option<Target> {
        match *source {
            LObject::Unit(id) => {
                let mut target = Target::lookup(self.world, id)?;
                target.velocity = displacement(self.world, id);
                Some(target)
            }
            LObject::Building(pos) => {
                let tile = self.sensed_building(pos)?;
                let (x, y) = building_world_center(tile.position, tile.block);
                Some(Target::position(x, y))
            }
            LObject::Bullet(id) => {
                let m = self.world.projectiles.get(&id)?.motion?;
                Some(Target {
                    velocity: m.delta,
                    ..Target::position(m.x, m.y)
                })
            }
            _ => None,
        }
    }

    /// World-coordinate entry point for callers supplying a point or a unit.
    pub fn set_logic_shoot(
        &self,
        target: &LVar,
        aim: Option<(f32, f32)>,
        shooting: bool,
        unit_id: i32,
        privileged: bool,
    ) {
        let unit = LObject::Unit(unit_id);
        let request = if unit_id >= 0 {
            Request::Object(&unit)
        } else {
            Request::Point(aim.unwrap_or_default())
        };
        self.aim_turret(target, request, shooting, privileged, 1.);
    }

    pub(in crate::logic) fn shoot_object(
        &self,
        target: &LVar,
        source: &LVar,
        shooting: bool,
        privileged: bool,
        delta: f32,
    ) {
        // Only the object overload of shootp controls a turret. A null
        // object renews the request but leaves the previous position.
        if source.isobj {
            self.aim_turret(
                target,
                Request::Object(&source.objval),
                shooting,
                privileged,
                delta,
            );
        }
    }

    fn aim_turret(
        &self,
        target: &LVar,
        request: Request<'_>,
        shooting: bool,
        privileged: bool,
        delta: f32,
    ) {
        let Some(snapshot) = self.controlled(target, privileged) else {
            return;
        };
        let pos = snapshot.position;
        let Some(stats) = turret(snapshot.block) else {
            return;
        };
        if controlling_player_for_building(self.world, pos).is_some() {
            return;
        }
        // Resolve buildings and units before borrowing the receiving tile.
        let body = match request {
            Request::Object(source) => self.gun_target(source),
            Request::Point(_) => None,
        };
        let cheat = self.world.wave_rules.read().team_rule(snapshot.team).cheat;
        let Some(mut tile) = self.world.tiles.get_mut(&pos).filter(|t| {
            t.identity() == snapshot.identity()
                && t.team == snapshot.team
                && t.block == snapshot.block
        }) else {
            return;
        };
        let next = match request {
            Request::Point(point) => Some(point),
            Request::Object(_) => body.and_then(|body| {
                let c = &store::ensure(&mut tile, stats).control;
                let (active, potential) = (c.active, c.potential);
                let ammo = store::ready_ammo(&mut tile, stats, active, potential, cheat)?;
                let origin = building_world_center(pos, stats.block);
                aim::turret_position(origin, body, stats, ammo.bullet, delta)
            }),
        };
        let control = &mut store::ensure(&mut tile, stats).control;
        let (x, y) = next
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .unwrap_or(control.aim);
        control.aim = (x, y);
        control.logic_time = 120.;
        // A shootp instruction samples its target once. New commands
        // use a point. Older saves can still carry a live unit identifier.
        tile.logic_control = Some((x, y, f32::from(shooting), -1));
        self.changed();
    }
}
