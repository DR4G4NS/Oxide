//! Authoritative puddle model (SOL-AUDIT P1).
//!
//! Official `mindustry.entities.Puddles` / `PuddleComp` (158.1): liquid
//! leaks deposit into a per-tile puddle with `maxLiquid = 70f`. Puddles
//! evaporate over time (viscosity-dependent), spread to the four neighbors
//! when full, react when liquids mix (flammable + hot -> fire, hot + cold
//! -> steam/amount loss) and disappear at zero.
//!
//! Wire contract (verified against the desktop.jar bytecode, round 73):
//! `mindustry.gen.Puddle` DOES have `writeSync`/`readSync` and IS part of
//! the entity snapshot sync (`Groups.sync`; `NetServer.writeEntitySnapshot`
//! iterates it): classId 13, body `f amount, s liquid.id (null = -1),
//! TypeIO.writeTile (i packed pos), f x, f y`. It also has
//! `serialize()==true` and `afterRead -> Puddles.register`, so the official
//! server ALSO persists puddles in MSAV (`s 1 rev, f amount, s liquid.id,
//! TypeIO.writeTile, f x, f y`). The port emits the same wire in
//! `encode_enemy_entity_snapshots` and `write_msav_entities_region`. The
//! earlier claim "no writeSync, client-only prediction" was false
//! (SOL-AUDIT §11, QA adversarial H2).
//!
//! P1-14: `PuddleComp.update` also pulses every 40 ticks while
//! `amount >= maxLiquid/2` (35): grounded non-hovering units overlapping
//! the puddle rect receive `liquid.effect` for 120 ticks, and a fire is
//! attempted with 50% probability when `liquid.temperature > 0.7` and a building is
//! present. Mix reactions stay in `react_liquids` and are not duplicated.

use crate::state::strategy::sync::{Member, SyncGroup};
use dashmap::DashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;

/// Official `Puddles.maxLiquid` (70f per tile).
pub const PUDDLE_MAX_LIQUID: f32 = 70.0;
/// Official `PuddleComp.updateTime` reset (`updateTime = 40f`).
pub const PUDDLE_EFFECT_INTERVAL: f32 = 40.0;
/// Official `unit.apply(liquid.effect, 60 * 2)`.
pub const PUDDLE_STATUS_DURATION: f32 = 120.0;
/// Official `Fires.baseLifetime`.
pub const FIRE_BASE_LIFETIME: f32 = 1000.0;
/// Official `FireComp.damageDelay`.
pub const FIRE_DAMAGE_DELAY: f32 = 40.0;
/// Official `FireComp.tileDamage`.
pub const FIRE_TILE_DAMAGE: f32 = 1.8;
/// Official `FireComp.unitDamage`.
pub const FIRE_UNIT_DAMAGE: f32 = 3.0;
/// Official burning duration from fire (`60 * 5`).
pub const FIRE_BURNING_DURATION: f32 = 300.0;

/// One puddle's authoritative state on a tile.
#[derive(Debug, Clone, PartialEq)]
pub struct PuddleState {
    /// Stable entity id sent on the wire (classId 13). Official entity ids
    /// come from the global entity counter; the port uses its own per-system
    /// counter so puddle ids never collide with unit ids.
    pub entity_id: i32,
    /// World coordinates may be half-way between the source and receiving tile.
    pub center: (f32, f32),
    pub liquid: i16,
    pub amount: f32,
    /// Incoming amount accepted this tick (official `accepting`).
    pub accepting: f32,
    /// B9: passability mask for the spread pass (bit i set = d4 neighbor i
    /// is `block() == air || liquid.moveThroughBlocks`, official
    /// PuddleComp.update JAR offsets 195-239). Refreshed by the domain
    /// owner (economy) once per world step; standalone puddle tests default
    /// to all-passable.
    pub spread_mask: u8,
    /// Official `PuddleComp.updateTime` (transient, never serialized).
    /// Pulses fire when `amount >= maxLiquid/2` and this is `<= 0`.
    pub update_time: f32,
}

