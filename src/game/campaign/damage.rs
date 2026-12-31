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

impl Field {
    fn route(&self, start: usize, end: usize) -> Vec<usize> {
        crate::game::astar::route(self.width, self.height, start, end, |i| {
            let cell = &self.cells[i];
            if cell.impassable {
                return None;
            }
            let resistance = cell.structure.map_or(0., |slot| {
                let b = self.structures[slot];
                b.health.max(0.) / b.area / 20.
            });
            Some(1. + resistance + if cell.liquid { 10. } else { 0. })
        })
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
        // The indexer removes the temporary core between the two passes.
        // Its removal moves a survivor even though the core creates no plan.
        for (id, b) in self.structures.iter_mut().enumerate() {
            if b.allied && b.core {
                removed.push(id);
                b.health = -1.;
            }
        }
        let decay = 1. / (self.width.max(self.height) as f32 * std::f32::consts::SQRT_2);
        while let Some(cell) = pending.pop_front() {
            let wave = damage[cell] - decay;
            for next in crate::game::astar::neighbors(self.width, self.height, cell) {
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
