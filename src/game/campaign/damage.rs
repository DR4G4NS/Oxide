//! Full sector loss. Route from each enemy spawn through the cheapest
//! corridor, then propagate the remaining damage through the entire map.
//! No visual effects or random debris are part of the host state.
use std::collections::VecDeque;

#[derive(Clone, Copy, Default)]
pub(crate) struct Cell {
    pub wall: bool,
    pub impassable: bool,
    pub liquid: bool,
    pub source: bool,
    pub structure: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Structure {
    pub health: f32,
    pub area: f32,
    pub allied: bool,
    pub core: bool,
}

pub(crate) struct Field {
    pub width: usize,
    pub height: usize,
    pub cells: Vec<Cell>,
    pub structures: Vec<Structure>,
}

/// Arc's priority queue leaves equal parents in place and chooses the
/// left child on ties. An insertion counter or grid index would change
/// the route through an otherwise open room.
#[derive(Default)]
struct Frontier(Vec<(usize, f32)>);

impl Frontier {
    fn offer(&mut self, index: usize, score: f32) {
        let a = &mut self.0;
        let mut i = a.len();
        a.push((index, score));
        while i != 0 {
            let parent = (i - 1) / 2;
            if a[parent].1 <= score {
                break;
            }
            a.swap(i, parent);
            i = parent;
        }
    }

    fn next_cell(&mut self) -> Option<usize> {
        let a = &mut self.0;
        let result = a.first()?.0;
        a.swap_remove(0);
        let mut i = 0;
        while i < a.len() / 2 {
            let left = i * 2 + 1;
            let right = left + 1;
            let child = if right < a.len() && a[right].1 < a[left].1 {
                right
            } else {
                left
            };
            if a[i].1 <= a[child].1 {
                break;
            }
            a.swap(i, child);
            i = child;
        }
        Some(result)
    }
}

impl Field {
    fn neighbors(&self, cell: usize) -> impl Iterator<Item = usize> {
        let x = cell % self.width;
        let y = cell / self.width;
        [
            (x + 1 < self.width).then_some(cell + 1),
            (y + 1 < self.height).then_some(cell + self.width),
            (x > 0).then(|| cell - 1),
            (y > 0).then(|| cell - self.width),
        ]
        .into_iter()
        .flatten()
    }

    fn route(&self, start: usize, end: usize) -> Vec<usize> {
        let mut parent = vec![usize::MAX; self.cells.len()];
        let mut cost = vec![0.; self.cells.len()];
        let mut frontier = Frontier::default();
        parent[start] = start;
        frontier.offer(start, 0.);
        while let Some(i) = frontier.next_cell() {
            if i == end {
                let mut route = Vec::new();
                let mut node = end;
                while node != start {
                    route.push(node);
                    node = parent[node];
                }
                route.reverse();
                return route;
            }
            for adj in self.neighbors(i) {
                let cell = &self.cells[adj];
                if parent[adj] != usize::MAX || cell.impassable {
                    continue;
                }
                parent[adj] = i;
                let resistance = cell.structure.map_or(0., |slot| {
                    let b = self.structures[slot];
                    b.health.max(0.) / b.area / 20.
                });
                let step = 1. + resistance + if cell.liquid { 10. } else { 0. };
                cost[adj] = cost[i] + step;
                let direct = (adj % self.width).abs_diff(end % self.width)
                    + (adj / self.width).abs_diff(end / self.width);
                frontier.offer(adj, cost[adj] + direct as f32);
            }
        }
        Vec::new()
    }

    pub fn defeat(&mut self, core: usize) -> Vec<usize> {
        let mut damage = vec![0.; self.cells.len()];
        let mut pending = VecDeque::new();
        for (i, cell) in self.cells.iter().enumerate() {
            if cell.source {
                pending.push_back(i);
                damage[i] = 24.;
            }
        }
        let mut removed = vec![];
        for &start in &pending {
            for cell in self.route(start, core) {
                let x = cell % self.width;
                let y = cell / self.width;
                // A strict radius of three contains exactly the 5 by 5
                // integer offsets. Take each multiblock only once.
                for u in x.saturating_sub(2)..=(x + 2).min(self.width - 1) {
                    for v in y.saturating_sub(2)..=(y + 2).min(self.height - 1) {
                        if let Some(id) = self.cells[u + v * self.width].structure {
                            let b = &mut self.structures[id];
                            if b.allied && !b.core && b.health >= 0. {
                                removed.push(id);
                                b.health = -1.;
                            }
                        }
                    }
                }
            }
        }
        for b in &mut self.structures {
            if b.allied && b.core {
                b.health = -1.;
            }
        }
        let decay = 1. / (self.width.max(self.height) as f32 * std::f32::consts::SQRT_2);
        while let Some(cell) = pending.pop_front() {
            let wave = damage[cell] - decay;
            for next in self.neighbors(cell) {
                if wave <= damage[next] {
                    continue;
                }
                let tile = &self.cells[next];
                let mut residual = wave;
                if let Some(id) = tile.structure {
                    let b = &mut self.structures[id];
                    if b.allied && b.health >= 0. {
                        residual -= b.health;
                        b.health -= wave;
                        if b.health < 0. {
                            b.health = -1.;
                            removed.push(id);
                        }
                    } else if tile.wall && b.health >= 0. {
                        continue;
                    }
                } else if tile.wall {
                    continue;
                }
                if residual > damage[next] {
                    damage[next] = residual;
                    pending.push_back(next);
                }
            }
        }
        removed
    }
}

impl Cell {
    pub fn from_tiles(block: i16, floor: i16, overlay: i16) -> Self {
        use crate::game::content::{block_navigation, block_pathing};
        let solid = block_navigation(block).solid;
        let flags = block_pathing(block);
        Self {
            wall: solid && !flags.synthetic,
            impassable: solid && flags.is_static,
            liquid: block_navigation(floor).liquid,
            source: overlay == 1,
            structure: None,
        }
    }
}

#[cfg(test)]
mod tests;