/// Authoritative tile fire spawned by a hot puddle (`Fires.create`).
/// Damage/lifetime/spread follow `FireComp.update`; `entity_id` backs the
/// `Fire.writeSync` entity stream (classId 10, audit H10).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FireState {
    pub center: (f32, f32),
    pub time: f32,
    pub lifetime: f32,
    pub damage_timer: f32,
    /// Only resampled when the damage timer expires.
    pub puddle_flammability: f32,
    /// Official spreadTimer (FireComp): random neighbor ignition cadence.
    pub spread_timer: f32,
    /// Official fireballTimer (FireComp): `Bullets.fireball` emission.
    pub fireball_timer: f32,
    /// Stable sync entity id (shared puddle allocator).
    pub entity_id: i32,
}

impl FireState {
    pub(crate) fn randomize_timers(&mut self, rand: &mut crate::engine::arc_rand::ArcRand) {
        // Generated Fire initializes fields alphabetically, starting with
        // the animation frame even when rendering is disabled.
        rand.below(40);
        self.damage_timer = rand.next_float() * FIRE_DAMAGE_DELAY;
        self.fireball_timer = rand.next_float() * FIRE_FIREBALL_DELAY;
        self.spread_timer = rand.next_float() * FIRE_SPREAD_DELAY;
    }

    pub(crate) fn valid(&self) -> bool {
        self.entity_id >= 0
            && self.entity_id < i32::MAX
            && self.center.0.is_finite()
            && self.center.1.is_finite()
            && self.lifetime > 0.0
            && self.time < self.lifetime
            && [
                self.time,
                self.lifetime,
                self.damage_timer,
                self.fireball_timer,
                self.spread_timer,
                self.puddle_flammability,
            ]
            .into_iter()
            .all(|n| n.is_finite() && n >= 0.0)
    }
}

/// Constants of the official fire model (FireComp.java / Fires.java).
pub const FIRE_SPREAD_DELAY: f32 = 22.0;
pub const FIRE_FIREBALL_DELAY: f32 = 40.0;
pub const FIRE_BALL_BULLET_ID: i16 = 4;

/// P1: puddle service owned by the coordinator; pure domain transitions
/// (deposit/tick) never touch network or DashMap guards of other maps.
pub struct PuddleSystem {
    synced: SyncGroup,
    pub puddles: Arc<DashMap<i32, PuddleState>>,
    /// A hosted world shares its counter with every non-player entity.
    next_entity_id: Arc<AtomicI32>,
    /// Authoritative tile fires (`Fires` / `FireComp`). Kept next to
    /// puddles so `DynamicWorld` constructors stay untouched; fires are
    /// transient and are not part of puddle writeSync.
    pub fires: Arc<DashMap<i32, FireState>>,
}

impl Default for PuddleSystem {
    fn default() -> Self {
        Self {
            synced: SyncGroup::default(),
            puddles: Arc::new(DashMap::new()),
            next_entity_id: Arc::new(AtomicI32::new(100)),
            fires: Arc::new(DashMap::new()),
        }
    }
}

pub(super) fn neighbors(tile: i32) -> [i32; 4] {
    let x = (tile >> 16) as i16;
    let y = tile as i16;
    [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(dx, dy)| {
        (i32::from(x.wrapping_add(dx)) << 16) | i32::from(y.wrapping_add(dy) as u16)
    })
}

/// New fires sample their three timers once. Re-ignition restores lifetime
/// while retaining those timers, and requires oxygen in the current map.
pub(crate) fn ignite(world: &crate::network::world::DynamicWorld, tile: i32) -> bool {
    {
        let rules = world.wave_rules.read();
        if !rules.fires_enabled || rules.env & (1 << 7) == 0 {
            return false;
        }
    }
    let mut state = world.game_state.extras.destruction.lock();
    world.puddles.start_fire(tile, Some(&mut state.rand));
    true
}

