//! Turret subclass state shared by item delivery, combat, saves and snapshots.
//! Ammunition is an ordered stack, independent of the building's ItemModule.
use crate::engine::world_stream::entity_content::EntityContent;
use crate::game::turrets::{ammunition, turret, OrdnanceStats, TurretStats};
use crate::network::{
    codec::{Reads, Writes},
    world::DynamicTile,
};
use std::io::{Cursor, Error, ErrorKind, Result};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TurretState {
    pub rotation: f32,
    pub last_length: f32,
    pub magazine: Vec<(i16, i16)>,
    #[serde(default)]
    pub(crate) control: FireControl,
}

impl Default for TurretState {
    fn default() -> Self {
        Self {
            rotation: 90.0,
            last_length: 0.0,
            magazine: Vec::new(),
            control: FireControl::default(),
        }
    }
}

/// Native saves keep the loading angle, counter, ammunition and beam length.
/// Locks, delayed shots and emitter ownership belong to this instance.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub(crate) struct FireControl {
    pub aim: (f32, f32),
    #[serde(default, skip_serializing_if = "skip_target")]
    pub target: Option<TurretTarget>,
    pub threat: Option<i32>,
    pub last_search: f32,
    pub phase: usize,
    pub shots: i32,
    pub warmup: f32,
    /// Ticks for existing checkpoints. The fractional clock retains
    /// the rounding at the final active turn across a save.
    pub hold: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_fraction: Option<f32>,
    pub charge: f32,
    pub shooting: bool,
    pub fired: bool,
    pub active: bool,
    pub heat: f32,
    pub potential: f32,
    pub efficiency: f32,
    pub optional_efficiency: f32,
    pub logic_time: f32,
    // Recount the delayed shots that still belong to this building.
    #[serde(skip)]
    pub pending: usize,
    pub beam: Option<Beam>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TurretTarget {
    Body(crate::network::world::ProjectileHit),
    Fire(i32),
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub(crate) struct Beam {
    pub id: i32,
    pub time: f32,
    pub offset: (f32, f32),
    pub angle: f32,
    #[serde(with = "crate::game::turrets::ammo_id")]
    pub ammo: &'static OrdnanceStats,
}

fn skip_target(t: &Option<TurretTarget>) -> bool {
    matches!(
        t,
        None | Some(TurretTarget::Body(
            crate::network::world::ProjectileHit::Player(_)
        ))
    )
}

impl FireControl {
    pub(crate) fn maintain_warmup(&mut self, duration: f32, reset: bool, delta: f32) -> bool {
        if duration <= 0. {
            self.hold = 0.;
            self.hold_fraction = None;
            return false;
        }
        let remaining = if reset {
            1.
        } else {
            self.hold_fraction
                .unwrap_or_else(|| (self.hold / duration).clamp(0., 1.))
        };
        let next = (remaining - delta / duration).max(0.);
        self.hold_fraction = (next > 0.).then_some(next);
        self.hold = next * duration;
        remaining > 0.
    }

    fn valid(&self, block: i16) -> bool {
        let stats = turret(block);
        self.phase < stats.map_or(1, |s| s.phases)
            && (0.0..=1.0).contains(&self.warmup)
            && (0.0..=1.0).contains(&self.charge)
            && self.hold_fraction.is_none_or(|f| {
                (0.0..=1.0).contains(&f)
                    && stats.is_some_and(|s| s.warmup_hold > 0. && self.hold == f * s.warmup_hold)
            })
            && [
                self.aim.0,
                self.aim.1,
                self.last_search,
                self.hold,
                self.heat,
                self.potential,
                self.efficiency,
                self.optional_efficiency,
                self.logic_time,
            ]
            .into_iter()
            .all(f32::is_finite)
            && self.target.is_none_or(|t| !skip_target(&Some(t)))
            && self.beam.is_none_or(|b| {
                stats.is_some_and(|s| s.continuous || s.duration > 0.)
                    && b.id > 0
                    && b.ammo.block == block
                    && [b.time, b.offset.0, b.offset.1, b.angle]
                        .into_iter()
                        .all(f32::is_finite)
            })
    }
}

pub(crate) fn revision(stats: &TurretStats) -> u8 {
    crate::game::content::block_stats(stats.block).revision
}

pub(crate) fn item_ammo(block: i16, item: i16) -> Option<&'static OrdnanceStats> {
    ammunition(block)
        .iter()
        .find(|a| a.item >= 0 && a.item == item)
}

