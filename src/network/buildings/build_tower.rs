//! A build tower owns a stationary builder. Its current plan determines
//! demand, while the potential efficiency also controls an idle builder's
//! ability to start work during the same update.
use super::{
    base::set_liquid,
    construction::{
        active_player_plan, building_world_center, dynamic_at, effective_block, is_construct_block,
        remove_team_plan, work,
    },
    data::BuildingData,
};
use crate::{
    game::{
        arc_angle,
        content::{block_requirements, plan_rotation, plan_rotation_for_version, BLOCK_COUNT},
        turn,
        unit_types::unit_stats,
        within,
    },
    network::{
        codec::{Reads, Writes},
        economy::{building_heal_suppressed, items_for_team, stored_liquid_amount},
        outbound::FrameEmit,
        simulation::units::finish_ai_reconstruction,
        units::{controlling_session_for_building, StatusContainer},
        wire::{auth::player_team, persistence::outbound_typeio_object},
        world::{
            BuilderRef, ControlledUnit, DynamicTile, DynamicWorld, SessionPlayer, UnitBuildPlan,
        },
    },
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Cursor, Error, ErrorKind, Result},
    sync::atomic::Ordering,
};

const BLOCK: i16 = 252;
const BUILDER: i16 = 69;
const NITROGEN: i16 = 9;
const FLOW: f32 = 3. / 60.;
const SCAN: f32 = 15.;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Lead {
    Player(i32),
    Unit(i32),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tower {
    rotation: f32,
    facing: f32,
    warmup: f32,
    efficiency: f32,
    multiplier: f32,
    supplied: bool,
    credit: f32,
    scan: f32,
    #[serde(default)]
    break_scan: f32,
    following: Option<Lead>,
    blueprint: Option<i32>,
    plans: Vec<UnitBuildPlan>,
    updating: bool,
}

impl Default for Tower {
    fn default() -> Self {
        Self {
            rotation: 90.,
            facing: 90.,
            warmup: 0.,
            efficiency: 0.,
            multiplier: 1.,
            supplied: false,
            credit: 0.,
            scan: 0.,
            break_scan: 0.,
            following: None,
            blueprint: None,
            plans: Vec::new(),
            updating: true,
        }
    }
}

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid build tower queue")
}

fn plan_valid(p: &UnitBuildPlan) -> bool {
    if p.breaking {
        return true;
    }
    // In 160.5 a saved rotating plan can carry any byte. Placement
    // reduces the direction to a quadrant when work begins.
    if p.block <= 0 || p.block as usize >= BLOCK_COUNT {
        return false;
    }
    if p.config.is_empty() {
        return true;
    }
    let mut input = Cursor::new(p.config.as_slice());
    crate::network::decoders::skip_typeio_object(&mut input, 0).is_ok()
        && input.position() as usize == p.config.len()
}

impl Tower {
    pub(crate) fn valid(&self, id: i16) -> bool {
        id == BLOCK
            && self.rotation.is_finite()
            && self.facing.is_finite()
            && (0.0..=1.0).contains(&self.warmup)
            && (0.0..=1.0).contains(&self.efficiency)
            && self.multiplier.is_finite()
            && self.multiplier >= 0.
            && self.credit.is_finite()
            && self.credit <= 10.
            && self.scan.is_finite()
            && self.break_scan.is_finite()
            && self.plans.len() <= i16::MAX as usize
            && self.plans.iter().all(plan_valid)
    }