impl PuddleSystem {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn in_group(group: &SyncGroup, ids: &Arc<AtomicI32>) -> Self {
        Self {
            synced: group.clone(),
            next_entity_id: ids.clone(),
            ..Default::default()
        }
    }

    pub(crate) fn remove_fire(&self, position: i32) {
        if let Some((_, fire)) = self.fires.remove(&position) {
            self.synced.remove(Member::Fire(fire.entity_id));
        }
    }

    pub(crate) fn remove_puddle(&self, position: i32) {
        if let Some((_, puddle)) = self.puddles.remove(&position) {
            self.synced.remove(Member::Puddle(puddle.entity_id));
        }
    }

    /// Restores a persisted puddle (JSON checkpoint / MSAV read) with its
    /// stable entity id; the allocator advances so future puddles never
    /// reuse the loaded ids.
    pub fn restore(&self, tile: i32, state: PuddleState) {
        self.next_entity_id
            .fetch_max(state.entity_id.saturating_add(1), Ordering::Relaxed);
        let id = state.entity_id;
        if let Some(old) = self.puddles.insert(tile, state) {
            if old.entity_id != id {
                self.synced.remove(Member::Puddle(old.entity_id));
            }
        }
        self.synced.add(Member::Puddle(id));
    }

    pub fn restore_fire(&self, tile: i32, state: FireState) {
        self.next_entity_id
            .fetch_max(state.entity_id.saturating_add(1), Ordering::Relaxed);
        let id = state.entity_id;
        if let Some(old) = self.fires.insert(tile, state) {
            if old.entity_id != id {
                self.synced.remove(Member::Fire(old.entity_id));
            }
        }
        self.synced.add(Member::Fire(id));
    }

    pub(crate) fn fire_snapshot(&self) -> Vec<(i32, FireState)> {
        let mut states: Vec<_> = self
            .fires
            .iter()
            .map(|f| (*f.key(), f.value().clone()))
            .collect();
        states.sort_unstable_by_key(|(pos, _)| *pos);
        states
    }

    pub fn deposit(&self, tile: i32, liquid: i16, amount: f32) -> bool {
        self.deposit_from(tile, tile, liquid, amount)
    }

    /// An initial deposit is visible immediately. Later inflows of the same
    /// liquid contribute their maximum during the next update.
    pub fn deposit_from(&self, tile: i32, source: i32, liquid: i16, amount: f32) -> bool {
        if !amount.is_finite()
            || amount <= 0.0
            || !crate::game::content::liquid_stats(liquid).is_some_and(|s| s.boil_point > 0.0)
        {
            return false;
        }
        self.add_liquid(tile, source, liquid, amount, true)
    }

    pub(super) fn add_liquid(
        &self,
        tile: i32,
        source: i32,
        liquid: i16,
        amount: f32,
        allow_fire: bool,
    ) -> bool {
        use dashmap::mapref::entry::Entry;
        let fire = match self.puddles.entry(tile) {
            Entry::Vacant(entry) => {
                let (x, y) = puddle_world_center(tile);
                let (sx, sy) = puddle_world_center(source);
                let entity_id = self.synced.allocate(&self.next_entity_id);
                self.synced.add(Member::Puddle(entity_id));
                entry.insert(PuddleState {
                    entity_id,
                    center: ((x + sx) * 0.5, (y + sy) * 0.5),
                    liquid,
                    amount: amount.min(PUDDLE_MAX_LIQUID),
                    accepting: 0.0,
                    spread_mask: 0b1111,
                    update_time: 0.0,
                });
                false
            }
            Entry::Occupied(mut entry) => {
                let state = entry.get_mut();
                if state.liquid == liquid {
                    state.accepting = state.accepting.max(amount);
                    false
                } else {
                    let burn = reacts_with_fire(state.liquid, liquid);
                    // The next update resolves depleted and overfull pools.
                    state.amount += react_liquids(state.liquid, liquid, amount);
                    burn
                }
            }
        };
        if fire && allow_fire {
            self.create_fire(tile);
        }
        true
    }

