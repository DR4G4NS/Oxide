//! Reconstruct the order of the members of a newly loaded power graph.
//! Float sums in the graph, including its battery balance, follow the order
//! in which smaller networks were appended during proximity initialisation.
use super::{power_connected, power_role, power_role_vertices};
use crate::network::{
    buildings::{construction::dynamic_at, router::proximity},
    world::{BuildingIdentity, DynamicTile, DynamicWorld},
};
use std::collections::{HashMap, HashSet};

struct Networks {
    owner: Vec<usize>,
    members: Vec<Vec<usize>>,
}

impl Networks {
    fn new(len: usize) -> Self {
        Self {
            owner: (0..len).collect(),
            members: (0..len).map(|i| vec![i]).collect(),
        }
    }

    fn connect(&mut self, from: usize, to: usize) {
        let (mut source, mut dest) = (self.owner[from], self.owner[to]);
        if source == dest {
            return;
        }
        // On a tie the neighbour keeps its members first.
        if self.members[source].len() > self.members[dest].len() {
            std::mem::swap(&mut source, &mut dest);
        }
        for i in std::mem::take(&mut self.members[source]) {
            self.owner[i] = dest;
            self.members[dest].push(i);
        }
    }
}

fn first_cell(t: &DynamicTile) -> (u16, u16) {
    t.occupied
        .iter()
        .copied()
        .map(|pos| (pos as u16, (pos >> 16) as u16))
        .min()
        .unwrap_or((t.position as u16, (t.position >> 16) as u16))
}

pub(crate) fn initialize(w: &DynamicWorld) {
    initialize_with(w, proximity::local_identity);
}

pub(crate) fn initialize_with(w: &DynamicWorld, identity: impl Fn(BuildingIdentity) -> i32 + Copy) {
    let grid = power_role_vertices(w);
    let mut networks = Networks::new(grid.len());
    let mut origins = HashMap::with_capacity(grid.len());
    let mut cells = HashMap::new();
    let mut visits = HashMap::with_capacity(grid.len());
    for (i, (t, _)) in grid.iter().enumerate() {
        origins.insert(t.position, i);
        for &cell in &t.occupied {
            cells.insert(cell, i);
        }
        visits.insert(
            t.position,
            (first_cell(t), proximity::ordered_with(w, t, None, identity)),
        );
    }

    // SolidPump also asks for power connections when its *neighbour*
    // updates proximity. Include the surrounding non-power buildings.
    let mut pumps = HashSet::new();
    for (t, _) in &grid {
        if !matches!(t.block, 329 | 331) {
            continue;
        }
        pumps.insert(t.position);
        for p in visits[&t.position].1.clone() {
            if let std::collections::hash_map::Entry::Vacant(place) = visits.entry(p) {
                if let Some(other) = dynamic_at(w, p) {
                    place.insert((
                        first_cell(&other),
                        proximity::ordered_with(w, &other, None, identity),
                    ));
                }
            }
        }
    }
    let mut visits = visits.into_iter().collect::<Vec<_>>();
    visits.sort_unstable_by_key(|(p, (first, _))| (*first, *p));

    let link = |groups: &mut Networks, i: usize| {
        let t = &grid[i].0;
        for p in &t.power_links {
            if let Some(&j) = origins.get(p).or_else(|| cells.get(p)) {
                if t.team == grid[j].0.team {
                    groups.connect(i, j);
                }
            }
        }
    };
    for (p, (_, peers)) in visits {
        if let Some(&i) = origins.get(&p) {
            for q in &peers {
                if let Some(&j) = origins.get(q) {
                    if !grid[i].0.power_links.contains(q) && power_connected(w, &grid[i], &grid[j])
                    {
                        networks.connect(i, j);
                    }
                }
            }
            link(&mut networks, i);
            pumps.remove(&p);
        }
        // A neighbour not yet visited knows its saved links. Any previous
        // adjacent connection has already run in the neighbour's direction.
        for q in peers {
            if pumps.remove(&q) {
                link(&mut networks, origins[&q]);
            }
        }
    }
    let order = networks
        .members
        .into_iter()
        .flatten()
        .map(|i| grid[i].0.identity());
    install(w, order);
}

fn install(w: &DynamicWorld, order: impl Iterator<Item = BuildingIdentity>) {
    let ranks: HashMap<_, _> = order
        .enumerate()
        .map(|(rank, id)| (id.position, (id.generation, rank)))
        .collect();
    let mut meter = w.game_state.extras.power_meter.write();
    meter.next_rank = ranks.len();
    meter.ranks = ranks;
    meter.topology = None;
}

pub(crate) fn capture(w: &DynamicWorld, tiles: &[DynamicTile]) -> Vec<i32> {
    let meter = w.game_state.extras.power_meter.read();
    let mut live = tiles
        .iter()
        .filter_map(|t| {
            let &(generation, rank) = meter.ranks.get(&t.position)?;
            if generation != t.generation {
                return None;
            }
            power_role(t.block).map(|_| (rank, t.position))
        })
        .collect::<Vec<_>>();
    live.sort_unstable();
    live.into_iter().map(|(_, p)| p).collect()
}

pub(crate) fn valid(order: &[i32], tiles: &dashmap::DashMap<i32, DynamicTile>) -> bool {
    let mut seen = HashSet::new();
    order.len() <= tiles.len()
        && order
            .iter()
            .all(|p| seen.insert(*p) && tiles.get(p).is_some_and(|t| power_role(t.block).is_some()))
}

pub(crate) fn resume(w: &DynamicWorld, order: &[i32]) {
    install(
        w,
        order
            .iter()
            .filter_map(|p| w.tiles.get(p).map(|t| t.identity())),
    );
}
