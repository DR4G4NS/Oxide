//! Estimate opposing fire along a squad's line of advance. Each candidate
//! is evaluated against the same frame of the enemy bases and unit teams.
use super::*;
use crate::{
    game::turrets::{ammunition, support, turret},
    network::buildings::turret as store,
};
use targeting::Structure;

const CORE: u32 = 1;
const GENERATOR: u32 = 1 << 2;
const TURRET: u32 = 1 << 3;
const FACTORY: u32 = 1 << 4;
const BATTERY: u32 = 1 << 6;
const DRILL: u32 = 1 << 9;
const FLAGS: [u32; 5] = [GENERATOR, FACTORY, CORE, BATTERY, DRILL];

struct Battery {
    site: Structure,
    at: Point,
    range: f32,
    air: bool,
    ground: bool,
    dps: f32,
}

impl Battery {
    fn read(world: &DynamicWorld, site: Structure) -> Self {
        let mut result = Self {
            site,
            at: site.target().point,
            range: support(site.block).map_or(block_stats(site.block).range, |s| s.range),
            air: false,
            ground: false,
            dps: 0.,
        };
        let Some(s) = turret(site.block) else {
            return result;
        };
        result.air = s.air;
        result.ground = s.ground;
        result.range = s.range;
        let Some(mut t) = world.tiles.get(&site.pos).map(|b| b.clone()) else {
            return result;
        };
        let cheat = world.wave_rules.read().team_rule(site.team).cheat;
        let (ammo, loaded) = if s.item_turret() {
            let ready = store::select(&mut t, s);
            (store::item_ammo(s.block, t.stored_item), ready || cheat)
        } else if s.liquid_turret() {
            let a = store::liquid_ammo(s.block, t.stored_liquid);
            (a, a.is_some_and(|a| t.liquid_amount >= 1. / a.multiplier))
        } else {
            (ammunition(s.block).first(), true)
        };
        let Some(a) = ammo else { return result };
        result.range += a.range_change;
        if loaded && s.reload > 0. {
            let power = t
                .turret
                .as_ref()
                .map_or(0., |state| state.control.potential);
            result.dps = a.pattern_shots as f32 / s.reload
                * 60.
                * a.dps_estimate
                * power
                * t.modifiers.time_scale;
        }
        result
    }
}

struct Guard {
    at: Point,
    radius: f32,
    health: f32,
    range: f32,
    dps: f32,
}

impl Guard {
    fn read(u: &EnemyUnit) -> Option<Self> {
        let s = unit_stats(u.unit_type)?;
        Some(Self {
            at: (u.x, u.y),
            radius: unit_hit_size(u.unit_type) * 0.5,
            health: u.health,
            range: s.max_range,
            dps: s.dps_estimate,
        })
    }
}

pub(super) struct Field {
    team: u8,
    sites: Vec<Structure>,
    guns: Vec<Battery>,
    units: Vec<Guard>,
}

fn line_distance(a: Point, b: Point, p: Point) -> f32 {
    let d = dist2(a, b);
    if d == 0. {
        return dist2(a, p).sqrt();
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / d).clamp(0., 1.);
    dist2((a.0 + t * dx, a.1 + t * dy), p).sqrt()
}

impl Field {
    pub(super) fn new(world: &DynamicWorld, team: u8) -> Self {
        let capture = world.wave_rules.read().core_capture;
        let mut roots = Vec::new();
        targeting::visit_structures(world, |site| {
            if site.team != team
                && (site.team != 0 || capture)
                && site.block > 0
                && site.health > 0.
            {
                let flags = block_stats(site.block).flags;
                if flags & (GENERATOR | FACTORY | CORE | BATTERY | DRILL | TURRET) != 0 {
                    roots.push((site, flags));
                }
            }
        });
        // Built-in maps load in tile order. Later additions use the
        // placement sequence and continue after the original map roots.
        roots.sort_by_cached_key(|(s, _)| {
            let generation = world.tiles.get(&s.pos).map_or(0, |b| b.generation);
            (s.team, generation, s.pos as i16, s.pos >> 16)
        });
        let mut sites = vec![];
        for flag in FLAGS {
            sites.extend(
                roots
                    .iter()
                    .filter(|(_, mask)| mask & flag != 0)
                    .map(|(s, _)| *s),
            );
        }
        let guns = roots
            .iter()
            .filter(|(_, mask)| mask & TURRET != 0)
            .map(|(s, _)| Battery::read(world, *s))
            .collect();
        let mut units: Vec<_> = world
            .active_unit_ids()
            .into_iter()
            .filter_map(|id| {
                let u = world.enemies.get(&id)?;
                (u.team != team && u.health > 0.)
                    .then(|| Guard::read(&u))
                    .flatten()
            })
            .collect();
        let players: Vec<_> = world
            .players
            .iter()
            .filter(|p| p.team != team && !p.dead)
            .map(|p| p.unit_id)
            .collect();
        units.extend(players.into_iter().filter_map(|id| {
            super::super::avatar::body(world, id)
                .as_ref()
                .and_then(Guard::read)
        }));
        Self {
            team,
            sites,
            guns,
            units,
        }
    }

