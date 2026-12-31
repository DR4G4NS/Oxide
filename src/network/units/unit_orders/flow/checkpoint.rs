//! The request cooldown and the chosen waypoint are observable on the
//! following tick. Rebuild gradients from the restored terrain, keeping
//! the set of regions the worker has reached and its delayed extensions.
use super::{
    control_costs, field_capacity, sector, Cell, DynamicWorld, EnemyUnit, Field, NavigationClass,
    Ordering, PathRequest, FIELD_AGE, REQUEST_AGE, SIDE,
};
use crate::network::combat::enemy::CONTROL_GRID_CAPACITY;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Routes {
    requests: Vec<Request>,
    grids: Vec<Grid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Request {
    id: i32,
    age: u64,
    dirty: bool,
    state: PathRequest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Grid {
    class: NavigationClass,
    team: u8,
    paths: Vec<Corridor>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Corridor {
    target: usize,
    age: u64,
    opened: Vec<Cell>,
    missing: Vec<Cell>,
}

impl Corridor {
    fn capture(f: &Field, tick: u64) -> Option<Self> {
        let age = tick.wrapping_sub(f.last_used);
        if age > FIELD_AGE {
            return None;
        }
        let mut opened: Vec<_> = f.regions.keys().copied().collect();
        opened.sort_unstable();
        Some(Self {
            target: f.target,
            age,
            opened,
            missing: f.missing.clone(),
        })
    }

    fn valid(&self, (width, height): Cell, cells: usize) -> bool {
        if self.age > FIELD_AGE || self.target >= cells || !self.opened.is_sorted_by(|a, b| a < b) {
            return false;
        }
        let goal = (self.target as i32 % width, self.target as i32 / width);
        let inside = |&(x, y): &Cell| {
            x >= 0 && y >= 0 && x <= (width - 1) / SIDE && y <= (height - 1) / SIDE
        };
        let mut pending = HashSet::new();
        self.opened.binary_search(&sector(goal)).is_ok()
            && self.opened.iter().all(inside)
            && self
                .missing
                .iter()
                .all(|p| inside(p) && self.opened.binary_search(p).is_err() && pending.insert(*p))
    }

    fn restore(self, world: &DynamicWorld, terrain: &[u32], tick: u64) -> Field {
        let mut field = Field::new(self.target);
        for area in self.opened {
            field.open(world, area);
        }
        field.expand(world, terrain);
        field.missing = self.missing;
        field.last_used = tick.wrapping_sub(self.age);
        field
    }
}

impl Routes {
    pub(crate) fn empty(&self) -> bool {
        self.requests.is_empty() && self.grids.is_empty()
    }

    pub(crate) fn capture(world: &DynamicWorld, bodies: &[EnemyUnit]) -> Self {
        let tick = world.game_state.world_ticks.load(Ordering::Relaxed);
        let revision = world.navigation_revision.load(Ordering::Relaxed);
        let active = &world.game_state.extras.path_requests;
        let mut requests = Vec::new();
        if !active.is_empty() {
            for body in bodies {
                let id = body.id;
                let Some(state) = active.get(&id).map(|r| *r) else {
                    continue;
                };
                let age = tick.wrapping_sub(state.last_used);
                if age <= REQUEST_AGE {
                    requests.push(Request {
                        id,
                        age,
                        dirty: state.revision != revision,
                        state,
                    });
                }
            }
        }
        let controls = world.toward_navigation.lock().active_controls(world);
        let mut grids: Vec<_> = controls
            .into_iter()
            .map(|(class, team, costs)| {
                let paths = costs
                    .flows
                    .lock()
                    .cache
                    .iter()
                    .filter_map(|f| Corridor::capture(f, tick))
                    .collect();
                Grid { class, team, paths }
            })
            .collect();
        // Preserve eviction order when one team or movement class has
        // an active field. Direct rays alone require no grid on disk.
        if grids.iter().all(|g| g.paths.is_empty()) {
            grids.clear();
        }
        Self { requests, grids }
    }

    pub(crate) fn valid(&self, bodies: &[EnemyUnit], dimensions: Cell) -> bool {
        if self.empty() {
            return true;
        }
        let (w, h) = dimensions;
        if w <= 0
            || h <= 0
            || self.grids.len() > CONTROL_GRID_CAPACITY
            || (!self.grids.is_empty() && self.grids.iter().all(|g| g.paths.is_empty()))
            || self.requests.len() > bodies.len()
        {
            return false;
        }
        let cells = (w as usize) * (h as usize);
        let mut active: HashSet<_> = bodies.iter().map(|u| u.id).collect();
        for r in &self.requests {
            let p = r.state;
            let valid_index = |i| i < cells;
            if !active.remove(&r.id)
                || r.age > REQUEST_AGE
                || !p.began.is_finite()
                || ![p.ray_cell, p.previous_field, p.origin, p.waypoint]
                    .into_iter()
                    .flatten()
                    .all(valid_index)
            {
                return false;
            }
        }
        for (i, grid) in self.grids.iter().enumerate() {
            let mut targets = HashSet::new();
            if self.grids[..i]
                .iter()
                .any(|g| g.class == grid.class && g.team == grid.team)
                || grid.paths.len() > field_capacity(cells)
                || !grid
                    .paths
                    .iter()
                    .all(|f| targets.insert(f.target) && f.valid(dimensions, cells))
            {
                return false;
            }
        }
        true
    }

    pub(crate) fn install(self, world: &DynamicWorld) {
        let tick = world.game_state.world_ticks.load(Ordering::Relaxed);
        let revision = world.navigation_revision.load(Ordering::Relaxed);
        for grid in self.grids {
            let costs = control_costs(world, grid.class, grid.team);
            let paths = grid
                .paths
                .into_iter()
                .map(|p| p.restore(world, &costs.terrain, tick))
                .collect();
            costs.flows.lock().cache = paths;
        }
        for r in self.requests {
            let mut state = r.state;
            state.last_used = tick.wrapping_sub(r.age);
            state.revision = revision.wrapping_sub(u64::from(r.dirty));
            world.game_state.extras.path_requests.insert(r.id, state);
        }
    }
}
