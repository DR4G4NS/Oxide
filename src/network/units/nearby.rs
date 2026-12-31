//! Traversal order of a team's spatial index. Capped abilities take a
//! bounded sample before ranking it, so a global sort changes the result.
use crate::network::world::DynamicWorld;

pub(crate) use crate::state::physics::Entry;

pub(crate) mod sites;
const CAPACITY: usize = 5;
const MIN_SIDE: f32 = 10.;

#[derive(Clone, Copy, Debug)]
pub(super) struct Region {
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
}

impl Region {
    fn quadrant<T>(&self, t: &Entry<T>) -> Option<usize> {
        let side = |coord: f32, mid: f32| {
            let low = coord - t.size * 0.5;
            if low > mid {
                Some(1)
            } else if low + t.size < mid {
                Some(0)
            } else {
                None
            }
        };
        let column = side(t.x, self.left + self.width * 0.5)?;
        let row = side(t.y, self.bottom + self.height * 0.5)?;
        Some((1 - row) * 2 + column)
    }

    fn child(self, i: usize) -> Self {
        let width = self.width * 0.5;
        let height = self.height * 0.5;
        Self {
            width,
            height,
            left: self.left + if i % 2 == 1 { width } else { 0. },
            bottom: self.bottom + if i < 2 { height } else { 0. },
        }
    }
}

impl Region {
    fn bounds(world: &DynamicWorld, margin: f32) -> Self {
        Self {
            left: -margin,
            bottom: -margin,
            width: world.width as f32 * 8. + 2. * margin,
            height: world.height as f32 * 8. + 2. * margin,
        }
    }

    fn intersects(&self, other: Self) -> bool {
        self.left < other.left + other.width
            && self.left + self.width > other.left
            && self.bottom < other.bottom + other.height
            && self.bottom + self.height > other.bottom
    }

    fn overlaps<T>(&self, entry: &Entry<T>) -> bool {
        let left = entry.x - entry.size * 0.5;
        let bottom = entry.y - entry.size * 0.5;
        self.left < left + entry.size
            && self.left + self.width > left
            && self.bottom < bottom + entry.size
            && self.bottom + self.height > bottom
    }
}

/// A physics fill distributes the entire input in one stable pass.
/// Incremental spatial indexes re-bucket the first five entries using
/// swap removal, keeping later arrivals in their original sequence.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Team,
    Buildings,
    Formation,
    Physics,
}

pub(crate) struct Index {
    region: Region,
    children: Vec<Self>,
    residents: Vec<usize>,
}

impl Index {
    fn build<T>(world: &DynamicWorld, units: &[Entry<T>], mode: Mode) -> Self {
        let region = Region::bounds(
            world,
            if matches!(mode, Mode::Formation | Mode::Buildings) {
                0.
            } else {
                250.
            },
        );
        let entries = (0..units.len())
            .filter(|&i| mode == Mode::Physics || region.overlaps(&units[i]))
            .collect();
        Self::partition(units, region, entries, mode)
    }

    fn partition<T>(
        units: &[Entry<T>],
        region: Region,
        mut residents: Vec<usize>,
        mode: Mode,
    ) -> Self {
        let min_size = if mode == Mode::Formation {
            0.
        } else {
            MIN_SIDE
        };
        let mut children = Vec::new();
        if residents.len() > CAPACITY && region.width > min_size && region.height > min_size {
            let mut branches: [Vec<usize>; 4] = Default::default();
            let tail = if mode == Mode::Physics {
                std::mem::take(&mut residents)
            } else {
                residents.split_off(CAPACITY)
            };
            let mut i = 0;
            while i < residents.len() {
                if let Some(j) = region.quadrant(&units[residents[i]]) {
                    branches[j].push(residents.swap_remove(i));
                } else {
                    i += 1;
                }
            }
            for index in tail {
                if let Some(j) = region.quadrant(&units[index]) {
                    branches[j].push(index);
                } else {
                    residents.push(index);
                }
            }
            for (i, branch) in branches.into_iter().enumerate() {
                if !branch.is_empty() {
                    children.push(Self::partition(units, region.child(i), branch, mode));
                }
            }
        }
        Self {
            region,
            children,
            residents,
        }
    }