    /// Official `PuddleComp.update`: evaporation `amount -= delta * (1 -
    /// viscosity) / (5 + addSpeed)` (addSpeed 3 while accepting), then the
    /// accepted amount is applied (capped), over-full puddles spread to the
    /// four neighbors and empty puddles are removed. Returns whether any
    /// puddle changed.
    pub fn tick(&self, delta_ticks: f32) -> bool {
        self.tick_with(
            delta_ticks,
            |tile, source, id, amount| self.deposit_from(tile, source, id, amount),
            |_, _, _| {},
        )
    }

    pub(super) fn tick_with(
        &self,
        delta_ticks: f32,
        mut transfer: impl FnMut(i32, i32, i16, f32) -> bool,
        mut update: impl FnMut(i32, i16, &mut std::collections::VecDeque<(i32, i32)>),
    ) -> bool {
        let delta = delta_ticks.max(0.0);
        let mut changed = false;
        // EntityGroup updates run in insertion order. An inflow to a later
        // puddle is processed this frame, including a newly created neighbor.
        let mut order: Vec<_> = self
            .puddles
            .iter()
            .map(|p| (p.entity_id, *p.key()))
            .collect();
        order.sort_unstable();
        let mut pending: std::collections::VecDeque<_> = order.into();
        while let Some((id, tile)) = pending.pop_front() {
            let Some(mut entry) = self.puddles.get_mut(&tile) else {
                continue;
            };
            // Conversion can replace a waiting water puddle at this position.
            if id != entry.entity_id {
                continue;
            }
            let liquid = entry.liquid;
            let denominator = if entry.accepting > 0.0 { 8.0 } else { 5.0 };
            let evaporation = delta * (1.0 - liquid_viscosity(liquid)) / denominator;
            let amount = (entry.amount - evaporation + entry.accepting).min(PUDDLE_MAX_LIQUID);
            entry.accepting = 0.0;
            changed = true;
            if amount <= 0.0 {
                drop(entry);
                self.remove_puddle(tile);
                continue;
            }
            let fraction = ((amount - PUDDLE_MAX_LIQUID / 1.5) / 4.0).clamp(0.0, 0.3 * delta);
            let mask = entry.spread_mask & 15;
            entry.amount = amount - fraction * mask.count_ones() as f32;
            drop(entry);
            if fraction > 0.0 {
                for (index, neighbor) in neighbors(tile).into_iter().enumerate() {
                    if mask & (1 << index) == 0 {
                        continue;
                    }
                    let fresh = !self.puddles.contains_key(&neighbor);
                    if transfer(neighbor, tile, liquid, fraction) && fresh {
                        if let Some(entry) = self.puddles.get(&neighbor) {
                            pending.push_back((entry.entity_id, neighbor));
                        }
                    }
                }
            }
            update(tile, liquid, &mut pending);
        }
        changed
    }

    /// B9: refreshes the per-puddle spread passability mask. Official
    /// `PuddleComp.update` reads `other.block()` live (JAR offsets 195-239);
    /// the puddle service has no world access, so the domain owner
    /// (economy) calls this once per world step, right before `tick`, with
    /// the effective `Tile.block()` lookup. Standalone puddle tests that
    /// never call this keep the default all-passable mask.
    pub fn refresh_spread_masks(&self, passable: impl Fn(i32, i16) -> bool) {
        let jobs: Vec<_> = self.puddles.iter().map(|p| (*p.key(), p.liquid)).collect();
        for (position, liquid) in jobs {
            let mut mask = 0;
            for (index, neighbor) in neighbors(position).into_iter().enumerate() {
                if passable(neighbor, liquid) {
                    mask |= 1 << index;
                }
            }
            if let Some(mut entry) = self.puddles.get_mut(&position) {
                entry.spread_mask = mask;
            }
        }
    }

