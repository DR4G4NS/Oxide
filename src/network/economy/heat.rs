//! Heat travels across shared edges. A conductor reads the current output of
//! each neighbor before asking it to update. Only the first visit in a tick
//! advances it, including in networks with a closed path.
use super::{
    crafting::{self, Craft},
    offset_position,
};
use crate::network::outbound::FrameEmit;
use crate::{
    game::{
        content::{block_placement, block_stats},
        production::recipe,
    },
    network::{
        buildings::{construction::block_footprint, data::BuildingData},
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub(crate) fn handles(id: i16) -> bool {
    matches!(id,201..=208|210|212..=215|315|323|324|418)
}
fn conductor(id: i16) -> bool {
    matches!(id, 206..=208)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Conductor {
    heat: f32,
    // Direct inputs suffice to test a return path. Do not materialize a
    // copy of the entire upstream network in every building.
    inputs: Vec<i32>,
}
impl Conductor {
    pub(crate) fn valid(&self, id: i16) -> bool {
        conductor(id)
            && self.heat.is_finite()
            && self.heat >= 0.
            && self.inputs.len() <= 4 * usize::from(block_stats(id).size)
    }
    fn get(t: &DynamicTile) -> Option<&Self> {
        match t.building_data.as_deref() {
            Some(BuildingData::Conductor(c)) => Some(c),
            _ => None,
        }
    }
}

pub(super) fn legacy(t: &DynamicTile) -> f32 {
    if t.output_liquid_amount > 0. || t.mass_driver_rotation == 90. {
        t.output_liquid_amount.max(0.)
    } else {
        t.mass_driver_rotation.max(0.)
    }
}
pub(crate) fn sense(t: &DynamicTile) -> f32 {
    if let Some(run) = super::generators::Run::get(t) {
        return run.heat;
    }
    if let Some(c) = Craft::get(t) {
        return c.heat;
    }
    Conductor::get(t).map_or_else(|| legacy(t), |c| c.heat)
}

pub(crate) fn approach(x: f32, target: f32, step: f32) -> f32 {
    x + (target - x).clamp(-step, step)
}

/// Relative heading of two building centers, in half-tile coordinates.
pub(super) fn relative(from: &DynamicTile, to: &DynamicTile) -> u8 {
    let center = |t: &DynamicTile| {
        let extra = i32::from(block_stats(t.block).size % 2 == 0);
        (
            (t.position >> 16) * 2 + extra,
            i32::from(t.position as i16) * 2 + extra,
        )
    };
    let (x, y) = center(from);
    let (nx, ny) = center(to);
    if (nx - x).abs() > (ny - y).abs() {
        if nx > x {
            0
        } else {
            2
        }
    } else if ny > y {
        1
    } else {
        3
    }
}

#[derive(Clone, Copy)]
struct Link {
    source: i32,
    width: f32,
    points: f32,
    split: bool,
}

struct Network {
    nodes: HashMap<i32, DynamicTile>,
    links: HashMap<i32, Vec<Link>>,
    updated: HashSet<i32>,
}
impl Network {
    fn new(w: &DynamicWorld, extra: Option<i32>) -> Self {
        // Read-only queries need just the consumer and its immediate
        // neighbors. The footprint index is built before the first tick
        // and updated by placement and removal.
        let nodes: HashMap<i32, DynamicTile> = if let Some(k) =
            extra.filter(|_| !w.tile_footprint.is_empty())
        {
            let mut result = HashMap::new();
            if let Some(consumer) = w.tiles.get(&k).map(|t| t.clone()) {
                let cells = block_footprint(w, k, consumer.block).unwrap_or_else(|| vec![k]);
                for p in cells {
                    for side in 0..4 {
                        let cell = offset_position(p, side);
                        let other = w.tile_footprint.get(&cell).map_or(cell, |origin| *origin);
                        if other != k && !result.contains_key(&other) {
                            if let Some(input) = w.tiles.get(&other).filter(|q| handles(q.block)) {
                                result.insert(other, input.clone());
                            }
                        }
                    }
                }
                result.insert(k, consumer);
            }
            result
        } else {
            w.tiles
                .iter()
                .filter(|t| handles(t.block) || Some(t.position) == extra)
                .map(|t| (t.position, t.clone()))
                .collect()
        };
        let mut cells = HashMap::new();
        let mut body = HashMap::new();
        for (&k, t) in &nodes {
            let area = if t.occupied.is_empty() {
                block_footprint(w, k, t.block).unwrap_or_else(|| vec![k])
            } else {
                t.occupied.clone()
            };
            for &p in &area {
                cells.insert(p, k);
            }
            body.insert(k, area);
        }
        let mut links = HashMap::new();
        for (&k, t) in &nodes {
            if matches!(t.block, 315 | 324) || block_stats(t.block).heat_output > 0. {
                continue;
            }
            let mut contacts = HashMap::new();
            for &p in &body[&k] {
                for side in 0..4 {
                    if let Some(&other) = cells.get(&offset_position(p, side)).filter(|&&o| o != k)
                    {
                        *contacts.entry(other).or_insert(0u8) += 1;
                    }
                }
            }
            let mut row = vec![];
            for (source, points) in contacts {
                let input = &nodes[&source];
                let stats = block_stats(input.block);
                if input.team != t.team
                    || !conductor(input.block)
                        && !matches!(input.block, 315 | 324)
                        && stats.heat_output <= 0.
                {
                    continue;
                }
                let split = recipe(input.block).is_some_and(|r| r.split);
                let dir = relative(t, input);
                if block_placement(input.block).rotate
                    && if split {
                        dir == input.rotation
                    } else {
                        (dir + 2) % 4 != input.rotation
                    }
                {
                    continue;
                }
                row.push(Link {
                    source,
                    width: f32::from(stats.size),
                    points: f32::from(points.min(stats.size).min(block_stats(t.block).size)),
                    split,
                });
            }
            row.sort_unstable_by_key(|l| (nodes[&l.source].generation, l.source));
            links.insert(k, row);
        }
        Self {
            nodes,
            links,
            updated: HashSet::new(),
        }
    }
    fn cycle(&self, source: i32, target: i32) -> bool {
        if !conductor(self.nodes[&target].block) || !conductor(self.nodes[&source].block) {
            return false;
        }
        let mut stack = vec![source];
        let mut seen = HashSet::new();
        while let Some(key) = stack.pop() {
            if key == target {
                return true;
            }
            if seen.insert(key) {
                if let Some(state) = self.nodes.get(&key).and_then(Conductor::get) {
                    stack.extend_from_slice(&state.inputs);
                }
            }
        }
        false
    }

    fn contribution(&self, key: i32, l: Link) -> f32 {
        if self.cycle(l.source, key) {
            return 0.;
        }
        let source = &self.nodes[&l.source];
        // Logic senses the internal temperature. Neighboring buildings
        // receive the separately ramped heat output.
        let amount = if source.block == 315 {
            super::generators::Run::get(source).map_or(0., |r| r.heat_output)
        } else {
            sense(source)
        };
        let q = amount / l.width * l.points;
        if l.split {
            q / 3.
        } else {
            q
        }
    }

    fn input(&mut self, key: i32) -> f32 {
        let relay = conductor(self.nodes[&key].block);
        if relay && !self.updated.insert(key) {
            return sense(&self.nodes[&key]);
        }
        // Use an explicit stack. The chain length is controlled by map data.
        let mut work = vec![(key, 0usize, 0f32, vec![])];
        while let Some((pos, index, total, inputs)) = work.last_mut() {
            let node = &self.nodes[pos];
            let relay = conductor(node.block);
            let active = !relay || node.enabled;
            if let Some(&link) = self
                .links
                .get(pos)
                .and_then(|list| list.get(*index))
                .filter(|_| active)
            {
                *index += 1;
                *total += self.contribution(*pos, link);
                if conductor(self.nodes[&link.source].block) {
                    if relay {
                        inputs.push(link.source);
                    }
                    if self.updated.insert(link.source) {
                        work.push((link.source, 0, 0., vec![]));
                    }
                }
            } else {
                let (p, _, heat, inputs) = work.pop().unwrap();
                if relay {
                    let target = self.nodes.get_mut(&p).unwrap();
                    target.mass_driver_rotation = heat;
                    target.building_data = Some(Box::new(BuildingData::Conductor(Conductor {
                        heat,
                        inputs,
                    })));
                }
                if work.is_empty() {
                    return heat;
                }
            }
        }
        0.
    }
}

/// Query heat for consumers updated separately, such as turrets. This read
/// must not advance a conductor outside the building update phase.
pub(crate) fn erekir_heat_at(w: &DynamicWorld, pos: i32) -> f32 {
    let net = Network::new(w, Some(pos));
    net.links
        .get(&pos)
        .into_iter()
        .flatten()
        .map(|&l| net.contribution(pos, l))
        .sum()
}

pub(crate) fn simulate_heat_network(
    w: &DynamicWorld,
    delta: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    advance(w, &crate::network::outbound::NOOP, delta, power)
}
pub(crate) fn advance(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    delta: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut net = Network::new(w, None);
    let mut order: Vec<_> = net.nodes.keys().copied().collect();
    order.sort_unstable_by_key(|k| (net.nodes[k].generation, *k));
    let mut changed = false;
    for k in order {
        let Some(t) = w
            .tiles
            .get(&k)
            .filter(|t| !t.modifiers.editor_placed && t.identity() == net.nodes[&k].identity())
            .map(|q| q.clone())
        else {
            continue;
        };
        let b = block_stats(t.block);
        if t.block == 315 {
            continue;
        }
        if t.block == 418 {
            if let Some(mut tile) = w.tiles.get_mut(&k).filter(|q| q.identity() == t.identity()) {
                update_heat_source(&mut tile, delta);
                net.nodes.insert(k, tile.clone());
                changed = true;
            }
        } else if matches!(t.block, 323 | 324) {
            let received = if t.block == 323 { net.input(k) } else { 0. };
            changed |= super::generators::advance(w, out, t, delta, received);
            if let Some(after) = w.tiles.get(&k) {
                net.nodes.insert(k, after.clone());
            }
        } else if conductor(t.block) {
            if t.enabled {
                net.input(k);
            }
        } else {
            let heat = if b.heat_output <= 0. {
                net.input(k)
            } else {
                0.
            };
            let status = power.get(&k).copied().unwrap_or(0.);
            changed |= crafting::advance(w, t, delta, status, heat);
            if b.heat_output > 0. {
                if let Some(after) = w.tiles.get(&k) {
                    net.nodes.insert(k, after.clone());
                }
            }
        }
    }
    for k in net.updated {
        let result = &net.nodes[&k];
        if let Some(mut live) = w
            .tiles
            .get_mut(&k)
            .filter(|t| t.identity() == result.identity())
        {
            changed |= Conductor::get(&live) != Conductor::get(result);
            live.mass_driver_rotation = result.mass_driver_rotation;
            live.building_data = result.building_data.clone();
        }
    }
    changed
}
pub(crate) fn update_heat_source(tile: &mut DynamicTile, dt: f32) {
    let stats = crate::game::content::block_stats(tile.block);
    let dt = dt.max(0.);
    let eff = f32::from(tile.enabled);
    let warm_step = stats.warmup_speed * dt;
    tile.transport_progress += (eff - tile.transport_progress).clamp(-warm_step, warm_step);
    tile.production_progress = (tile.production_progress + dt * eff / stats.craft_time) % 1.0;
    let heat_step = stats.heat_rate * dt * dt;
    tile.output_liquid_amount +=
        (stats.heat_output * eff - tile.output_liquid_amount).clamp(-heat_step, heat_step);
    tile.mass_driver_rotation = tile.output_liquid_amount;
}
