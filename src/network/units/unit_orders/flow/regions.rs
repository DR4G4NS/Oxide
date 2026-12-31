//! Coarse routing between walkable spans of adjacent 12×12 sectors.
//! Only the selected corridor is needed for the initial cost propagation.
use super::{navigation_index, Bounds, Cell, DynamicWorld, INF};
use std::collections::HashMap;
pub(super) const SIDE: i32 = 12;
const SQUARE: usize = (SIDE * SIDE) as usize;
const DIRECTIONS: [Cell; 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

pub(super) fn sector((x, y): Cell) -> Cell {
    (x / SIDE, y / SIDE)
}
fn plus((x, y): Cell, (dx, dy): Cell) -> Cell {
    (x + dx, y + dy)
}
fn taxi(a: Cell, b: Cell) -> u32 {
    a.0.abs_diff(b.0) + a.1.abs_diff(b.1)
}
fn local((x, y): Cell) -> usize {
    (y % SIDE * SIDE + x % SIDE) as usize
}

// Equal priorities remain in place, and the left child wins a tie.
// This matters for the selected route between two equidistant passages.
struct Open<T>(Vec<(u32, T)>);
impl<T> Open<T> {
    fn from(start: T) -> Self {
        Self(vec![(0, start)])
    }
    fn add(&mut self, item: T, rank: u32) {
        let q = &mut self.0;
        let mut i = q.len();
        q.push((rank, item));
        while i > 0 {
            let p = (i - 1) / 2;
            if q[p].0 <= rank {
                break;
            }
            q.swap(i, p);
            i = p;
        }
    }
    fn pop(&mut self) -> Option<T> {
        let q = &mut self.0;
        if q.is_empty() {
            return None;
        }
        let result = q.swap_remove(0).1;
        let mut i = 0;
        while i * 2 + 1 < q.len() {
            let mut child = i * 2 + 1;
            if child + 1 < q.len() && q[child + 1].0 < q[child].0 {
                child += 1
            }
            if q[i].0 <= q[child].0 {
                break;
            }
            q.swap(i, child);
            i = child;
        }
        Some(result)
    }
}

/// The same entrance has one key from either side. Coordinates are
/// normalized to the sector on the left or below the entrance.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Gate {
    lo: Cell,
    hi: Cell,
    across: Cell,
}
impl Gate {
    fn sides(self) -> [Cell; 2] {
        [sector(self.lo), sector(plus(self.lo, self.across))]
    }
    fn bounds(self, area: Cell) -> (Cell, Cell) {
        if sector(self.lo) == area {
            (self.lo, self.hi)
        } else {
            (plus(self.lo, self.across), plus(self.hi, self.across))
        }
    }
    fn middle(self, area: Cell) -> Cell {
        let (lo, hi) = self.bounds(area);
        ((lo.0 + hi.0) / 2, (lo.1 + hi.1) / 2)
    }
    fn double_center(self) -> Cell {
        plus(plus(self.lo, self.hi), self.across)
    }
}