    /// Removes every puddle (map teardown / game reset).
    pub fn clear(&self) {
        for puddle in self.puddles.iter() {
            self.synced.remove(Member::Puddle(puddle.entity_id));
        }
        for fire in self.fires.iter() {
            self.synced.remove(Member::Fire(fire.entity_id));
        }
        self.puddles.clear();
        self.fires.clear();
    }

    /// Official `Fires.create(tile)`: spawn or refresh lifetime
    /// (refresh resets BOTH time and lifetime per Fires.java).
    pub fn create_fire(&self, tile: i32) {
        self.start_fire(tile, None);
    }

    fn start_fire(&self, tile: i32, rng: Option<&mut crate::engine::arc_rand::ArcRand>) {
        if let Some(mut existing) = self.fires.get_mut(&tile) {
            existing.lifetime = FIRE_BASE_LIFETIME;
            existing.time = 0.0;
            return;
        }
        let mut fire = FireState {
            center: puddle_world_center(tile),
            time: 0.0,
            lifetime: FIRE_BASE_LIFETIME,
            damage_timer: 0.0,
            fireball_timer: 0.0,
            spread_timer: 0.0,
            puddle_flammability: 0.0,
            entity_id: self.allocate_entity_id(),
        };
        if let Some(rand) = rng {
            fire.randomize_timers(rand);
        }
        self.restore_fire(tile, fire);
    }

    /// Shared stable-id allocator for puddles and fires (never collides).
    pub fn allocate_entity_id(&self) -> i32 {
        self.synced.allocate(&self.next_entity_id)
    }

    pub fn has_fire(&self, tile: i32) -> bool {
        self.fires
            .get(&tile)
            .is_some_and(|fire| fire.time < fire.lifetime)
    }
}

/// Pulse collected from `PuddleComp.update` when `amount >= maxLiquid/2`
/// and `updateTime <= 0`. The world owner applies unit status / fire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PuddleEffectPulse {
    pub center: (f32, f32),
    pub tile: i32,
    pub liquid: i16,
    pub amount: f32,
}

impl PuddleSystem {
    /// Advances `updateTime` after evaporation/spread (`PuddleComp.update`
    /// effects-only block). Returns the pulses that fire this step.
    pub fn take_effect_pulses(&self, delta_ticks: f32) -> Vec<PuddleEffectPulse> {
        let delta = delta_ticks.max(0.0);
        let mut pulses = Vec::new();
        for mut entry in self.puddles.iter_mut() {
            if entry.amount >= PUDDLE_MAX_LIQUID / 2.0 && entry.update_time <= 0.0 {
                pulses.push(PuddleEffectPulse {
                    center: entry.center,
                    tile: *entry.key(),
                    liquid: entry.liquid,
                    amount: entry.amount,
                });
                entry.update_time = PUDDLE_EFFECT_INTERVAL;
            }
            entry.update_time -= delta;
        }
        pulses.sort_unstable_by_key(|p| self.puddles.get(&p.tile).map(|e| e.entity_id));
        pulses
    }

    /// Official `Fires.extinguish(tile, intensity)`: shortens life by
    /// `intensity` ticks per call.
    pub fn extinguish_fire(&self, tile: i32, intensity: f32) -> bool {
        let Some(mut fire) = self.fires.get_mut(&tile) else {
            return false;
        };
        fire.time += intensity;
        fire.time < fire.lifetime
    }
}

pub(super) fn reacts_with_fire(dest: i16, liquid: i16) -> bool {
    (liquid_flammability(dest) > 0.3 && liquid_temperature(liquid) > 0.7)
        || (liquid_flammability(liquid) > 0.3 && liquid_temperature(dest) > 0.7)
}