/// Resolve the top usable ammunition for a weapon update or an
/// immediate logic aim. Both paths may select a new magazine entry.
pub(crate) fn ready_ammo(
    tile: &mut DynamicTile,
    s: &TurretStats,
    active: bool,
    potential: f32,
    cheat: bool,
) -> Option<&'static OrdnanceStats> {
    if s.item_turret() {
        let ready = select(tile, s);
        if (ready || cheat) && potential > 0.0 {
            item_ammo(s.block, tile.stored_item)
        } else {
            None
        }
    } else if s.liquid_turret() {
        ready_liquid(tile, s, active)
    } else if !s.continuous || potential > 0.0 {
        ammunition(s.block).first()
    } else {
        None
    }
}

pub(crate) fn ready_liquid(
    tile: &DynamicTile,
    stats: &TurretStats,
    active: bool,
) -> Option<&'static OrdnanceStats> {
    let a = liquid_ammo(stats.block, tile.stored_liquid)?;
    let ready = if stats.continuous {
        active && tile.liquid_amount > 0.
    } else {
        tile.liquid_amount >= 1. / a.multiplier
    };
    ready.then_some(a)
}

pub(crate) fn liquid_ammo(block: i16, liquid: i16) -> Option<&'static OrdnanceStats> {
    ammunition(block)
        .iter()
        .find(|a| a.liquid >= 0 && a.liquid == liquid)
}

/// A liquid weapon can switch when at most one shot of the current
/// liquid remains. The residue stays in its own LiquidModule slot.
pub(crate) fn accepts_liquid(tile: &DynamicTile, stats: &TurretStats, id: i16) -> bool {
    let block = crate::game::content::block_stats(tile.block);
    if !block.has_liquids || crate::game::content::liquid_stats(id).is_none() {
        return false;
    }
    if !stats.liquid_turret() {
        return block.liquid_filter & (1u32 << id) != 0;
    }
    liquid_ammo(tile.block, id).is_some()
        && (tile.stored_liquid == id
            || liquid_ammo(tile.block, tile.stored_liquid)
                .is_none_or(|old| tile.liquid_amount <= 1.0 / old.multiplier + 0.001))
}

pub(crate) use super::base::set_liquid;

pub(crate) fn deliver_liquid(
    tile: &mut DynamicTile,
    stats: &TurretStats,
    id: i16,
    amount: f32,
) -> f32 {
    if !accepts_liquid(tile, stats, id) {
        return 0.0;
    }
    let current = crate::network::economy::stored_liquid_amount(tile, id);
    let capacity = crate::game::content::block_stats(tile.block).liquid_capacity;
    let accepted = amount.max(0.0).min((capacity - current).max(0.0));
    if accepted > 0.0 {
        set_liquid(tile, id, current + accepted);
    }
    accepted
}

fn legacy(tile: &DynamicTile, stats: &TurretStats) -> TurretState {
    let mut state = TurretState::default();
    if stats.continuous {
        state.last_length = f32::from(crate::game::content::block_size(tile.block)) * 4.0;
    }
    if tile.ammo_units >= 1.0 && item_ammo(tile.block, tile.stored_item).is_some() {
        state.magazine.push((
            tile.stored_item,
            (tile.ammo_units as i16).min(stats.max_ammo),
        ));
    }
    state
}

pub(crate) fn coolant(tile: &DynamicTile, s: &TurretStats) -> Option<i16> {
    let filter = crate::game::content::block_stats(s.block).liquid_filter;
    let allowed = |id: i16| (0..32).contains(&id) && id != s.fuel && filter & (1u32 << id) != 0;
    if allowed(tile.stored_liquid) && tile.liquid_amount > 0.0 {
        Some(tile.stored_liquid)
    } else if let Some(&(l, _)) = tile
        .liquid_inventory
        .iter()
        .find(|&&(id, n)| n > 0.0 && allowed(id))
    {
        Some(l)
    } else {
        None
    }
}

pub(crate) struct Consumption {
    pub potential: f32,
    pub efficiency: f32,
    pub optional: f32,
    pub rate: f32,
}

