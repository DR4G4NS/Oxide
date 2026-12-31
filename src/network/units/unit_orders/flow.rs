//! Shared movement fields for player commands. A cheap straight-line test is
//! normally enough. A blocked command submits a request, then samples a
//! cost gradient with a swept tile hitbox on later frames.
use super::{control_clear_line, control_ray, PathfindResult};
use crate::{
    game::unit_types::unit_stats,
    network::{
        combat::{
            enemy::{
                control_costs, navigation_index, world_to_tile, ControlCosts, NavigationClass,
            },
            unit_hit_size,
        },
        world::{DynamicWorld, EnemyUnit},
    },
    state::game_state::PathRequest,
};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, VecDeque},
    sync::atomic::Ordering,
};

pub(crate) mod checkpoint;

// Both lifetimes refer to world updates. Use modular differences because
// restoring an age in a new world can put the earlier stamp before tick 0.
const REQUEST_AGE: u64 = 10;
const FIELD_AGE: u64 = 30;

fn field_capacity(cells: usize) -> usize {
    (2_000_000 / cells.max(1)).clamp(1, 8)
}

const INF: u32 = u32::MAX / 4;
type Point = (f32, f32);
type Cell = (i32, i32);

#[derive(Clone, Copy)]
struct Bounds {
    left: i32,
    bottom: i32,
    right: i32,
    top: i32,
}
impl Bounds {
    fn contains(self, (x, y): Cell) -> bool {
        x >= self.left && x <= self.right && y >= self.bottom && y <= self.top
    }
}

fn xy(w: &DynamicWorld, i: usize) -> Cell {
    (i as i32 % w.width, i as i32 / w.width)
}
fn center(w: &DynamicWorld, i: usize) -> Point {
    let (x, y) = xy(w, i);
    (x as f32 * 8., y as f32 * 8.)
}
fn coords(p: Point) -> Cell {
    (world_to_tile(p.0), world_to_tile(p.1))
}
fn neighbors(w: &DynamicWorld, i: usize) -> impl Iterator<Item = usize> + '_ {
    let (x, y) = xy(w, i);
    [(1, 0), (0, 1), (-1, 0), (0, -1)]
        .into_iter()
        .filter_map(move |(dx, dy)| navigation_index(w, x + dx, y + dy))
}

mod regions;
use regions::{sector, SIDE};
type Labels = Box<[u32; (SIDE * SIDE) as usize]>;

struct Field {
    target: usize,
    last_used: u64,
    regions: HashMap<Cell, Labels>,
    missing: Vec<Cell>,
    pending: BinaryHeap<Reverse<(u32, usize)>>,
}
fn offset((x, y): Cell) -> usize {
    (y % SIDE * SIDE + x % SIDE) as usize
}
impl Field {
    fn new(target: usize) -> Self {
        Self {
            target,
            last_used: 0,
            regions: HashMap::new(),
            missing: vec![],
            pending: BinaryHeap::new(),
        }
    }

    fn open(&mut self, world: &DynamicWorld, key: Cell) {
        if self.regions.contains_key(&key) {
            return;
        }
        let mut labels = Box::new([INF; (SIDE * SIDE) as usize]);
        let goal = xy(world, self.target);
        if sector(goal) == key {
            labels[offset(goal)] = 0;
            self.pending.push(Reverse((0, self.target)));
        }
        // Revisit the outer boundary of the new sector. Existing paths
        // stay valid until a shorter path through this sector is found.
        let (x, y) = (key.0 * SIDE, key.1 * SIDE);
        for d in 0..SIDE {
            for p in [
                (x - 1, y + d),
                (x + SIDE, y + d),
                (x + d, y - 1),
                (x + d, y + SIDE),
            ] {
                if let Some(i) = navigation_index(world, p.0, p.1) {
                    if let Some(side) = self.regions.get(&sector(p)) {
                        let v = side[offset(p)];
                        if v < INF {
                            self.pending.push(Reverse((v, i)));
                        }
                    }
                }
            }
        }
        self.regions.insert(key, labels);
    }
    fn read(&mut self, world: &DynamicWorld, i: usize, extend: bool) -> u32 {
        let pos = xy(world, i);
        let key = sector(pos);
        if let Some(v) = self.regions.get(&key) {
            return v[offset(pos)];
        }
        if extend && !self.missing.contains(&key) {
            self.missing.push(key)
        }
        INF
    }

    fn expand(&mut self, world: &DynamicWorld, terrain: &[u32]) {
        while let Some(Reverse((c, i))) = self.pending.pop() {
            if c != self.read(world, i, false) {
                continue;
            }
            for n in neighbors(world, i) {
                let p = xy(world, n);
                let Some(area) = self.regions.get_mut(&sector(p)) else {
                    continue;
                };
                let label = &mut area[offset(p)];
                let d = c.saturating_add(terrain[n]);
                if d < *label {
                    *label = d;
                    self.pending.push(Reverse((d, n)));
                }
            }
        }
    }
}
#[derive(Default)]
pub(crate) struct Fields {
    cache: VecDeque<Field>,
    graph: regions::Network,
}
impl Fields {
    fn expire(&mut self, tick: u64) {
        // Trigger.update checks the preceding frame's update ID.
        self.cache
            .retain(|entry| tick.wrapping_sub(entry.last_used) <= FIELD_AGE);
    }