/// Signed change in the existing puddle on contact with another liquid.
pub fn react_liquids(dest: i16, liquid: i16, amount: f32) -> f32 {
    if reacts_with_fire(dest, liquid) {
        0.0
    } else if liquid_temperature(dest) > 0.7 && liquid_temperature(liquid) < 0.55 {
        -0.1 * amount
    } else if liquid_temperature(liquid) > 0.7 && liquid_temperature(dest) < 0.55 {
        -0.7 * amount
    } else if crate::game::content::liquid_stats(dest)
        .is_some_and(|s| s.spread_target == liquid && liquid >= 0)
    {
        // CellLiquid neoplasm converts incoming water.
        amount
    } else {
        0.0
    }
}

fn liquid_viscosity(liquid: i16) -> f32 {
    crate::game::content::liquid_stats(liquid).map_or(0.5, |stats| stats.viscosity)
}

pub(crate) fn liquid_moves_through_blocks(liquid: i16) -> bool {
    crate::game::content::liquid_stats(liquid).is_some_and(|stats| stats.move_through_blocks)
}

pub(crate) fn liquid_flammability(liquid: i16) -> f32 {
    crate::game::content::liquid_stats(liquid).map_or(0.0, |stats| stats.flammability)
}

pub(crate) fn liquid_temperature(liquid: i16) -> f32 {
    crate::game::content::liquid_stats(liquid).map_or(0.5, |stats| stats.temperature)
}

pub fn liquid_status_effect(liquid: i16) -> Option<i16> {
    let status = crate::game::content::liquid_stats(liquid)?.effect;
    (status > 0).then_some(status)
}

/// Official `liquid.temperature > 0.7` gate for `Fires.create` in
/// `PuddleComp.update`. Oil is flammable but not hot, so it does not
/// ignite from this path (mix reactions remain in `react_liquids`).
pub fn liquid_ignites_from_puddle(liquid: i16) -> bool {
    liquid_temperature(liquid) > 0.7
}

/// World-space AABB size of the puddle effect rect
/// (`clamp(amount / (maxLiquid/1.5)) * 10`, centered on the puddle).
pub fn puddle_effect_rect_size(amount: f32) -> f32 {
    (amount / (PUDDLE_MAX_LIQUID / 1.5)).clamp(0.0, 1.0) * 10.0
}

/// Tile center in world units (`Tile.worldx/worldy`).
pub fn puddle_world_center(tile: i32) -> (f32, f32) {
    let x = (tile >> 16) as i16;
    let y = tile as i16;
    (f32::from(x) * 8.0, f32::from(y) * 8.0)
}

