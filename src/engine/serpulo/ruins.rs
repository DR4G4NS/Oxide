//! Derelict installations in new sectors. Design selection, rotation,
//! scrap around the anchors and damage all consume the same sector stream.
//! A failed fit must leave both the terrain and the candidate queue intact.
use super::{rooms::Point, Landscape};
use crate::{
    engine::{
        base_parts::{BaseParts, Design},
        typeio::TeamBlockPlan,
    },
    game::{
        content::{block_health, block_placement, block_size, block_stats, floor_drop, ore_drop},
        environment::{environment, ground_fit},
    },
};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(crate) struct Ruin {
    order: usize,
    pub plan: TeamBlockPlan,
    pub health: f32,
    pub stock: Option<i16>,
}

const COMPASS: [Point; 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

fn footprint((x, y): Point, block: i16, padding: i32) -> impl Iterator<Item = Point> {
    let size = i32::from(block_size(block));
    let lower = (size - 1) / 2;
    let cells = -padding - lower..size + padding - lower;
    cells
        .clone()
        .flat_map(move |u| cells.clone().map(move |v| (x + u, y + v)))
}

fn position(origin: Point, plan: &TeamBlockPlan) -> Point {
    (origin.0 + i32::from(plan.x), origin.1 + i32::from(plan.y))
}

fn mineral(item: i16) -> Option<i16> {
    (167..=175).find(|&id| ore_drop(id).is_some_and(|drop| drop.item == item))
}

impl Landscape {
    fn possible_sites(&mut self) -> Vec<usize> {
        let range = 25..self.area.size - 25;
        let mut eligible = Vec::new();
        for x in range.clone() {
            for y in range.clone() {
                let i = self.index(x, y);
                let t = self.tiles[i];
                if !t.solid()
                    && (floor_drop(t.floor, t.ore).is_some()
                        || block_stats(t.floor).liquid_drop >= 0)
                {
                    eligible.push(i);
                }
            }
        }
        // IntSeq.shuffle draws even for the last singleton.
        for i in (0..eligible.len()).rev() {
            let j = self.random.below(i as u32 + 1) as usize;
            eligible.swap(i, j);
        }
        eligible
    }

    fn footprint_free(&self, origin: Point, plan: &TeamBlockPlan, border: &[u8]) -> bool {
        let at = position(origin, plan);
        if !footprint(at, plan.block, 1).all(|(x, y)| {
            self.inside(x, y)
                && border[self.index(x, y)] == 0
                && block_placement(self.at(x, y).block).always_replace
        }) {
            return false;
        }
        plan.block != 331
            || footprint(at, plan.block, 0)
                .map(|(x, y)| environment(self.at(x, y).floor).oil)
                .sum::<f32>()
                > 0.001
    }

    fn scatter_scrap(&mut self, (x, y): Point) {
        let i = self.index(x, y);
        if !self.tiles[i].surface().surface {
            return;
        }
        self.tiles[i].ore = 169;
        for (r, chance) in [(1, 0.4), (2, 0.2)] {
            for (dx, dy) in COMPASS {
                let (u, v) = (x + dx * r, y + dy * r);
                if self.inside(u, v) {
                    let j = self.index(u, v);
                    if self.tiles[j].surface().surface && self.random.next_double() < chance {
                        self.tiles[j].ore = 169;
                    }
                }
            }
        }
    }

    fn enrich(&mut self, origin: Point, design: &Design, item: i16) {
        let ore = mineral(item);
        for p in design.tiles.iter().filter(|p| block_stats(p.block).drill) {
            for (x, y) in footprint(position(origin, p), p.block, 0) {
                let u = x + self.integer(-1, 1);
                let v = y + self.integer(-1, 1);
                for (a, b) in [(x, y), (u, v)] {
                    let j = self.index(a, b);
                    let t = &mut self.tiles[j];
                    if t.surface().surface {
                        if let Some(id) = ore {
                            t.ore = id;
                        } else if item == 4 {
                            t.floor = 39;
                        }
                    }
                }
            }
        }
    }

    // A schematic configures each building as it is placed. In particular a
    // water extractor placed after a node cannot receive its earlier link.
    // The normal PowerNode handler still checks range and surviving ends.
    fn visible_links(&self, at: Point, config: &[u8]) -> Vec<u8> {
        let [8, count, offsets @ ..] = config else {
            return config.to_vec();
        };
        if offsets.len() != usize::from(*count) * 4 {
            return config.to_vec();
        }
        let mut result = vec![8, 0];
        for &[a, b, c, d] in offsets.as_chunks::<4>().0 {
            let x = at.0 + i32::from(i16::from_be_bytes([a, b]));
            let y = at.1 + i32::from(i16::from_be_bytes([c, d]));
            if self.inside(x, y) && block_stats(self.at(x, y).block).has_power {
                result.extend([a, b, c, d]);
                result[1] += 1;
            }
        }
        result
    }

    fn place_ruin(
        &mut self,
        origin: Point,
        plan: &TeamBlockPlan,
        item: Option<i16>,
        order: usize,
    ) -> Option<Ruin> {
        let at = position(origin, plan);
        let b = plan.block;
        let first = footprint(at, b, 0).next()?;
        let valid = ground_fit(
            b,
            first,
            footprint(at, b, 0),
            |x, y| self.inside(x, y).then(|| self.at(x, y).floor),
            |x, y| Some(self.at(x, y).ore),
        )?;
        if !valid.valid {
            return None;
        }
        for (x, y) in footprint(at, b, 0) {
            let i = self.index(x, y);
            self.tiles[i].block = b;
        }
        let mut placement = plan.clone();
        placement.x = at.0 as i16;
        placement.y = at.1 as i16;
        if matches!(b, 302..=304 | 410) {
            placement.config = self.visible_links(at, &plan.config);
        }
        Some(Ruin {
            order,
            plan: placement,
            health: block_health(b),
            stock: item.filter(|_| block_stats(b).drill),
        })
    }

    fn damage(&mut self, at: Point, r: i32, placed: &mut HashMap<Point, Ruin>) {
        for x in at.0 - r..=at.0 + r {
            for y in at.1 - r..=at.1 + r {
                let d2 = (x - at.0).pow(2) + (y - at.1).pow(2);
                if d2 >= r * r {
                    continue;
                }
                let Some(entry) = placed.get_mut(&(x, y)) else {
                    continue;
                };
                let chance = 0.05f32 + (0.5 - 0.05) * ((d2 as f32).sqrt() / r as f32);
                if self.random.next_double() < f64::from(chance) {
                    for (u, v) in footprint((x, y), entry.plan.block, 0) {
                        let i = self.index(u, v);
                        self.tiles[i].block = 0;
                    }
                    placed.remove(&(x, y));
                } else if self.random.next_double() < 0.5 {
                    entry.health -= self.random.next_float() * (entry.health * 0.9);
                }
            }
        }
    }

    pub(super) fn ruins(&mut self, border: &[u8], start: Point, catalog: &BaseParts) -> Vec<Ruin> {
        let mut left = self.integer(-2, 4);
        if left <= 0 {
            return Vec::new();
        }
        let mut placed = HashMap::new();
        let mut order = 0;
        let mut cache = HashMap::new();
        for i in self.possible_sites() {
            let (x, y) = self.point(i);
            if (x - start.0).pow(2) + (y - start.1).pow(2) < 18 * 18 {
                continue;
            }
            let rank = self.area.threat + self.random.next_float() * 0.4;
            let t = self.tiles[i];
            let item = ore_drop(t.ore).map(|o| o.item);
            let liquid = block_stats(t.floor).liquid_drop;
            let choices = if item.is_some() {
                catalog.groups.get(&item)
            } else if liquid >= 0 && self.random.next_double() < 0.05 {
                catalog.liquids.get(&liquid)
            } else if self.random.next_double() < 0.05 {
                catalog.groups.get(&None)
            } else {
                None
            };
            let Some(choices) = choices.filter(|v| !v.is_empty()) else {
                continue;
            };
            let index = ((rank * choices.len() as f32) as usize).min(choices.len() - 1);
            let source = &choices[index];
            let rotation = self.integer(-2, 2) as i16;
            let d = cache
                .entry((std::ptr::from_ref(source), rotation))
                .or_insert_with(|| source.rotated(rotation));
            let origin = (x - i32::from(d.center.0), y - i32::from(d.center.1));
            if !d
                .tiles
                .iter()
                .all(|p| self.footprint_free(origin, p, border))
            {
                continue;
            }
            for p in &d.tiles {
                self.scatter_scrap(position(origin, p));
            }
            if let Some(resource) = item {
                self.enrich(origin, d, resource);
            }
            for p in &d.tiles {
                if let Some(entry) = self.place_ruin(origin, p, item, order) {
                    order += 1;
                    placed.insert(position(origin, p), entry);
                }
            }
            let radius = i32::from(d.width.max(d.height)) / 2 + 3;
            self.damage((x, y), radius, &mut placed);
            left -= 1;
            if left == 0 {
                break;
            }
        }
        let mut out = placed.into_values().collect::<Vec<_>>();
        out.sort_unstable_by_key(|b| b.order);
        out
    }
}

#[test]
fn derelict_nodes_only_see_already_installed_extraction_pumps() {
    let mut map = Landscape::new(super::region(68).unwrap(), 0);
    let node = (155, 209);
    let links = [8, 2, 0, 3, 0, 10, 255, 253, 0, 10];
    assert_eq!(map.visible_links(node, &links), [8, 0]);
    let before = map.index(158, 219);
    map.tiles[before].block = 329;
    assert_eq!(map.visible_links(node, &links), [8, 1, 0, 3, 0, 10]);
    let after = map.index(152, 219);
    map.tiles[after].block = 329;
    assert_eq!(map.visible_links(node, &links), links);
}