    fn load(&mut self, q: &Query<'_>, initial: bool) -> Option<&mut Field> {
        let w = q.world;
        let hit = self
            .cache
            .iter()
            .position(|f| f.target == q.target)
            .and_then(|i| self.cache.remove(i));
        let mut field = hit.unwrap_or_else(|| Field::new(q.target));
        if initial || field.regions.is_empty() {
            let Some(areas) = self.graph.corridor(
                w,
                &q.grid.terrain,
                q.limits,
                xy(w, q.start),
                xy(w, q.target),
            ) else {
                if !field.regions.is_empty() {
                    self.cache.push_front(field)
                }
                return None;
            };
            for key in areas {
                field.open(w, key)
            }
        }
        // A lookup just outside the current corridor expands it on the
        // following worker cycle. No field is allocated for untouched sectors.
        for key in std::mem::take(&mut field.missing) {
            field.open(w, key)
        }
        field.expand(w, &q.grid.terrain);
        field.last_used = w.game_state.world_ticks.load(Ordering::Relaxed);
        let keep = field_capacity(q.grid.terrain.len());
        self.cache.truncate(keep - 1);
        self.cache.push_front(field);
        self.cache.front_mut()
    }
}

struct Query<'a> {
    world: &'a DynamicWorld,
    unit: &'a EnemyUnit,
    grid: &'a ControlCosts,
    limits: Option<Bounds>,
    target: usize,
    actual: usize,
    start: usize,
}
#[derive(Default)]
struct Waypoint {
    selected: Option<usize>,
    blocked: Option<usize>,
    unreachable: bool,
}

impl Query<'_> {
    fn select(&self, fields: &mut Fields, initial: bool, previous: Option<usize>) -> Waypoint {
        let w = self.world;
        // The completed field replaces the old one after this lookup. A
        // waypoint already chosen from it stays valid until the body moves
        // to another tile. Never open new regions in a retired field.
        let prior = previous.and_then(|key| fields.cache.iter().position(|f| f.target == key));
        let extend = prior.is_none();
        let Some(costs) = (match prior {
            Some(index) => fields.cache.get_mut(index),
            None => fields.load(self, initial),
        }) else {
            return Waypoint {
                unreachable: true,
                ..Default::default()
            };
        };
        let mut current = self.start;
        let mut found = Waypoint::default();
        let mut check = false;
        if current == self.actual {
            found.selected = Some(current);
            return found;
        }
        let drown = unit_stats(self.unit.unit_type).is_some_and(|s| s.can_drown);
        let ground = NavigationClass::for_control(self.unit.unit_type) == NavigationClass::Ground;
        let from = (self.unit.x, self.unit.y);
        for _ in 0..30 {
            let mut next = None;
            let base = costs.read(w, current, extend);
            for i in neighbors(w, current) {
                let cost = costs.read(w, i, extend);
                check |= cost == 0 || cost == INF || cost > base.saturating_add(2);
                if cost >= base || self.grid.terrain[i] >= 7000 {
                    continue;
                }
                if i == self.target || i == self.actual {
                    next = Some(i);
                    break;
                }
                if cost > 0 && next.is_none_or(|old| cost < costs.read(w, old, extend)) {
                    next = Some(i);
                }
            }
            let Some(i) = next else { break };
            if drown && self.grid.dangerous[i] && !self.grid.dangerous[current] {
                break;
            }
            if check
                && !(ground && self.grid.dangerous[current])
                && !control_ray(
                    w,
                    &self.grid.terrain,
                    from,
                    center(w, i),
                    unit_hit_size(self.unit.unit_type),
                    true,
                )
            {
                found.selected = Some(current);
                found.blocked = Some(i);
                break;
            }
            current = i;
            found.selected = Some(i);
            if i == self.target || i == self.actual {
                break;
            }
        }
        found
    }
}

fn result(dest: Option<Point>, next: Option<Cell>, unreachable: bool) -> PathfindResult {
    let (dest_x, dest_y) = dest.unwrap_or_default();
    PathfindResult {
        should_move: dest.is_some(),
        dest_x,
        dest_y,
        next,
        unreachable,
    }
}