struct Zone {
    gates: Vec<Gate>,
    adjacent: Vec<Vec<(Gate, u32)>>,
}
#[derive(Default)]
pub(super) struct Network(HashMap<Cell, Zone>);
struct Map<'a> {
    world: &'a DynamicWorld,
    cost: &'a [u32],
    limits: Option<Bounds>,
}
impl Map<'_> {
    fn terrain(&self, (x, y): Cell) -> u32 {
        // Entrance selection and paths between entrances use the command
        // limits. The gradient within opened regions uses raw terrain.
        if self.limits.is_some_and(|v| !v.contains((x, y))) {
            return INF;
        }
        navigation_index(self.world, x, y).map_or(INF, |i| self.cost[i])
    }

    fn gates(&self, (x, y): Cell) -> Vec<Gate> {
        let mut edges = Vec::with_capacity(4);
        let (left, bottom) = (x * SIDE, y * SIDE);
        for (dx, dy) in DIRECTIONS {
            let across = (dx.abs(), dy.abs());
            let corner = (
                if dx == 0 {
                    left
                } else {
                    left + dx.max(0) * SIDE - 1
                },
                if dy == 0 {
                    bottom
                } else {
                    bottom + dy.max(0) * SIDE - 1
                },
            );
            let edge = |i| plus(corner, (i * across.1, i * across.0));
            let mut first = None;
            for i in 0..=SIDE {
                let p = edge(i);
                if i < SIDE && self.terrain(p) < 7000 && self.terrain(plus(p, across)) < 7000 {
                    first.get_or_insert(p);
                } else if let Some(lo) = first.take() {
                    edges.push(Gate {
                        lo,
                        hi: edge(i - 1),
                        across,
                    });
                }
            }
        }
        edges
    }

    /// The heuristic points at the midpoint. Arrival at any cell of the
    /// entrance is sufficient, including either endpoint.
    fn distance(&self, from: Cell, gate: Gate) -> Option<u32> {
        let area = sector(from);
        let (lo, hi) = gate.bounds(area);
        let goal = gate.middle(area);
        let mut scores = [INF; SQUARE];
        scores[local(from)] = 0;
        let mut q = Open::from(from);
        while let Some(p) = q.pop() {
            let cost = scores[local(p)];
            if p.0 >= lo.0 && p.0 <= hi.0 && p.1 >= lo.1 && p.1 <= hi.1 {
                return Some(cost);
            }
            for d in DIRECTIONS {
                let n = plus(p, d);
                if n.0 < 0 || n.1 < 0 || sector(n) != area {
                    continue;
                }
                let candidate = cost.saturating_add(self.terrain(n));
                if candidate < scores[local(n)] {
                    scores[local(n)] = candidate;
                    q.add(n, candidate + taxi(n, goal));
                }
            }
        }
        None
    }

    fn zone(&self, area: Cell) -> Zone {
        let gates = self.gates(area);
        let mut adjacent = vec![Vec::new(); gates.len()];
        for (i, &a) in gates.iter().enumerate() {
            let from = a.middle(area);
            for (j, &b) in gates.iter().enumerate().skip(i + 1) {
                if from == b.middle(area) {
                    continue;
                }
                if let Some(cost) = self.distance(from, b) {
                    adjacent[i].push((b, cost));
                    adjacent[j].push((a, cost));
                }
            }
        }
        Zone { gates, adjacent }
    }
}

impl Network {
    fn nearest(&mut self, map: &Map<'_>, p: Cell) -> Option<Gate> {
        let key = sector(p);
        let data = self.0.entry(key).or_insert_with(|| map.zone(key));
        data.gates
            .iter()
            .filter_map(|&g| map.distance(p, g).map(|d| (g, d)))
            .min_by_key(|pair| pair.1)
            .map(|pair| pair.0)
    }

    pub(super) fn corridor(
        &mut self,
        world: &DynamicWorld,
        cost: &[u32],
        limits: Option<Bounds>,
        from: Cell,
        to: Cell,
    ) -> Option<Vec<Cell>> {
        let map = Map {
            world,
            cost,
            limits,
        };
        let first = self.nearest(&map, from)?;
        let last = self.nearest(&map, to)?;
        let mut q = Open::from(first);
        let mut best = HashMap::from([(first, (0u32, first))]);
        while let Some(current) = q.pop() {
            if current == last {
                let mut result = vec![sector(from)];
                let mut step = last;
                loop {
                    result.extend(step.sides());
                    if step == first {
                        break;
                    }
                    step = best[&step].1;
                }
                result.sort_unstable();
                result.dedup();
                return Some(result);
            }
            let base = best[&current].0;
            for key in current.sides() {
                let info = self.0.entry(key).or_insert_with(|| map.zone(key));
                let Some(i) = info.gates.iter().position(|g| *g == current) else {
                    continue;
                };
                for &(next, d) in &info.adjacent[i] {
                    let score = base.saturating_add(d);
                    if best.get(&next).is_none_or(|(old, _)| *old > score) {
                        best.insert(next, (score, current));
                        // Twice the priority preserves the half-tile distances.
                        let rank = score
                            .saturating_mul(2)
                            .saturating_add(taxi(next.double_center(), last.double_center()));
                        q.add(next, rank);
                    }
                }
            }
        }
        None
    }
}