    fn get(tile: &DynamicTile) -> Option<&Self> {
        match tile.building_data.as_deref() {
            Some(BuildingData::BuildTower(t)) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn store(self, tile: &mut DynamicTile) {
        match tile.building_data.as_deref_mut() {
            Some(BuildingData::BuildTower(t)) => *t = self,
            _ => tile.building_data = Some(Box::new(BuildingData::BuildTower(self))),
        }
    }
}

pub(crate) fn plan_position(t: &DynamicTile) -> Option<i32> {
    Tower::get(t)?.plans.first().map(|p| p.position)
}

pub(crate) fn sample(t: &DynamicTile) -> f32 {
    Tower::get(t).map_or(0., |s| s.efficiency)
}
pub(crate) fn multiplier(t: &DynamicTile) -> f32 {
    if !t.enabled {
        return 0.;
    }
    Tower::get(t).map_or(0., |s| s.multiplier)
}

pub(crate) fn supplied(t: &DynamicTile, dt: f32) -> bool {
    Tower::get(t).map_or_else(
        || stored_liquid_amount(t, NITROGEN) > FLOW * dt * 1e-7,
        |s| s.supplied,
    )
}

pub(crate) fn requests_power(w: &DynamicWorld, t: &DynamicTile) -> bool {
    Tower::get(t).is_some_and(|s| s.supplied && !s.plans.is_empty())
        && !building_heal_suppressed(w, t.position, t.block)
}

pub(crate) fn pilot(w: &DynamicWorld, pos: i32, p: &SessionPlayer) -> Option<DynamicTile> {
    if p.controlled_unit != ControlledUnit::Building(pos) {
        return None;
    }
    let tile = w.tiles.get(&pos)?.clone();
    (tile.block == BLOCK
        && tile.health > 0.
        && tile.team == player_team(w, p)
        && controlling_session_for_building(w, pos).is_some_and(|actor| actor.id == p.id))
    .then_some(tile)
}

pub(crate) fn receive(
    w: &DynamicWorld,
    pos: i32,
    p: &SessionPlayer,
    plans: &[UnitBuildPlan],
    updating: bool,
) {
    let Some(snapshot) = pilot(w, pos, p) else {
        return;
    };
    let mut tower = Tower::get(&snapshot).cloned().unwrap_or_default();
    tower.plans = plans
        .iter()
        .filter(|plan| plan.position != pos)
        .cloned()
        .collect();
    tower.updating = updating;
    tower.blueprint = None;
    tower.following = None;
    if let Some(mut t) = w
        .tiles
        .get_mut(&pos)
        .filter(|t| t.identity() == snapshot.identity())
    {
        tower.store(&mut t);
    }
}

/// TypeIO.writePlans has a signed short count, distinct from writePlansQueue
/// on a normal unit. A breaking plan stops after the packed position.
pub(crate) fn write(out: &mut Vec<u8>, tile: &DynamicTile) -> Result<()> {
    let s = Tower::get(tile);
    out.write_f(s.map_or(90., |t| t.rotation))?;
    let plans = s.map_or(&[][..], |t| t.plans.as_slice());
    out.write_s(i16::try_from(plans.len()).map_err(|_| invalid())?)?;
    for p in plans {
        out.write_bool(p.breaking)?;
        out.write_i(p.position)?;
        if !p.breaking {
            out.write_s(p.block)?;
            out.write_b(p.rotation)?;
            out.write_bool(true)?;
            out.extend_from_slice(&outbound_typeio_object(&p.config));
        }
    }
    Ok(())
}

pub(crate) fn read(
    tile: &mut DynamicTile,
    bytes: &[u8],
    ids: &crate::engine::world_stream::entity_content::EntityContent,
) -> Result<()> {
    let mut input = Cursor::new(bytes);
    let tower = read_embedded(&mut input, ids)?;
    if input.position() != bytes.len() as u64 {
        return Err(invalid());
    }
    tower.store(tile);
    Ok(())
}

pub(crate) fn read_embedded(
    input: &mut Cursor<&[u8]>,
    ids: &crate::engine::world_stream::entity_content::EntityContent,
) -> Result<Tower> {
    let remaining = input
        .get_ref()
        .len()
        .saturating_sub(input.position() as usize);
    let rotation = input.read_f()?;
    let count = input.read_s()?;
    if count < 0 || count as usize > remaining.saturating_sub(6) / 5 || !rotation.is_finite() {
        return Err(invalid());
    }
    let mut plans = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let breaking = match input.read_b()? {
            0 => false,
            1 => true,
            _ => return Err(invalid()),
        };
        let position = input.read_i()?;
        let mut p = UnitBuildPlan {
            position,
            breaking,
            ..Default::default()
        };
        if !breaking {
            p.block = ids.block(input.read_s()?)?;
            p.rotation = plan_rotation_for_version(p.block, input.read_b()?, ids.profile);
            let has_config = input.read_b()? == 1;
            let config = crate::engine::typeio::read_saved_object(input, ids)?;
            if has_config {
                p.config = config;
            }
            if !plan_valid(&p) {
                return Err(invalid());
            }
        }
        plans.push(p);
    }
    Ok(Tower {
        rotation,
        facing: rotation,
        plans,
        ..Default::default()
    })
}

fn center(t: &DynamicTile) -> (f32, f32) {
    building_world_center(t.position, t.block)
}
fn nearby(t: &DynamicTile, x: f32, y: f32, range: f32) -> bool {
    let (cx, cy) = center(t);
    within(cx, cy, x, y, range)
}

fn queued(w: &DynamicWorld, team: u8, pos: i32) -> bool {
    w.team_build_plans
        .read()
        .teams
        .iter()
        .find(|q| q.team == i32::from(team))
        .is_some_and(|q| {
            q.plans
                .iter()
                .any(|b| i32::from(b.x) == pos >> 16 && b.y == pos as i16)
        })
}

fn blueprint(w: &DynamicWorld, t: &DynamicTile, range: f32) -> Option<UnitBuildPlan> {
    let plans = w
        .team_build_plans
        .read()
        .teams
        .iter()
        .find(|q| q.team == i32::from(t.team) && !q.plans.is_empty())?
        .plans
        .clone();
    let (unlimited, cost) = {
        let r = w.wave_rules.read();
        (
            r.infinite_resources
                || r.team_rule(t.team).infinite_resources
                || w.game_state.infinite_resources.load(Ordering::Relaxed),
            r.build_cost_multiplier,
        )
    };
    let stock = if unlimited {
        Vec::new()
    } else {
        items_for_team(w, t.team)
    };
    for b in plans {
        if !nearby(t, f32::from(b.x) * 8., f32::from(b.y) * 8., range) {
            continue;
        }
        let pos = (i32::from(b.x) << 16) | i32::from(b.y as u16);
        if pos == t.position
            || w.pending_builds.contains_key(&pos)
            || w.pending_breaks.contains_key(&pos)
            || dynamic_at(w, pos).is_some_and(|tile| is_construct_block(tile.block))
        {
            continue;
        }
        let p = UnitBuildPlan {
            breaking: false,
            position: pos,
            block: b.block,
            rotation: plan_rotation(b.block, b.rotation as u8),
            config: b.config.clone(),
        };
        if !plan_valid(&p)
            || !work::valid(w, t.team, &p)
            || work::occupied_by_ground_unit(w, pos, p.block)
        {
            continue;
        }
        if !unlimited
            && !block_requirements(b.block).iter().all(|&(item, n)| {
                stock.get(item).copied().unwrap_or(0) >= (n as f32 * cost).round() as i32
            })
        {
            continue;
        }
        let mut queues = w.team_build_plans.write();
        let q = queues
            .teams
            .iter_mut()
            .find(|q| q.team == i32::from(t.team))?;
        let index = q.plans.iter().position(|it| *it == b)?;
        let next = q.plans.remove(index);
        q.plans.push(next);
        return Some(p);
    }
    None
}

fn lead_plan(w: &DynamicWorld, t: &DynamicTile, id: Lead) -> Option<(f32, f32, UnitBuildPlan)> {
    match id {
        Lead::Player(id) => {
            let session = w.player_sessions.get(&id)?.clone();
            if session.controlled_unit != ControlledUnit::Core {
                return None;
            }
            Some((
                session.x,
                session.y,
                active_player_plan(w, t.team, &session)?,
            ))
        }
        Lead::Unit(id) => {
            let u = w.enemies.get(&id)?.clone();
            if u.team != t.team || u.health <= 0. || !u.update_building {
                return None;
            }
            let plan = u.build_plans.first()?;
            let stats = unit_stats(u.unit_type)?;
            let block = if plan.breaking {
                effective_block(w, plan.position)
            } else {
                plan.block
            };
            let (x, y) = building_world_center(plan.position, block);
            if stats.build_speed <= 0.
                || u.status_aggregate().build_speed <= 0.
                || (!work::unrestricted(w) && !within(u.x, u.y, x, y, stats.build_range))
            {
                return None;
            }
            Some((u.x, u.y, plan.clone()))
        }
    }
}

fn follow(w: &DynamicWorld, t: &DynamicTile, range: f32) -> Option<Lead> {
    let mut players: Vec<_> = w.player_sessions.iter().map(|p| *p.key()).collect();
    players.sort_unstable();
    players
        .into_iter()
        .map(Lead::Player)
        .chain(w.active_unit_ids().into_iter().map(Lead::Unit))
        .find(|&lead| {
            let Some((x, y, p)) = lead_plan(w, t, lead) else {
                return false;
            };
            if !nearby(t, x, y, range) {
                return false;
            }
            dynamic_at(w, p.position).is_some_and(|site| {
                let (sx, sy) = center(&site);
                is_construct_block(site.block) && nearby(t, sx, sy, range)
            })
        })
}

impl Tower {
    /// A pilot can dismantle a site that was being rebuilt. The tower
    /// checks for this conflict every 30 ticks, independently of acquisition.
    fn cancelled(&mut self, w: &DynamicWorld, t: &DynamicTile) -> bool {
        let Some(plan) = self
            .plans
            .first()
            .filter(|p| !p.breaking && self.following.is_none())
        else {
            return false;
        };
        let now = *w.game_state.simulation_time.read();
        if now >= self.break_scan && now - self.break_scan < 30. {
            return false;
        }
        self.break_scan = now;
        let pos = plan.position;
        let players: Vec<_> = w.player_sessions.iter().map(|s| s.clone()).collect();
        if !players.iter().any(|s| {
            active_player_plan(w, t.team, s).is_some_and(|p| p.breaking && p.position == pos)
        }) {
            return false;
        }
        self.plans.remove(0);
        self.blueprint = None;
        remove_team_plan(w, t.team, (pos >> 16) as i16, pos as i16);
        true
    }

