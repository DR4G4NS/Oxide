//! BlockIndexer keeps each team's tree until the next map load. A fresh
//! tree over surviving sites loses the swap removals and the order of
//! first appearance of teams. Keep only geometry here. Queries still
//! check live block, owner, fog and health before consulting this order.
pub(crate) mod checkpoint;
use super::{Entry, Region, CAPACITY, MIN_SIDE};
use crate::{
    game::content::{block_size, block_stats},
    network::{buildings::construction::building_world_center, world::DynamicWorld},
};
use std::collections::HashMap;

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
    sites: HashMap<i32, (usize, i16)>,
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
            edited: false,
        }
    }

    pub(crate) fn baseline(&mut self) {
        self.edited = false;
    }

    pub(crate) fn register(&mut self, team: u8, pos: i32, block: i16) {
        if let Some(&(slot, old)) = self.sites.get(&pos) {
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
        self.sites.insert(pos, (index, block));
        self.edited = true;
    }

    pub(crate) fn retire(&mut self, pos: i32) {
        if let Some((index, block)) = self.sites.remove(&pos) {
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