pub fn axis_aligned_overlap(ax: f32, ay: f32, asize: f32, bx: f32, by: f32, bsize: f32) -> bool {
    let ahalf = asize * 0.5;
    let bhalf = bsize * 0.5;
    (ax - ahalf) < (bx + bhalf)
        && (ax + ahalf) > (bx - bhalf)
        && (ay - ahalf) < (by + bhalf)
        && (ay + ahalf) > (by - bhalf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deposit_caps_at_max_liquid_and_accepts_same_liquid() {
        let system = PuddleSystem::new();
        assert!(system.deposit((10 << 16) | 20, 0, 30.0));
        let state = system.puddles.get(&((10 << 16) | 20)).unwrap();
        assert_eq!(state.liquid, 0);
        assert_eq!(state.amount, 30.0);
        assert_eq!(state.accepting, 0.0);
        drop(state);
        assert!(system.tick(1.0));
        let state = system.puddles.get(&((10 << 16) | 20)).unwrap();
        assert!(state.amount > 0.0 && state.amount <= 30.0);
        assert_eq!(state.accepting, 0.0);
        drop(state);
        // Deposit beyond the cap: accepting is capped by tick.
        system.deposit((10 << 16) | 20, 0, 500.0);
        assert!(system.tick(1.0));
        let state = system.puddles.get(&((10 << 16) | 20)).unwrap();
        assert!(state.amount <= PUDDLE_MAX_LIQUID + 0.001);
    }

    #[test]
    fn evaporation_removes_empty_puddles_and_heavy_liquids_last() {
        let system = PuddleSystem::new();
        system.deposit((5 << 16) | 5, 0, 10.0); // water viscosity 0.5
        for _ in 0..200 {
            system.tick(1.0);
            if system.puddles.is_empty() {
                break;
            }
        }
        assert!(system.puddles.is_empty(), "water puddle evaporates");
        // Oil has viscosity 0.75, so each tick evaporates only 0.05.
        let oil = PuddleSystem::new();
        oil.deposit((6 << 16) | 6, 2, 10.0);
        for _ in 0..199 {
            oil.tick(1.0);
        }
        assert_eq!(oil.puddles.len(), 1);
        oil.tick(1.0);
        assert!(oil.puddles.is_empty(), "oil puddle evaporates on tick 200");
    }

    #[test]
    fn full_puddles_spread_to_neighbors() {
        let system = PuddleSystem::new();
        system.deposit((10 << 16) | 10, 0, 70.0);
        system.tick(1.0);
        // With initial amount 70 the puddle reaches the spread threshold and
        // deposits into the four orthogonal neighbors.
        let neighbors = [
            (11 << 16) | 10,
            (9 << 16) | 10,
            (10 << 16) | 11,
            (10 << 16) | 9,
        ];
        let mut seen = 0;
        for neighbor in neighbors {
            if system.puddles.get(&neighbor).is_some() {
                seen += 1;
            }
        }
        assert!(seen > 0, "full puddle spreads to neighbors");
    }

    #[test]
    fn spread_only_reaches_passable_neighbors_and_subtracts_from_origin() {
        // B9: PuddleComp.update (JAR offsets 195-255) deposits only into
        // neighbors whose block() == air (or liquid.moveThroughBlocks) and
        // then subtracts deposited * targets from the origin.
        let system = PuddleSystem::new();
        system.deposit((10 << 16) | 10, 0, 70.0);
        // Refresh with a passability function that blocks the west neighbor
        // (a wall) and allows the other three.
        system.refresh_spread_masks(|position, _| position != (9 << 16) | 10);
        system.tick(1.0);
        let origin = system.puddles.get(&((10 << 16) | 10)).unwrap();
        // deposited = min((70 - 46.6667)/4, 0.3*1) = 0.3; three targets.
        assert!(
            (origin.amount - (69.9 - 0.3 * 3.0)).abs() < 0.001,
            "origin loses deposited * targets, got {}",
            origin.amount
        );
        drop(origin);
        assert!(
            system.puddles.get(&((9 << 16) | 10)).is_none(),
            "blocked west neighbor receives no spread"
        );
        for neighbor in [(11 << 16) | 10, (10 << 16) | 11, (10 << 16) | 9] {
            assert!(
                system.puddles.get(&neighbor).is_some(),
                "passable neighbor receives the spread deposit"
            );
        }
        // With all four neighbors passable the origin keeps at least the
        // official floor (amount - 4 * (amount - max/1.5) / 4 = max/1.5).
        let open = PuddleSystem::new();
        open.deposit((30 << 16) | 30, 0, 70.0);
        open.refresh_spread_masks(|_, _| true);
        open.tick(1.0);
        let origin = open.puddles.get(&((30 << 16) | 30)).unwrap();
        assert!(
            (origin.amount - (69.9 - 0.3 * 4.0)).abs() < 0.001,
            "four targets subtract 4 * deposited, got {}",
            origin.amount
        );
        drop(origin);
        // Out-of-bounds neighbors are not passable either: a puddle on the
        // map edge spreads only inward.
        let edge = PuddleSystem::new();
        edge.deposit(0, 0, 70.0);
        edge.refresh_spread_masks(|_, _| false);
        edge.tick(1.0);
        assert_eq!(
            edge.puddles.get(&0).unwrap().amount,
            69.9,
            "a closed tile only loses the evaporated amount"
        );
    }

    #[test]
    fn liquid_reactions_consume_or_reduce() {
        // Flammable oil and hot slag ignite without adding to the pool.
        assert_eq!(react_liquids(2, 1, 10.0), 0.0);
        let system = PuddleSystem::new();
        system.deposit(0, 2, 12.0);
        system.deposit(0, 1, 10.0);
        assert!(system.has_fire(0));
        assert_eq!(system.puddles.get(&0).unwrap().amount, 12.0);
        // Hot + cold: partial loss.
        assert_eq!(react_liquids(1, 0, 10.0), -0.1 * 10.0);
        // Same-ish cold pair: no reaction.
        assert_eq!(react_liquids(0, 3, 10.0), 0.0);
    }

    #[test]
    fn effect_pulses_fire_every_40_ticks_while_amount_is_at_least_half() {
        let system = PuddleSystem::new();
        system.deposit((8 << 16) | 8, 1, 60.0);
        system.tick(1.0);
        let first = system.take_effect_pulses(1.0);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].liquid, 1);
        let mut extra = 0;
        for _ in 0..39 {
            extra += system.take_effect_pulses(1.0).len();
        }
        assert_eq!(extra, 0, "no pulse until 40 ticks");
        assert_eq!(system.take_effect_pulses(1.0).len(), 1);
        assert!(liquid_ignites_from_puddle(1));
        assert!(!liquid_ignites_from_puddle(0));
        assert!(!liquid_ignites_from_puddle(2));
        assert!(!liquid_ignites_from_puddle(3));
    }

    #[test]
    fn empty_puddle_is_removed_and_stops_pulsing() {
        let system = PuddleSystem::new();
        system.deposit((4 << 16) | 4, 0, 2.0);
        system.tick(1.0);
        assert!(system.take_effect_pulses(1.0).is_empty());
        for _ in 0..200 {
            system.tick(1.0);
            if system.puddles.is_empty() {
                break;
            }
        }
        assert!(system.puddles.is_empty());
        assert!(system.take_effect_pulses(1.0).is_empty());
    }

    #[test]
    fn puddle_evaporation_spread_and_sync_match_live_liquids_over_480_ticks() {
        use crate::network::{codec::Writes, wire::write_puddle_sync};
        fn record(system: &PuddleSystem, pos: i32, data: &mut Vec<u8>) {
            let state = system.puddles.get(&pos);
            data.write_bool(state.is_some()).unwrap();
            if let Some(p) = state {
                write_puddle_sync(data, &p, pos, p.center.0, p.center.1).unwrap();
                data.write_f(p.accepting).unwrap();
            }
        }
        let mut data = Vec::new();
        let durations = [100, 167, 200, 100, 334, 167, 100, 0, 0, 0, 0];
        for (liquid, duration) in durations.into_iter().enumerate() {
            let system = PuddleSystem::new();
            let pos = ((liquid as i32 + 6) << 16) | 6;
            system.deposit_from(pos, pos - (1 << 16), liquid as i16, 10.0);
            for tick in 0..=480 {
                if tick > 0 {
                    system.tick(1.0);
                }
                assert_eq!(
                    system.puddles.contains_key(&pos),
                    tick < duration,
                    "liquid {liquid} tick {tick}"
                );
                record(&system, pos, &mut data);
            }
        }
        let system = PuddleSystem::new();
        let pos = (14 << 16) | 14;
        system.deposit(pos, 0, 70.0);
        for tick in 1..=480 {
            if matches!(tick, 80 | 162 | 358 | 361) {
                system.deposit(pos, 0, 8.0);
                system.deposit(pos, 0, 13.0);
            }
            system.tick(1.0);
            for cell in [pos, pos + (1 << 16), pos + 1, pos - (1 << 16), pos - 1] {
                record(&system, cell, &mut data);
            }
            if tick == 1 {
                let east = system.puddles.get(&(pos + (1 << 16))).unwrap();
                assert_eq!(east.center, (116.0, 112.0));
                assert!((east.amount - 0.2).abs() < 1e-5);
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_TERRAIN_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("puddle.bin"), data).unwrap();
        }
    }
}