    fn select(&mut self, w: &DynamicWorld, t: &DynamicTile, range: f32) {
        if let Some(id) = self.following {
            self.plans.clear();
            self.blueprint = None;
            if let Some((_, _, p)) = lead_plan(w, t, id) {
                self.plans.push(p);
            } else {
                self.following = None;
            }
        } else if let Some(p) = self.plans.first() {
            let keep = self.blueprint.is_none_or(|pos| queued(w, t.team, pos))
                && (if p.breaking {
                    dynamic_at(w, p.position).is_some_and(|v| v.team == t.team && v.block != 0)
                } else {
                    work::valid(w, t.team, p)
                });
            if !keep {
                self.plans.remove(0);
                self.blueprint = None;
            }
        } else {
            let now = *w.game_state.simulation_time.read();
            if now >= self.scan && now - self.scan < SCAN {
                return;
            }
            self.scan = now;
            if let Some(p) = blueprint(w, t, range) {
                // The team queue rotates even when the embedded builder
                // lacks power. Only a working builder accepts the order.
                if self.multiplier > 0. {
                    self.blueprint = Some(p.position);
                    self.plans.push(p);
                }
            } else {
                self.following = follow(w, t, range);
            }
        }
    }

    fn build(
        &mut self,
        w: &DynamicWorld,
        out: &dyn FrameEmit,
        t: &DynamicTile,
        dt: f32,
        speed: f32,
        range: f32,
    ) -> bool {
        if self.multiplier <= 0. || !self.updating {
            return false;
        }
        self.credit = (self.credit + dt).clamp(0., 10.);
        let unlimited = work::unrestricted(w);
        if !unlimited
            && !w.wave_rules.read().team_rule(t.team).infinite_resources
            && !w.cores.contains_key(&t.team)
        {
            return false;
        }
        let worker = work::Worker {
            id: BuilderRef::Building(t.position),
            multiplier: self.multiplier,
            team: t.team,
        };
        let mut changed = false;
        while self.credit >= 1. && !self.plans.is_empty() {
            self.credit -= 1.;
            let plan = &self.plans[0];
            let x = (plan.position >> 16) as f32 * 8.;
            let y = f32::from(plan.position as i16) * 8.;
            if !unlimited && !nearby(t, x, y, range) {
                continue;
            }
            match work::contribute(w, out, worker, plan, speed) {
                work::Progress::Blocked => (),
                work::Progress::Building => changed = true,
                work::Progress::Instant => {
                    self.plans.remove(0);
                    self.blueprint = None;
                    changed = true;
                }
                work::Progress::Invalid => {
                    self.plans.remove(0);
                    self.blueprint = None;
                }
                work::Progress::Finished(site) => {
                    changed |= finish_ai_reconstruction(w, out, worker.id, site);
                }
            }
        }
        changed
    }
}

pub(super) fn live_turn(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: &DynamicTile,
    dt: f32,
    power: f32,
) -> bool {
    let controller = controlling_session_for_building(w, t.position);
    let mut changed = tick(w, out, t, dt, power, controller.is_some());
    if let Some(pilot) = controller {
        changed |= super::construction::player_turn(w, out, &pilot, dt);
    }
    changed
}

fn tick(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: &DynamicTile,
    dt: f32,
    power: f32,
    controlled: bool,
) -> bool {
    let Some(stats) = unit_stats(BUILDER) else {
        return false;
    };
    let mut s = Tower::get(t).cloned().unwrap_or_default();
    let suppressed = building_heal_suppressed(w, t.position, t.block);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let before = stored_liquid_amount(t, NITROGEN);
    let delta = dt * t.modifiers.time_scale;
    let fuel = if delta <= 1e-8 {
        0.
    } else {
        (before / (FLOW * delta)).min(1.)
    };
    s.supplied = cheat || (t.enabled && fuel > 1e-7);
    let potential = if !t.enabled || suppressed {
        0.
    } else if cheat {
        1.
    } else {
        power.clamp(0., 1.).min(fuel)
    };
    s.efficiency = if s.plans.is_empty() { 0. } else { potential };
    let after = if cheat {
        before
    } else {
        (before - FLOW * (s.efficiency * delta)).max(0.)
    };
    let (x, y) = center(t);
    let mut goal = 0.;
    s.rotation = s.facing;
    if let Some(p) = s.plans.first().filter(|_| s.updating) {
        let (gx, gy) = building_world_center(p.position, p.block);
        if work::unrestricted(w) || within(x, y, gx, gy, stats.build_range) {
            s.facing = turn(
                s.facing,
                arc_angle(gx - x, gy - y),
                stats.rotate_speed * dt * s.multiplier,
            );
            goal = s.efficiency;
        }
    }
    s.warmup += (goal - s.warmup) * (0.1 * dt).clamp(0., 1.);
    s.multiplier = potential * t.modifiers.time_scale;
    let mut changed = before != after;
    if controlled {
        // The player queue owns work credit while possessed.
        s.following = None;
        s.blueprint = None;
    } else {
        s.updating = true;
        if !s.cancelled(w, t) {
            s.select(w, t, stats.build_range);
            s.plans.retain(|p| p.position != t.position);
            changed |= s.build(w, out, t, dt, stats.build_speed, stats.build_range);
        }
    }
    changed |=
        Tower::get(t).is_none_or(|prev| prev.plans != s.plans || prev.rotation != s.rotation);
    if let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.identity() == t.identity())
    {
        if before != after {
            set_liquid(&mut live, NITROGEN, after);
        }
        live.modifiers.power_ready = Some(s.supplied);
        s.store(&mut live);
    }
    changed
}

#[cfg(test)]
pub(crate) fn advance(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let mut keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|b| b.block == BLOCK)
        .map(|t| (t.generation, t.position))
        .collect();
    keys.sort_unstable();
    let mut changed = false;
    for (_, key) in keys {
        let snapshot = w.tiles.get(&key).map(|t| t.clone());
        if let Some(t) = snapshot {
            changed |= tick(
                w,
                out,
                &t,
                dt.max(0.),
                power.get(&key).copied().unwrap_or(0.),
                controlling_session_for_building(w, t.position).is_some(),
            );
        }
    }
    changed
}