    pub(crate) fn team<T>(world: &DynamicWorld, units: &[Entry<T>]) -> Self {
        Self::build(world, units, Mode::Team)
    }
    /// BlockIndexer uses the playable rectangle without the flying-unit margin.
    pub(crate) fn buildings<T>(world: &DynamicWorld, buildings: &[Entry<T>]) -> Self {
        Self::build(world, buildings, Mode::Buildings)
    }
    pub(super) fn physics<T>(world: &DynamicWorld, units: &[Entry<T>]) -> Self {
        Self::build(world, units, Mode::Physics)
    }
    pub(super) fn formation<T>(world: &DynamicWorld, units: &[Entry<T>]) -> Self {
        Self::build(world, units, Mode::Formation)
    }

    /// Branches refer to the positions at the start of the tick. The
    /// resident hitboxes are read at their current positions.
    pub(crate) fn visit_rect<T>(
        &self,
        units: &[Entry<T>],
        rect: [f32; 4],
        visit: &mut impl FnMut(&Entry<T>),
    ) {
        let [left, bottom, width, height] = rect;
        let area = Region {
            left,
            bottom,
            width,
            height,
        };
        for child in &self.children {
            if area.intersects(child.region) {
                child.visit_rect(units, rect, visit);
            }
        }
        for &i in &self.residents {
            if area.overlaps(&units[i]) {
                visit(&units[i]);
            }
        }
    }

    /// QuadTree.getObjects visits the residents before descending.
    /// Rectangular intersection visits them after the children.
    pub(crate) fn get_objects<T: Copy>(&self, units: &[Entry<T>], out: &mut Vec<Entry<T>>) {
        out.extend(self.residents.iter().map(|&i| units[i]));
        for branch in &self.children {
            branch.get_objects(units, out);
        }
    }

    fn collect<T: Copy>(&self, units: &[Entry<T>], out: &mut Vec<Entry<T>>) {
        for branch in &self.children {
            branch.collect(units, out);
        }
        out.extend(self.residents.iter().map(|&i| units[i]));
    }

    /// The partition stays fixed for the pass. Members can move between
    /// successive queries, so test the current hitbox at each leaf.
    pub(crate) fn intersect<T>(&self, units: &[Entry<T>], a: &Entry<T>, out: &mut Vec<usize>) {
        for branch in &self.children {
            if branch.region.overlaps(a) {
                branch.intersect(units, a, out);
            }
        }
        let query = Region {
            left: a.x - a.size * 0.5,
            bottom: a.y - a.size * 0.5,
            width: a.size,
            height: a.size,
        };
        out.extend(
            self.residents
                .iter()
                .copied()
                .filter(|&i| query.overlaps(&units[i])),
        );
    }
}

/// Shared, stable input order for each team's building index. Both
/// regeneration and core retirement depend on its spatial traversal.
pub(crate) fn building_entries(w: &DynamicWorld, team: u8) -> Vec<Entry<(i32, i16)>> {
    use crate::{
        game::content::block_size,
        network::{buildings::construction::building_world_center, world::team_core_snapshot},
    };
    use std::collections::HashMap;
    // Maps may mirror the same origin in both building registries.
    let mut found: HashMap<_, _> = w
        .tiles
        .iter()
        .filter(|t| t.team == team && t.block > 0)
        .map(|t| (t.position, (t.generation, t.block)))
        .collect();
    let base: Vec<_> = w
        .base_buildings
        .iter()
        .filter(|b| b.team == team && b.block > 0)
        .map(|b| (b.position, b.block))
        .collect();
    for (pos, block) in base {
        if !w.tiles.contains_key(&pos) {
            found.insert(pos, (0, block));
        }
    }
    let cores = team_core_snapshot(w, team);
    if cores.is_empty() && team == 1 && *w.game_state.core_health.read() > 0. {
        found.entry(w.core_position).or_insert((0, 339));
    }
    for c in cores {
        found.entry(c.position).or_insert((0, c.block));
    }
    let mut buildings: Vec<_> = found
        .into_iter()
        .map(|(pos, (generation, block))| (generation, pos, block))
        .collect();
    buildings.sort_unstable();
    let entries: Vec<_> = buildings
        .into_iter()
        .map(|(_, pos, block)| {
            let (x, y) = building_world_center(pos, block);
            Entry {
                x,
                y,
                size: f32::from(block_size(block)) * 8.,
                value: (pos, block),
            }
        })
        .collect();
    entries
}