/// A live firing tick and a first inspection of a legacy turret use the
/// same ammunition, power, coolant and trigger predicates.
pub(crate) fn consumption(
    tile: &DynamicTile,
    s: &TurretStats,
    c: &FireControl,
    power: f32,
    scaled: f32,
    cheat: bool,
) -> Consumption {
    use crate::network::economy::stored_liquid_amount;
    let fallback;
    let top = if let Some(state) = tile.turret.as_ref() {
        state.magazine.last()
    } else {
        fallback = legacy(tile, s);
        fallback.magazine.last()
    };
    let needs = if s.continuous {
        c.shooting && (s.liquid_cost == 0.0 || c.active)
    } else if s.duration > 0.0 {
        c.shooting || c.fired || c.beam.is_some() || c.target.is_some()
    } else {
        c.shooting || tile.production_progress < s.reload
    };
    let mut available = if s.power > 0.0 {
        power.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if s.item_turret() && top.is_none_or(|e| e.1 < s.ammo_per_shot) {
        available = 0.0;
    }
    let liquid = tile.stored_liquid;
    let mut rate = 0.0;
    if s.liquid_turret() {
        if let Some(a) = liquid_ammo(s.block, liquid) {
            rate = s.liquid_cost / a.multiplier;
            let amount = if rate > 0.0 { rate } else { 1.0 };
            available = available.min(tile.liquid_amount / (amount * scaled).max(1e-8));
        } else {
            available = 0.0;
        }
    }
    if s.fuel >= 0 {
        available =
            available.min(stored_liquid_amount(tile, s.fuel) / (s.fuel_amount * scaled).max(1e-8));
    }
    let potential = if cheat { 1.0 } else { available };
    let mut efficiency = if needs { potential } else { 0.0 };
    // Building records optional inputs before heat multiplies work speed.
    let optional = if cheat || s.coolant <= 0.0 {
        efficiency
    } else {
        coolant(tile, s).map_or(0.0, |id| {
            efficiency.min(stored_liquid_amount(tile, id) / (s.coolant * scaled).max(1e-8))
        })
    };
    if s.heat > 0.0 {
        efficiency *= (c.heat / s.heat).clamp(f32::from(cheat), s.max_heat);
    }

    Consumption {
        potential,
        efficiency,
        optional,
        rate,
    }
}

pub(crate) fn ensure<'a>(tile: &'a mut DynamicTile, stats: &TurretStats) -> &'a mut TurretState {
    if tile.turret.is_none() {
        tile.turret = Some(Box::new(legacy(tile, stats)));
    }
    tile.turret.as_deref_mut().unwrap()
}

fn mirror(tile: &mut DynamicTile) {
    let stack = &tile.turret.as_ref().unwrap().magazine;
    tile.ammo_units = stack.iter().map(|&(_, n)| i32::from(n)).sum::<i32>() as f32;
    (tile.stored_item, tile.stored_amount) = stack
        .last()
        .and_then(|&(item, n)| {
            item_ammo(tile.block, item).map(|a| (item, (f32::from(n) / a.multiplier).ceil() as i32))
        })
        .unwrap_or((-1, 0));
}

/// The compact base-map record stores items, not an ItemTurret magazine.
/// Convert once, whether the first update is firing or a team switch.
pub(crate) fn restore_base_ammo(tile: &mut DynamicTile, inventory: &[(i16, i32)]) {
    for &(item, n) in inventory {
        for _ in 0..n {
            if !insert(tile, item) {
                break;
            }
        }
    }
    if inventory.is_empty() {
        // The legacy format lacks the subclass tail. Preserve its single
        // default ammunition delivery without inventing an infinite supply.
        if let Some(a) = crate::game::turrets::ammunition(tile.block)
            .first()
            .filter(|a| a.item >= 0)
        {
            insert(tile, a.item);
        }
    }
}

pub(crate) fn insert(tile: &mut DynamicTile, item: i16) -> bool {
    let Some(stats) = turret(tile.block) else {
        return false;
    };
    let Some(ammo) = item_ammo(tile.block, item) else {
        return false;
    };
    if tile.ammo_units + ammo.multiplier > f32::from(stats.max_ammo) {
        return false;
    }
    let rounds = ammo.multiplier as i16;
    let stack = &mut ensure(tile, stats).magazine;
    if let Some(idx) = stack.iter().position(|s| s.0 == item) {
        let top = stack.len() - 1;
        stack[idx].1 += rounds;
        stack.swap(idx, top);
    } else {
        stack.push((item, rounds));
    }
    mirror(tile);
    true
}

