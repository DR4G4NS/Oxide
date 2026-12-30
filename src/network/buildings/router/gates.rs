//! A sorter or gate makes its choice immediately. Unloaders need that
//! choice while the source still owns the item, even for a return loop.
use super::instant;
use crate::network::{
    buildings::construction::project_at,
    economy::{
        accept_logistics_item_from, configured_item, conveyor_facing_edge, offset_position,
        spec::can_receive, tile_relative_to,
    },
    world::{core_team_at_position, BuildingIdentity, DynamicTile, DynamicWorld},
};

/// Hold only the fields needed after releasing the tile guard.
pub(crate) struct Selector {
    id: BuildingIdentity,
    block: i16,
    team: u8,
    enabled: bool,
    rotation: u8,
    selected: Option<i16>,
}

struct Exit {
    target: i32,
    toggle: u8,
}

impl Selector {
    pub(crate) fn read(t: &DynamicTile) -> Self {
        Self {
            id: t.identity(),
            block: t.block,
            team: t.team,
            enabled: t.enabled,
            rotation: t.rotation,
            selected: configured_item(&t.config),
        }
    }

    fn select(&self, world: &DynamicWorld, from: i32, item: i16, depth: u8) -> Option<Exit> {
        let position = self.id.position;
        let (prior, edge) = project_at(world, from, |source| {
            (
                instant(source.block),
                conveyor_facing_edge(source, position).unwrap_or(from),
            )
        })
        .unwrap_or((false, from));
        let forward = tile_relative_to(edge, position)?;
        let gate = matches!(self.block, 268 | 269);
        let axis = if gate { (forward + 2) % 4 } else { forward };
        let straight = offset_position(position, forward);
        let open = |p| {
            if let Some((block, team)) = project_at(world, p, |other| (other.block, other.team)) {
                if prior && instant(block) || (gate && team != self.team) {
                    return false;
                }
            } else if core_team_at_position(world, p) != Some(self.team) {
                return false;
            }
            can_receive(world, p, item, Some(position), depth)
        };
        let exit = |target, toggle| {
            if project_at(world, target, |other| other.team).is_some_and(|team| team != self.team) {
                return None;
            }
            Some(Exit { target, toggle })
        };
        let direct = if gate {
            open(straight)
        } else {
            let selected = self.selected == Some(item);
            if (selected != (self.block == 265)) == self.enabled {
                return if open(straight) {
                    exit(straight, 0)
                } else {
                    None
                };
            }
            false
        };
        if direct && (self.block == 269) != self.enabled {
            return exit(straight, 0);
        }
        let a = offset_position(position, (axis + 3) % 4);
        let b = offset_position(position, (axis + 1) % 4);
        let mask = 1 << axis;
        match (open(a), open(b)) {
            (false, false) if direct => exit(straight, 0),
            (false, false) => None,
            (true, false) => exit(a, 0),
            (false, true) => exit(b, 0),
            (true, true) => exit(if self.rotation & mask == 0 { a } else { b }, mask),
        }
    }

    /// Advance the selector only on a delivered tie.
    fn commit(&self, world: &DynamicWorld, mask: u8) {
        if mask == 0 {
            return;
        }
        if let Some(mut live) = world
            .tiles
            .get_mut(&self.id.position)
            .filter(|b| b.identity() == self.id && b.block == self.block && b.team == self.team)
        {
            live.rotation ^= mask;
        }
    }

    pub(crate) fn route(
        self,
        world: &DynamicWorld,
        from: i32,
        item: i16,
        depth: u8,
        send: bool,
    ) -> bool {
        let Some(exit) = self.select(world, from, item, depth) else {
            return false;
        };
        if !send {
            return true;
        }
        if !accept_logistics_item_from(world, exit.target, item, Some(self.id.position), depth) {
            return false;
        }
        self.commit(world, exit.toggle);
        true
    }
}

/// Reserve neither source nor destination. Decide which outlet is open,
/// then debit one item and validate final admission. A refusal refunds
/// the debit without moving a gate cursor.
pub(in crate::network::buildings) struct Delivery {
    from: i32,
    to: i32,
    depth: u8,
    cursors: Vec<(Selector, u8)>,
}

impl Delivery {
    pub(in crate::network::buildings) fn plan(
        world: &DynamicWorld,
        from: i32,
        to: i32,
        block: i16,
        item: i16,
    ) -> Option<Self> {
        let mut path = Self {
            from,
            to,
            depth: 0,
            cursors: Vec::new(),
        };
        if !instant(block) {
            return Some(path);
        }
        loop {
            let selector = project_at(world, path.to, |t| {
                instant(t.block).then(|| Selector::read(t))
            })
            .flatten();
            let Some(gate) = selector else {
                return (path.depth > 0).then_some(path);
            };
            // An instant input cannot lead to a second instant output.
            if path.depth >= 2 {
                return None;
            }
            path.depth += 1;
            let exit = gate.select(world, path.from, item, path.depth)?;
            path.from = gate.id.position;
            path.to = exit.target;
            if exit.toggle != 0 {
                path.cursors.push((gate, exit.toggle));
            }
        }
    }

    pub(in crate::network::buildings) fn send(self, world: &DynamicWorld, item: i16) -> bool {
        if !accept_logistics_item_from(world, self.to, item, Some(self.from), self.depth) {
            return false;
        }
        for (gate, mask) in self.cursors.into_iter().rev() {
            gate.commit(world, mask);
        }
        true
    }
}