    pub(super) fn threat(&self, at: Point) -> Option<i32> {
        self.guns
            .iter()
            .filter(|t| dist2(t.at, at) < t.range * t.range)
            .min_by(|a, b| dist2(a.at, at).total_cmp(&dist2(b.at, at)))
            .map(|t| t.site.pos)
    }

    pub(super) fn weight(&self, squad: &Squad, dest: Point) -> f32 {
        let from = squad.center;
        let air = squad.members[0].flying;
        let mut health = 0.;
        let mut dps = 0.;
        for gun in &self.guns {
            if (if air { gun.air } else { gun.ground })
                && line_distance(from, dest, gun.at) <= gun.range + 50.
            {
                health += gun.site.health;
                dps += gun.dps;
            }
        }
        for u in &self.units {
            let margin = 140. + u.radius;
            if u.at.0 > from.0.min(dest.0) - margin
                && u.at.0 < from.0.max(dest.0) + margin
                && u.at.1 > from.1.min(dest.1) - margin
                && u.at.1 < from.1.max(dest.1) + margin
                && line_distance(from, dest, u.at) <= u.range + 50.
            {
                health += u.health;
                dps += u.dps;
            }
        }
        // Compare the two expected survival times, with explicit handling
        // for unarmed squads and undefended routes.
        let duration = |hp: f32, damage: f32, epsilon: f32| {
            if damage.abs() <= epsilon {
                f32::INFINITY
            } else {
                hp / damage
            }
        };
        let theirs = duration(health, squad.dps, 0.001);
        let ours = duration(squad.health, dps, 0.000001);
        if theirs.is_infinite() || ours.abs() <= 0.000001 {
            0.
        } else if ours.is_infinite() || theirs.abs() <= 0.000001 {
            100000.
        } else {
            ours / theirs
        }
    }

    pub(super) fn attack(
        &self,
        world: &DynamicWorld,
        squad: &Squad,
        rule: &TeamRule,
        taken: &mut HashSet<i32>,
    ) -> Option<Structure> {
        let count = squad.members.len() as i32;
        if count < rule.rts_min_squad {
            return None;
        }
        let mut skipped = HashSet::new();
        for m in squad.members {
            if let Some(memory) = world.strategy.units.get(&m.id) {
                skipped.extend(memory.unreachable.iter().copied());
            }
        }
        let mut candidates: Vec<_> = self
            .sites
            .iter()
            .copied()
            .filter(|s| {
                (!squad.naval || is_core_block(s.block))
                    && !taken.contains(&s.pos)
                    && !skipped.contains(&s.pos)
            })
            .collect();
        {
            let mut random = world.game_state.extras.destruction.lock();
            for end in (0..candidates.len()).rev() {
                let i = random.rand.below(end as u32 + 1) as usize;
                candidates.swap(i, end);
            }
        }
        let (selected, weight, _, _) = candidates
            .into_iter()
            .take(15)
            .map(|s| {
                let at = s.target().point;
                let weight = self.weight(squad, at);
                let d2 = dist2(squad.center, at);
                (s, weight, 1. - weight + d2.sqrt() / 10000., d2)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.3.total_cmp(&b.3)))?;
        if !squad.members[0].flagged
            && weight < rule.rts_min_weight
            && count < rule.rts_max_squad
            && count < team_unit_cap(world, self.team)
        {
            return None;
        }
        taken.insert(selected.pos);
        Some(selected)
    }
}
