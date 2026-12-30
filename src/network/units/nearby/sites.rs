//! BlockIndexer keeps each team's tree until the next map load. A fresh
//! tree over surviving sites loses the swap removals and the order of
//! first appearance of teams. The ordered flag lists used for block
//! snapshots also track registration, independently of tree splits.
//! Queries still check the live block, owner, fog and health.
pub(crate) mod checkpoint;
use super::{Entry, Region, CAPACITY, MIN_SIDE};
use crate::{
    game::content::{block_size, block_stats},
    network::{buildings::construction::building_world_center, world::DynamicWorld},
};
use std::collections::HashMap;

/// Fetch the origins that can overlap a circular scan, then release the
/// registry lock before visiting any tiles. Allow for rounding at a
/// multiblock edge. Callers still apply the exact range and eligibility.
pub(crate) fn candidates(
    world: &DynamicWorld,
    at: (f32, f32),
    range: f32,
    allow: impl Fn(u8) -> bool,
) -> Option<Vec<i32>> {
    if !range.is_finite() || range < 0. {
        return None;
    }
    let extent = range + 1.;
    let mut positions = Vec::new();
    world.strategy.target_sites.read().as_ref()?.visit_rect(
        [at.0 - extent, at.1 - extent, 2. * extent, 2. * extent],
        allow,
        |pos| positions.push(pos),
    );
    Some(positions)
}

#[derive(Debug, Default)]
struct Bucket {
    count: usize,
    local: Vec<Entry<i32>>,
    branches: Option<Box<[Bucket; 4]>>,
}

impl Bucket {
    fn add(&mut self, bounds: Region, site: Entry<i32>) {
        if self.branches.is_none()
            && self.count == CAPACITY
            && bounds.width > MIN_SIDE
            && bounds.height > MIN_SIDE
        {
            let mut next: Box<[Bucket; 4]> = Box::default();
            let mut slot = 0;
            while slot < self.local.len() {
                if let Some(q) = bounds.quadrant(&self.local[slot]) {
                    next[q].add(bounds.child(q), self.local.swap_remove(slot));
                } else {
                    slot += 1;
                }
            }
            self.branches = Some(next);
        }

        self.count += 1;
        if let (Some(children), Some(q)) = (&mut self.branches, bounds.quadrant(&site)) {
            children[q].add(bounds.child(q), site);
        } else {
            self.local.push(site);
        }
    }

    fn remove(&mut self, bounds: Region, site: Entry<i32>) {
        if let (Some(children), Some(q)) = (&mut self.branches, bounds.quadrant(&site)) {
            children[q].remove(bounds.child(q), site);
        } else if let Some(slot) = self.local.iter().position(|e| e.value == site.value) {
            self.local.swap_remove(slot);
        } else {
            return;
        }
        self.count -= 1;
        // The collapse test runs against the count before removal.
        // At five survivors a branch can therefore still be subdivided.
        if self.count < CAPACITY {
            if let Some(mut children) = self.branches.take() {
                // Merge the bottom row first. A rectangular search, in
                // contrast, starts with the top row, then the residents.
                for q in [2, 3, 0, 1] {
                    self.local.append(&mut children[q].local);
                }
            }
        }
    }

    fn visit_rect(&self, bounds: Region, area: Region, visit: &mut impl FnMut(i32)) {
        if let Some(children) = &self.branches {
            for (i, child) in children.iter().enumerate() {
                let region = bounds.child(i);
                if child.count > 0 && area.intersects(region) {
                    child.visit_rect(region, area, visit);
                }
            }
        }
        for site in &self.local {
            if area.overlaps(site) {
                visit(site.value);
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct Buildings {
    bounds: Region,
    teams: Vec<(u8, Bucket)>,
    sites: HashMap<i32, (usize, i16, u64)>,
    next_registration: u64,
    edited: bool,
}

fn geometry(position: i32, block: i16) -> Entry<i32> {
    let (x, y) = building_world_center(position, block);
    Entry {
        x,
        y,
        size: f32::from(block_size(block)) * 8.,
        value: position,
    }
}

impl Buildings {
    pub(crate) fn new(world: &DynamicWorld) -> Self {
        Self {
            bounds: Region::bounds(world, 0.),
            teams: Vec::new(),
            sites: HashMap::new(),
            next_registration: 0,
            edited: false,
        }
    }

    pub(crate) fn baseline(&mut self) {
        self.edited = false;
    }

    /// Moving a building between teams re-registers it even when the
    /// physical building and its generation have not changed.
    pub(crate) fn registration(&self, pos: i32) -> Option<u64> {
        self.sites.get(&pos).map(|entry| entry.2)
    }

    /// The block paired with a position returned by visit_rect under
    /// this read guard. Ownership and health can change independently.
    pub(crate) fn block(&self, position: i32) -> Option<i16> {
        self.sites.get(&position).map(|entry| entry.1)
    }

    pub(crate) fn register(&mut self, team: u8, pos: i32, block: i16) {
        if let Some(&(slot, old, _)) = self.sites.get(&pos) {
            if old == block && self.teams[slot].0 == team {
                return;
            }
            self.retire(pos);
        }
        if block <= 0 || !block_stats(block).has_building {
            return;
        }
        let site = geometry(pos, block);
        if !self.bounds.overlaps(&site) {
            return;
        }
        let index = self
            .teams
            .iter()
            .position(|t| t.0 == team)
            .unwrap_or_else(|| {
                self.teams.push((team, Bucket::default()));
                self.teams.len() - 1
            });
        self.teams[index].1.add(self.bounds, site);
        self.sites
            .insert(pos, (index, block, self.next_registration));
        self.next_registration += 1;
        self.edited = true;
    }

    pub(crate) fn retire(&mut self, pos: i32) {
        if let Some((index, block, _)) = self.sites.remove(&pos) {
            self.edited = true;
            self.teams[index]
                .1
                .remove(self.bounds, geometry(pos, block));
        }
    }

    pub(crate) fn visit_rect(
        &self,
        rect: [f32; 4],
        allow: impl Fn(u8) -> bool,
        mut visit: impl FnMut(i32),
    ) {
        let [left, bottom, width, height] = rect;
        let area = Region {
            left,
            bottom,
            width,
            height,
        };
        for (team, layer) in &self.teams {
            if allow(*team) {
                layer.visit_rect(self.bounds, area, &mut visit);
            }
        }
    }
}