/// A depleted top entry can still be useful after another delivery.
/// Preserve it and select the first lower entry that can cover a shot.
pub(crate) fn select(tile: &mut DynamicTile, stats: &TurretStats) -> bool {
    let stack = &mut ensure(tile, stats).magazine;
    if stack.last().is_some_and(|s| s.1 >= stats.ammo_per_shot) {
        return true;
    }
    let Some(i) = stack.iter().position(|s| s.1 >= stats.ammo_per_shot) else {
        return false;
    };
    let top = stack.len() - 1;
    stack.swap(i, top);
    mirror(tile);
    true
}

pub(crate) fn take(tile: &mut DynamicTile, stats: &TurretStats) -> bool {
    if !select(tile, stats) {
        return false;
    }
    let stack = &mut tile.turret.as_deref_mut().unwrap().magazine;
    let head = stack.last_mut().unwrap();
    head.1 -= stats.ammo_per_shot;
    if head.1 == 0 {
        stack.pop();
    }
    mirror(tile);
    true
}

fn valid(state: &TurretState, stats: &TurretStats) -> bool {
    let mut sum = 0;
    state.rotation.is_finite()
        && state.last_length.is_finite()
        && state.last_length >= 0.0
        && state.magazine.len() <= ammunition(stats.block).len()
        && state
            .magazine
            .iter()
            .enumerate()
            .all(|(index, &(item, n))| {
                sum += i32::from(n);
                n > 0
                    && sum <= i32::from(stats.max_ammo)
                    && item_ammo(stats.block, item).is_some()
                    && !state.magazine[..index].iter().any(|s| s.0 == item)
            })
}

pub(crate) fn restore(tile: &mut DynamicTile) -> bool {
    let Some(state) = tile.turret.as_ref() else {
        return true;
    };
    if !state.control.valid(tile.block) {
        return false;
    }
    let Some(stats) = turret(tile.block) else {
        return crate::game::turrets::support(tile.block).is_some()
            && state.rotation.is_finite()
            && state.magazine.is_empty();
    };
    if !valid(state, stats) {
        return false;
    }
    if stats.item_turret() {
        mirror(tile);
    }
    true
}

pub(crate) fn read_rotation(tile: &mut DynamicTile, extra: &[u8]) -> Result<()> {
    let bytes: [u8; 4] = extra
        .try_into()
        .map_err(|_| Error::new(ErrorKind::InvalidData, "invalid turret rotation length"))?;
    let rotation = f32::from_be_bytes(bytes);
    if !rotation.is_finite() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "non-finite turret rotation",
        ));
    }
    tile.turret = Some(Box::new(TurretState {
        rotation,
        ..Default::default()
    }));
    tile.production_progress = 0.0;
    Ok(())
}

pub(crate) fn write_tail(
    output: &mut Vec<u8>,
    tile: &DynamicTile,
    stats: &TurretStats,
) -> Result<()> {
    let fallback;
    let state = if let Some(state) = tile.turret.as_deref() {
        state
    } else {
        fallback = legacy(tile, stats);
        &fallback
    };
    if !valid(state, stats) || !tile.production_progress.is_finite() {
        return Err(Error::new(ErrorKind::InvalidInput, "invalid turret state"));
    }
    output.write_f(tile.production_progress)?;
    output.write_f(state.rotation)?;
    if stats.item_turret() {
        output.write_b(state.magazine.len() as u8)?;
        for &(item, amount) in &state.magazine {
            output.write_s(item)?;
            output.write_s(amount)?;
        }
    }
    if stats.continuous {
        output.write_f(state.last_length)?;
    }
    Ok(())
}