pub(crate) fn order<T: Copy>(world: &DynamicWorld, units: Vec<Entry<T>>) -> Vec<Entry<T>> {
    let mut result = Vec::with_capacity(units.len());
    Index::build(world, &units, Mode::Team).collect(&units, &mut result);
    result
}

/// Groups.bullet builds its tree in one physics pass. Incremental insertion
/// can reverse the first few shots when a cell splits.
pub(crate) fn physics_order<T: Copy>(world: &DynamicWorld, units: Vec<Entry<T>>) -> Vec<Entry<T>> {
    let mut result = Vec::with_capacity(units.len());
    Index::physics(world, &units).collect(&units, &mut result);
    result
}

/// Include uninjured units in the team tree. Their hitboxes affect the
/// traversal order even if they cannot receive a repair beam.
#[derive(Clone, Copy)]
pub(crate) struct Health {
    pub id: i32,
    pub core: bool,
    pub kind: i16,
    pub hp: f32,
    pub max: f32,
}

/// Partition before movement and test current hitboxes. Allies that do
/// not qualify for a particular ability or order still split tree nodes.
pub(crate) fn visit_allies(
    world: &DynamicWorld,
    entries: &[Entry<Health>],
    rect: [f32; 4],
    mut visit: impl FnMut(&Entry<Health>),
) {
    let mut sampled = entries.to_vec();
    {
        let motion = world.game_state.extras.unit_motion.lock();
        for entry in &mut sampled {
            if let Some(sample) = motion.get(&entry.value.id).filter(|_| !entry.value.core) {
                (entry.x, entry.y) = sample.position;
            }
        }
    }
    Index::team(world, &sampled).visit_rect(entries, rect, &mut visit);
}

pub(crate) fn allied_health(world: &DynamicWorld, team: u8) -> Vec<Entry<Health>> {
    use crate::{
        game::unit_types::unit_stats,
        network::{combat::unit_hit_size, world::ControlledUnit},
    };
    let mut entries = Vec::new();
    let mut push = |id: i32, core: bool, kind: i16, x: f32, y: f32, hp: f32| {
        let Some(st) = unit_stats(kind) else {
            return;
        };
        let value = Health {
            id,
            core,
            kind,
            hp,
            max: st.health,
        };
        entries.push(Entry {
            x,
            y,
            size: unit_hit_size(kind),
            value,
        });
    };
    for id in world.active_unit_ids() {
        if let Some(u) = world
            .enemies
            .get(&id)
            .filter(|u| u.team == team && u.health > 0.)
        {
            push(u.id, false, u.unit_type, u.x, u.y, u.health);
        }
    }
    let mut players: Vec<_> = world
        .players
        .iter()
        .filter(|p| p.team == team && !p.dead && p.health > 0.)
        .map(|p| {
            (
                p.unit_id,
                p.x,
                p.y,
                p.health,
                crate::network::combat::avatar::core_ship_type(world, &p),
            )
        })
        .collect();
    players.sort_by_key(|p| p.0);
    for (id, x, y, hp, kind) in players {
        if world
            .player_sessions
            .get(&id)
            .is_some_and(|p| p.controlled_unit != ControlledUnit::Core)
        {
            continue;
        }
        push(id, true, kind, x, y, hp);
    }

    entries
}
