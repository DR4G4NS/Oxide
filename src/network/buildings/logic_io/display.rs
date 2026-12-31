//! A panel keeps its own queue when another display becomes the root.
//! Drawing and sensing use the last link established by a building turn.
//! In particular a removed root can still receive a flush until the next
//! neighbour update, even if a new building now occupies the same cell.
use super::{super::router::proximity, logic_stats, DynamicTile, DynamicWorld};
use crate::network::world::BuildingIdentity;
use parking_lot::Mutex;
use std::{collections::HashSet, sync::Arc};

#[derive(Default)]
pub(crate) struct DisplayQueue {
    pub commands: Vec<u64>,
    pub operations: i64,
}

type Queue = Arc<Mutex<DisplayQueue>>;

struct Layout {
    width: usize,
    height: usize,
    root: Queue,
    team: u8,
    pending: bool,
}

#[derive(Default)]
pub(crate) struct Display {
    generation: u64,
    own: Queue,
    layout: Option<Layout>,
    neighbors: Option<Vec<i32>>,
}

impl Display {
    fn at(&mut self, generation: u64) -> &mut Self {
        if self.generation != generation {
            *self = Self {
                generation,
                ..Default::default()
            };
        }
        self
    }
}

pub(crate) fn display_queue(w: &DynamicWorld, id: BuildingIdentity) -> Queue {
    let mut entry = w.logic_display_commands.entry(id.position).or_default();
    let display = entry.at(id.generation);
    display
        .layout
        .as_ref()
        .map_or(&display.own, |l| &l.root)
        .clone()
}

pub(crate) fn display_size(w: &DynamicWorld, t: &DynamicTile) -> (usize, usize) {
    let stats = logic_stats(t.block);
    if stats.frame > 0 {
        if let Some(dimensions) = w
            .logic_display_commands
            .get(&t.position)
            .filter(|d| d.generation == t.generation)
            .and_then(|d| d.layout.as_ref().map(|l| (l.width, l.height)))
        {
            return dimensions;
        }
    }
    let side = stats.side - 2 * stats.frame;
    (side, side)
}

// Existing neighbours come from the same proximity set as routers.
// Later attachments append in construction order. This decides which
// panel retains drawing counters in an L without a lower-left corner.
pub(crate) fn display_edges(w: &DynamicWorld, id: BuildingIdentity, order: Vec<i32>) {
    let mut entry = w.logic_display_commands.entry(id.position).or_default();
    let panel = entry.at(id.generation);
    panel.neighbors = Some(order);
    if let Some(layout) = &mut panel.layout {
        layout.pending = true;
    }
}

pub(crate) fn append_display(w: &DynamicWorld, t: &DynamicTile, pos: i32) {
    let mut order = ordered(w, t.identity(), Some(pos));
    if !order.contains(&pos) {
        order.push(pos);
    }
    let mut entry = w.logic_display_commands.entry(t.position).or_default();
    entry.at(t.generation).neighbors = Some(order);
}

fn ordered(w: &DynamicWorld, id: BuildingIdentity, skip: Option<i32>) -> Vec<i32> {
    if let Some(order) = w
        .logic_display_commands
        .get(&id.position)
        .filter(|d| d.generation == id.generation)
        .and_then(|d| d.neighbors.clone())
    {
        return order;
    }
    // The first update after a bulk map load has no placement callbacks.
    let Some(tile) = w.tiles.get(&id.position).map(|t| t.clone()) else {
        return vec![];
    };
    let order = proximity::ordered_peers(w, &tile, skip);
    display_edges(w, id, order.clone());
    order
}

fn adjacent(
    w: &DynamicWorld,
    id: BuildingIdentity,
    team: u8,
) -> impl Iterator<Item = BuildingIdentity> + '_ {
    ordered(w, id, None).into_iter().filter_map(move |p| {
        w.tiles
            .get(&p)
            .filter(|t| t.block == 439 && t.team == team)
            .map(|t| t.identity())
    })
}

pub(crate) fn update_display(w: &DynamicWorld, t: &DynamicTile) -> bool {
    if w.logic_display_commands.get(&t.position).is_some_and(|d| {
        d.generation == t.generation
            && d.layout
                .as_ref()
                .is_some_and(|l| !l.pending && l.team == t.team)
    }) {
        return false;
    }
    let mut root = t.identity();
    let mut low = (t.position >> 16, i32::from(t.position as i16));
    let mut high = low;
    let mut todo = vec![root];
    let mut members = HashSet::from([root]);
    while let Some(id) = todo.pop() {
        let (x, y) = (id.position >> 16, i32::from(id.position as i16));
        if x < root.position >> 16 || y < i32::from(root.position as i16) {
            root = id;
        }
        low = (low.0.min(x), low.1.min(y));
        high = (high.0.max(x), high.1.max(y));
        for next in adjacent(w, id, t.team) {
            if members.insert(next) {
                todo.push(next);
            }
        }
    }
    let stats = logic_stats(t.block);
    let dimension = |n: i32| (n + 1) as usize * stats.side - 2 * stats.frame;
    let queue = w
        .logic_display_commands
        .entry(root.position)
        .or_default()
        .at(root.generation)
        .own
        .clone();
    for member in members {
        let mut entry = w.logic_display_commands.entry(member.position).or_default();
        entry.at(member.generation).layout = Some(Layout {
            root: queue.clone(),
            team: t.team,
            pending: false,
            width: dimension(high.0 - low.0),
            height: dimension(high.1 - low.1),
        });
    }
    // Layout and drawing counters are transient, absent from save files.
    false
}