pub(crate) fn read_tail(
    tile: &mut DynamicTile,
    extra: &[u8],
    revision: u8,
    stats: &TurretStats,
    ids: &EntityContent,
) -> Result<()> {
    let mut input = Cursor::new(extra);
    let mut state = TurretState::default();
    if stats.continuous {
        state.last_length = f32::from(crate::game::content::block_size(tile.block)) * 4.0;
    }
    let mut reload = 0.0;
    if revision >= 1 {
        reload = input.read_f()?;
        state.rotation = input.read_f()?;
    }
    if stats.item_turret() {
        let count = usize::from(input.read_b()?);
        if count > ammunition(tile.block).len() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "too many turret ammo entries",
            ));
        }
        for _ in 0..count {
            let item = if revision < 2 {
                i16::from(input.read_b()?)
            } else {
                input.read_s()?
            };
            let amount = input.read_s()?.min(stats.max_ammo);
            let item = ids.item(item)?;
            if ids.remapped() && item_ammo(tile.block, item).is_none() {
                continue;
            }
            state.magazine.push((item, amount));
        }
    }
    if stats.continuous && revision >= 3 {
        state.last_length = input.read_f()?;
    }
    if !valid(&state, stats) || !reload.is_finite() || input.position() != extra.len() as u64 {
        return Err(Error::new(ErrorKind::InvalidData, "invalid turret data"));
    }
    tile.turret = Some(Box::new(state));
    tile.production_progress = reload;
    if stats.item_turret() {
        mirror(tile);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::save_io::write_msav_building_chunk;
    use crate::game::turrets::TURRETS;
    use crate::network::buildings::snapshot::encode_turret_sync;
    use std::collections::HashMap;

    fn frame(out: &mut Vec<u8>, payload: &[u8]) {
        out.write_i(payload.len() as i32).unwrap();
        out.extend_from_slice(payload);
    }

    #[test]
    fn warmup_fraction_survives_the_last_turn_and_older_tick_only_saves_still_load() {
        let block = 370;
        let duration = turret(block).unwrap().warmup_hold;
        assert_eq!(duration, 120.);
        let mut c = FireControl::default();
        for step in 1..=120 {
            assert!(c.maintain_warmup(duration, step == 1, 1.));
        }
        assert!(c.hold > 0. && c.hold < 0.001);
        let raw = serde_json::to_vec(&c).unwrap();
        let mut restored: FireControl = serde_json::from_slice(&raw).unwrap();
        assert!(restored.valid(block));
        assert!(restored.maintain_warmup(duration, false, 1.));
        assert!(!restored.maintain_warmup(duration, false, 1.));
        let mut legacy = serde_json::to_value(&restored).unwrap();
        assert!(legacy.get("hold_fraction").is_none());
        legacy["hold"] = 60.into();
        let mut old: FireControl = serde_json::from_value(legacy).unwrap();
        assert!(old.valid(block));
        assert!(old.maintain_warmup(duration, false, 1.));
        assert_eq!(old.hold_fraction, Some(0.5 - 1. / duration));
        assert!(old.valid(block));
        for f in [f32::NAN, -0.1, 0.25, 1.01] {
            old.hold_fraction = Some(f);
            assert!(!old.valid(block));
        }
        assert!(!c.maintain_warmup(0., true, 1.));
        assert_eq!(c.hold, 0.);
        assert!(c.hold_fraction.is_none());
    }

    #[test]
    fn turret_stacks_preserve_order_across_sync_reload_and_repeated_deliveries() {
        let mut data = Vec::new();
        for stats in TURRETS {
            let mut tile = DynamicTile {
                block: stats.block,
                team: 1,
                position: (16 << 16) | 16,
                enabled: true,
                health: 320.0,
                production_progress: stats.reload * 0.35,
                ..Default::default()
            };
            let state = ensure(&mut tile, stats);
            state.rotation = 236.25;
            if stats.continuous {
                state.last_length = 61.5;
            }
            let options = ammunition(tile.block);
            data.write_s(tile.block).unwrap();
            for previous in 0..11 {
                for level in [0.0, 0.5, 1.001, 2.501, 8.0] {
                    tile.stored_liquid = previous;
                    tile.liquid_amount = level;
                    for id in 0..11 {
                        data.write_bool(accepts_liquid(&tile, stats, id)).unwrap();
                    }
                }
            }
            tile.stored_liquid = -1;
            tile.liquid_amount = 0.0;
            if stats.item_turret() {
                for tick in 1..=480 {
                    let item = options[(tick * 7 + tick / 5) % options.len()].item;
                    data.write_s(item).unwrap();
                    data.write_bool(insert(&mut tile, item)).unwrap();
                    let fire = tick % 3 != 0;
                    let available = select(&mut tile, stats);
                    data.write_bool(available).unwrap();
                    if fire && available {
                        let id = item_ammo(tile.block, tile.stored_item).unwrap().bullet;
                        data.write_s(id).unwrap();
                        assert!(take(&mut tile, stats));
                    }
                    data.write_s(tile.ammo_units as i16).unwrap();
                    let stack = &tile.turret.as_ref().unwrap().magazine;
                    data.write_b(stack.len() as u8).unwrap();
                    for &(id, n) in stack {
                        data.write_s(id).unwrap();
                        data.write_s(n).unwrap();
                    }
                    if tick == 360 {
                        let mut bytes = Vec::new();
                        encode_turret_sync(&mut bytes, &tile, &HashMap::new(), None).unwrap();
                        frame(&mut data, &bytes);
                    }
                }
            }
            let mut sync = Vec::new();
            encode_turret_sync(&mut sync, &tile, &HashMap::new(), None).unwrap();
            let chunk = write_msav_building_chunk(&tile).unwrap();
            frame(&mut data, &sync);
            frame(&mut data, &chunk);
            let mut tail = Vec::new();
            write_tail(&mut tail, &tile, stats).unwrap();
            let mut copy = DynamicTile {
                block: tile.block,
                ..Default::default()
            };
            read_tail(
                &mut copy,
                &tail,
                revision(stats),
                stats,
                &EntityContent::default(),
            )
            .unwrap();
            let mut again = Vec::new();
            write_tail(&mut again, &copy, stats).unwrap();
            assert_eq!(again, tail);
            for end in 0..tail.len() {
                assert!(read_tail(
                    &mut copy,
                    &tail[..end],
                    revision(stats),
                    stats,
                    &EntityContent::default()
                )
                .is_err());
            }
            assert!(chunk.ends_with(&tail) && sync.ends_with(&tail));
            let mut json: DynamicTile =
                serde_json::from_slice(&serde_json::to_vec(&tile).unwrap()).unwrap();
            assert!(restore(&mut json));
            assert_eq!(write_msav_building_chunk(&json).unwrap(), chunk);
        }
        if let Some(dir) = std::env::var_os("OXIDE_TURRET_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("magazines.bin"), data).unwrap();
        }
    }

    #[test]
    fn legacy_ammo_ids_are_bounded_and_malformed_tails_never_replace_live_state() {
        let mut t = DynamicTile {
            block: 349,
            ..Default::default()
        };
        let stats = turret(349).unwrap();
        read_tail(
            &mut t,
            &[2, 0, 0, 4, 3, 0, 8],
            0,
            stats,
            &EntityContent::default(),
        )
        .unwrap();
        assert_eq!((t.stored_item, t.ammo_units), (3, 12.0));
        for bad in [
            &[1, 1, 0, 2][..],
            &[1, 0, 0, 0],
            &[2, 0, 0, 3, 0, 0, 3],
            &[1, 0, 0, 1, 2],
            &[255],
        ] {
            assert!(read_tail(&mut t, bad, 0, stats, &EntityContent::default()).is_err());
            assert_eq!((t.stored_item, t.ammo_units), (3, 12.0));
        }
        assert!(insert(&mut t, 0));
        assert_eq!(t.turret.unwrap().magazine, vec![(3, 8), (0, 6)]);
    }
}

#[cfg(test)]
mod liquids {
    use super::*;
    use crate::network::economy::stored_liquid_amount;

    #[test]
    fn coolant_and_fuel_keep_separate_capacities_and_residual_ammo() {
        let mut t = DynamicTile {
            block: 370,
            ..Default::default()
        };
        let s = turret(t.block).unwrap();
        assert_eq!(deliver_liquid(&mut t, s, 8, 25.0), 20.0);
        assert_eq!(deliver_liquid(&mut t, s, 0, 25.0), 20.0);
        assert_eq!(stored_liquid_amount(&t, 8), 20.0);
        assert_eq!(deliver_liquid(&mut t, s, 3, 1.0), 0.0);
        let mut t = DynamicTile {
            block: 369,
            ..Default::default()
        };
        let s = turret(t.block).unwrap();
        assert_eq!(deliver_liquid(&mut t, s, 7, 1.0), 1.0);
        assert_eq!(deliver_liquid(&mut t, s, 10, 1.0), 0.0);
        set_liquid(&mut t, 7, 0.5);
        assert_eq!(deliver_liquid(&mut t, s, 10, 1.0), 1.0);
        assert_eq!(stored_liquid_amount(&t, 7), 0.5);
    }
}