pub(crate) fn request(
    world: &DynamicWorld,
    u: &EnemyUnit,
    destination: Point,
    shared: Point,
) -> PathfindResult {
    let from = (u.x, u.y);
    let a = coords(from);
    let b = coords(destination);
    let goal = coords(shared);
    let Some(actual) = navigation_index(world, b.0, b.1) else {
        return result(None, None, true);
    };
    let Some(start) = navigation_index(world, a.0, a.1) else {
        return result(None, None, false);
    };
    let limits = {
        let r = world.wave_rules.read();
        let bounds = r.limit_map_area.then(|| Bounds {
            left: r.limit_x,
            bottom: r.limit_y,
            right: r.limit_x.saturating_add(r.limit_width),
            top: r.limit_y.saturating_add(r.limit_height),
        });
        if bounds.is_some_and(|v| !v.contains(b)) {
            return result(None, None, true);
        }
        bounds.filter(|_| !r.is_ai_team(u.team))
    };
    let tick = world.game_state.world_ticks.load(Ordering::Relaxed);
    let now = *world.game_state.simulation_time.read();
    let revision = world.navigation_revision.load(Ordering::Relaxed);
    let requests = &world.game_state.extras.path_requests;
    let prev = requests
        .get(&u.id)
        .map(|v| *v)
        // Trigger.update discards old requests before updateId is incremented.
        .filter(|v| tick.wrapping_sub(v.last_used) <= REQUEST_AGE);
    let grid = control_costs(world, NavigationClass::for_control(u.unit_type), u.team);
    let ray = prev
        .filter(|p| p.revision == revision && p.ray_cell == Some(start))
        .map_or_else(
            || {
                control_clear_line(
                    world,
                    &grid.terrain,
                    from,
                    destination,
                    unit_hit_size(u.unit_type),
                    limits.is_none_or(|v| v.contains(a)),
                )
            },
            |p| p.direct,
        );
    if ray {
        if let Some(mut p) = prev {
            p.direct = true;
            p.ray_cell = Some(start);
            p.revision = revision;
            requests.insert(u.id, p);
        }
        return result(Some(destination), None, false);
    }
    let mut fields = grid.flows.lock();
    fields.expire(tick);
    let previous_profile =
        world.game_state.simulation_version == crate::compat_target::SimulationVersion::Previous;
    let Some(mut state) = prev.filter(|p| {
        let dx = goal.0.abs_diff(p.goal.0);
        let dy = goal.1.abs_diff(p.goal.1);
        goal == p.goal || (now - p.began < 60. && dx <= 4 && dy <= 4 && dx * dx + dy * dy <= 16)
    }) else {
        // Finish the worker's initial corridor at the submission boundary.
        // Do not return it to the controller until the following update.
        // This also handles orders replaced on consecutive frames.
        let target = navigation_index(world, goal.0, goal.1);
        let ready = target.is_some_and(|target| {
            fields
                .load(
                    &Query {
                        world,
                        unit: u,
                        grid: &grid,
                        limits,
                        target,
                        actual,
                        start,
                    },
                    true,
                )
                .is_some()
        });
        let previous_field = prev
            .filter(|p| !previous_profile && ready && p.revision == revision && p.goal != goal)
            .and_then(|p| navigation_index(world, p.goal.0, p.goal.1));
        drop(fields);
        requests.insert(
            u.id,
            PathRequest {
                goal,
                previous_field,
                last_used: tick,
                began: now,
                revision,
                ..Default::default()
            },
        );
        return result(None, None, false);
    };
    state.last_used = tick;
    state.direct = false;
    // 160.5 queries the field keyed by the moving destination, even
    // while the request still points to its old field. 160.9 keeps the
    // request key for the duration of the recompute cooldown.
    let legacy = goal != state.goal && previous_profile;
    let key = if legacy { goal } else { state.goal };
    let Some(target) = navigation_index(world, key.0, key.1) else {
        return result(None, None, true);
    };
    if let Some(field) = fields.cache.iter_mut().find(|f| f.target == target) {
        field.last_used = tick;
    } else if legacy {
        drop(fields);
        state.ray_cell = Some(start);
        requests.insert(u.id, state);
        return result(None, None, false);
    }
    let mut blocked = None;
    // A map edit invalidates the direct ray above. The last waypoint
    // stays active until the body enters the next cell.
    if state.origin != Some(start) || state.waypoint.is_none() || actual == start {
        let q = Query {
            world,
            unit: u,
            grid: &grid,
            limits,
            target,
            actual,
            start,
        };
        let choice = q.select(
            &mut fields,
            state.revision != revision,
            state.previous_field.take(),
        );
        state.unreachable = choice.unreachable;
        state.waypoint = choice.selected;
        state.origin = if choice.selected == Some(start) && choice.blocked.is_some() {
            None
        } else {
            Some(start)
        };
        blocked = choice.blocked.map(|i| xy(world, i));
    }
    drop(fields);
    state.revision = revision;
    state.ray_cell = Some(start);
    requests.insert(u.id, state);
    result(
        state.waypoint.map(|i| center(world, i)),
        blocked,
        state.unreachable,
    )
}
