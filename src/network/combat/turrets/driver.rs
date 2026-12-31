//! A single firing path for placed and map-loaded turrets on both planets.
//! Take a tile snapshot before searching the world or resolving a hit.
//! The instance check prevents delayed fire from reviving a replaced block.
mod barrels;
mod resources;
mod search;

use crate::game::{
    arc_angle,
    bullet_catalog::{bullet_collision, bullet_stats},
    content::liquid_stats,
    turrets::{turret, OrdnanceStats, TurretStats},
};
use crate::network::{
    buildings::{
        construction::building_world_center,
        turret::{self as store, FireControl, TurretTarget},
    },
    combat::{
        aim::{self, Target},
        guidance,
        mounts::{angle_distance, translate, turn},
        secondary::{Owner, Shot},
        targeting,
    },
    economy::{erekir_heat_at, stored_liquid_amount},
    outbound::FrameEmit,
    units::controller::controlling_session_for_building,
    wire::auth::player_team,
    world::{DynamicTile, DynamicWorld, EnemyUnit, ProjectileHit},
};

type Point = (f32, f32);
type Ammo = &'static OrdnanceStats;

struct Gun<'a> {
    world: &'a DynamicWorld,
    out: &'a dyn FrameEmit,
    tile: DynamicTile,
    stats: &'static TurretStats,
    control: FireControl,
    rotation: f32,
    last_length: f32,
    origin: Point,
    delta: f32,
    scaled: f32,
    efficiency: f32,
    potential: f32,
    cheat: bool,
}

pub(super) enum Phase {
    Delayed(crate::state::weapons::ScheduledBarrel),
    Building(f32),
    Heated { power: f32, heat: f32 },
}

pub(super) fn step(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    tile: DynamicTile,
    delta: f32,
    phase: Phase,
) -> bool {
    let Some(stats) = turret(tile.block) else {
        return false;
    };
    if delta <= 0.0 || !delta.is_finite() {
        return false;
    }
    let origin = building_world_center(tile.position, tile.block);
    drive(world, out, tile, stats, delta, phase, origin).save()
}

/// An airborne turret uses the carrier's position. Its former cell cannot
/// supply heat, manual fire or a replacement building's stored state.
pub(crate) fn carried_turret(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    tile: &mut DynamicTile,
    stats: &'static TurretStats,
    delta: f32,
    center: Point,
) -> (f32, f32) {
    let power = tile.power_stored;
    carried_step(
        world,
        out,
        tile,
        stats,
        delta,
        center,
        Phase::Building(power),
    )
}

pub(super) fn carried_step(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    tile: &mut DynamicTile,
    stats: &'static TurretStats,
    delta: f32,
    center: Point,
    phase: Phase,
) -> (f32, f32) {
    let position = tile.position;
    tile.position = crate::network::economy::payload::EMPTY_TILE;
    let gun = drive(
        world,
        out,
        std::mem::take(tile),
        stats,
        delta,
        phase,
        center,
    );
    let sample = (
        gun.efficiency,
        gun.tile
            .turret
            .as_ref()
            .unwrap()
            .control
            .optional_efficiency,
    );
    *tile = gun.tile;
    tile.position = position;
    sample
}

fn drive<'a>(
    world: &'a DynamicWorld,
    out: &'a dyn FrameEmit,
    mut tile: DynamicTile,
    stats: &'static TurretStats,
    delta: f32,
    phase: Phase,
    origin: Point,
) -> Gun<'a> {
    let cheat = world.wave_rules.read().team_rule(tile.team).cheat;
    let scaled = delta * tile.modifiers.time_scale;
    let state = store::ensure(&mut tile, stats);
    let rotation = state.rotation;
    let last_length = state.last_length;
    let control = std::mem::take(&mut state.control);
    let mut gun = Gun {
        world,
        out,
        tile,
        stats,
        rotation,
        last_length,
        origin,
        delta,
        scaled,
        efficiency: control.efficiency,
        potential: control.potential,
        control,
        cheat,
    };
    match phase {
        Phase::Delayed(r) => gun.delayed(r),
        Phase::Building(power) => gun.update(power, None),
        Phase::Heated { power, heat } => gun.update(power, Some(heat)),
    }
    gun.control.potential = gun.potential;
    gun.control.efficiency = gun.efficiency;
    let state = store::ensure(&mut gun.tile, gun.stats);
    state.rotation = gun.rotation;
    state.last_length = gun.last_length;
    state.control = std::mem::take(&mut gun.control);
    gun
}

impl Gun<'_> {
    fn save(self) -> bool {
        let Some(mut live) = self.world.tiles.get_mut(&self.tile.position) else {
            return false;
        };
        if live.identity() != self.tile.identity()
            || live.team != self.tile.team
            || live.block != self.tile.block
        {
            return false;
        }
        let dirty = live.rotation != self.tile.rotation
            || live.production_progress != self.tile.production_progress
            || live.power_stored != self.tile.power_stored
            || live.ammo_units != self.tile.ammo_units
            || live.stored_item != self.tile.stored_item
            || live.liquid_inventory != self.tile.liquid_inventory
            || live
                .turret
                .as_ref()
                .is_none_or(|t| t.rotation != self.rotation || t.last_length != self.last_length);
        live.rotation = self.tile.rotation;
        live.production_progress = self.tile.production_progress;
        live.turret = self.tile.turret;
        live.power_stored = self.tile.power_stored;
        live.ammo_units = self.tile.ammo_units;
        live.stored_item = self.tile.stored_item;
        live.stored_amount = self.tile.stored_amount;
        live.stored_liquid = self.tile.stored_liquid;
        live.liquid_amount = self.tile.liquid_amount;
        live.liquid_inventory = self.tile.liquid_inventory;
        live.logic_control = self.tile.logic_control;
        dirty
    }

    fn charging(&self) -> bool {
        self.stats.charge > 0.0 && self.control.pending > 0
    }

    fn warm_up(&mut self, manual: Option<Manual>) {
        let c = &mut self.control;
        let s = self.stats;
        c.shooting = manual.map_or(c.target.is_some(), |m| m.shoot);
        let charging = s.charge > 0.0 && c.pending > 0;
        let heat =
            (c.shooting && self.potential > 0.0 && (s.heat <= 0.0 || c.heat > 0.0)) || charging;
        let renew = heat && !manual.is_some_and(|m| m.player);
        let held = c.maintain_warmup(s.warmup_hold, renew, self.delta);
        let active = heat || held;
        let goal = f32::from(active);
        let rate = self.delta * s.warmup_speed * if active { self.efficiency } else { 1.0 };
        if s.linear_warmup {
            c.warmup += (goal - c.warmup).clamp(-rate, rate);
        } else {
            c.warmup += (goal - c.warmup) * rate.clamp(0.0, 1.0);
        }
        c.charge = if charging {
            (c.charge + self.delta / s.charge).min(1.0)
        } else {
            0.0
        };
        c.fired = false;
    }

    fn update(&mut self, power: f32, incoming: Option<f32>) {
        if self.stats.power > 0.0 {
            self.tile.power_stored = power.clamp(0.0, 1.0);
        }
        // Building.rotation stores the previous heading in quarter turns.
        if crate::game::content::block_placement(self.tile.block).rotate {
            self.tile.rotation = ((self.rotation / 90.0 + 0.5).floor() as i32).rem_euclid(4) as u8;
        }
        if self.tile.enabled {
            self.supply(power);
        } else {
            // Disabling consumption leaves the turret update active.
            // Locks, warmup, logic control and existing beams can still
            // change, even when the gun cannot make reload progress.
            self.efficiency = 0.0;
            self.potential = 0.0;
            self.control.optional_efficiency = 0.0;
            if crate::game::content::block_stats(self.tile.block).no_update_disabled {
                return;
            }
        }
        // Direct control suspends automatic target validation. The gun
        // can still run its periodic search in the background.
        let manual = self.manual();
        let mut target = self.control.target.and_then(|id| self.resolve(id));
        if target.is_none() && manual.is_none() {
            self.control.target = None;
        }
        self.warm_up(manual);
        if self.control.logic_time > 0.0 {
            self.control.logic_time -= self.delta;
            if self.control.logic_time <= 0.0 {
                self.tile.logic_control = None;
            }
        }
        if self.stats.heat > 0.0 {
            // Consumption above uses the previous turn's sample.
            self.control.heat =
                incoming.unwrap_or_else(|| erekir_heat_at(self.world, self.tile.position));
        }
        let ammo = self.loaded();
        self.reload(ammo);
        if let Some(a) = ammo {
            let s = self.stats;
            let now = *self.world.game_state.simulation_time.read();
            let period = if self.control.target.is_some() {
                s.switch_interval
            } else {
                s.target_interval
            };
            if now - self.control.last_search >= period || now < self.control.last_search {
                self.control.last_search = now;
                self.control.target = self.acquire(a);
                target = self.control.target.and_then(|id| self.resolve(id));
            }
            // Warmup sees the control mode at the beginning of this
            // turn. A timer expiring above returns the aim to AI now.
            let manual = manual.filter(|m| m.player || self.control.logic_time > 0.);
            if manual.is_none() && target.is_none() {
                self.control.target = None;
            }
            if let Some((point, shoot)) = self.intent(manual, target, a) {
                if manual.is_some_and(|m| m.player) {
                    // Player and processor share one aim point. Releasing
                    // the gun can leave a logic firing request in effect.
                    if let Some((_, _, request, _)) = self.tile.logic_control {
                        self.tile.logic_control = Some((point.0, point.1, request, -1));
                    }
                }
                guidance::aim(self.world, &self.tile, self.control.aim, point);
                self.control.aim = point;
                let angle = arc_angle(point.0 - self.origin.0, point.1 - self.origin.1);
                if s.turn_charging || !self.charging() {
                    let speed = if s.duration > 0.0 || s.continuous {
                        self.efficiency
                    } else {
                        self.potential
                    };
                    let factor = if self.control.beam.is_some() {
                        s.firing_speed
                    } else {
                        1.0
                    };
                    self.rotation = turn(
                        self.rotation,
                        angle,
                        s.rotate_speed * self.scaled * speed * factor,
                    );
                }
                if shoot && angle_distance(self.rotation, angle) < s.cone {
                    self.control.fired = true;
                    let ready = if s.duration > 0.0 {
                        self.control.beam.is_none()
                            && self.tile.production_progress <= 0.0
                            && self.efficiency > 0.0
                    } else if s.continuous {
                        self.control.beam.is_none() && self.potential > 0.0
                    } else {
                        self.tile.production_progress >= s.reload
                    };
                    if ready && !self.charging() && self.control.warmup >= s.min_warmup {
                        self.volley(a);
                        if s.duration > 0.0 {
                            self.tile.production_progress = s.reload;
                        } else if !s.continuous {
                            self.tile.production_progress %= s.reload;
                        }
                    }
                }
            }
        }
        self.follow(ammo.is_some());
        if self.stats.liquid_cost > 0.0 {
            if self.tile.liquid_amount >= self.stats.liquid_cost * 4.0 {
                self.control.active = true;
            } else if self.tile.liquid_amount < self.stats.liquid_cost {
                self.control.active = false;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Manual {
    point: Point,
    unit: i32,
    shoot: bool,
    player: bool,
}
