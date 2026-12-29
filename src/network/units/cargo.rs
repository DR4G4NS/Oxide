//! Manifold routes. Controllers pick the largest stack with a live
//! destination. They keep the same target across partial deliveries.
use super::{integrate_world_velocity, steering, tether};
use crate::{
    engine::arc_rand::ArcRand,
    game::{content::block_stats, unit_types::unit_stats},
    network::{
        buildings::{construction::building_world_center, distribution::cargo_filter},
        economy::{inventory_add, inventory_remove, inventory_total},
        outbound::FrameEmit,
        wire::{encode_take_items_frame, encode_transfer_item_to_frame},
        world::{BuildingIdentity, DynamicTile, DynamicWorld, EnemyUnit},
    },
};
use serde::{Deserialize, Serialize};

const LOADER: i16 = 281;
const PAD: i16 = 282;
const MANIFOLD: i16 = 62;
const DROP_PERIOD: f32 = 90.;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Flight {
    destination: Option<BuildingIdentity>,
    filter: i16,
    cursor: usize,
    wait: f32,
    search: f32,
    delivery: f32,
}

struct Stop {
    id: BuildingIdentity,
    team: u8,
    item: i16,
    stale: bool,
}

fn due(last: &mut f32, now: f32, period: f32) -> bool {
    if now >= *last && now - *last < period {
        return false;
    }
    *last = now;
    true
}

fn approach(w: &DynamicWorld, u: &mut EnemyUnit, t: &DynamicTile, dt: f32) -> bool {
    let point = building_world_center(t.position, t.block);
    steering::approach(w, u, point, 6., 20., true, dt);
    (u.x - point.0).powi(2) + (u.y - point.1).powi(2) < 400.
}

impl Flight {
    pub(super) fn new(id: i32, now: f32) -> Self {
        // Keep the two independent Arc interval phases reproducible across
        // restarts without advancing combat or map generation randomness.
        let mut rng = ArcRand::new(i64::from(id));
        Self {
            destination: None,
            filter: -1,
            cursor: 0,
            wait: 0.,
            search: now - rng.next_float() * 40.,
            delivery: now - rng.next_float() * 60.,
        }
    }

    fn alternatives(stops: &[Stop], team: u8, item: i16) -> Vec<&Stop> {
        stops
            .iter()
            .filter(|s| s.team == team && s.item == item)
            .collect()
    }

    fn choose(&mut self, stops: &[Stop], home: &DynamicTile) -> Option<(i16, i32)> {
        self.destination = None;
        self.filter = -1;
        let mut inventory = home.inventory.clone();
        inventory.retain(|&(_, n)| n > 0);
        inventory.sort_by_key(|&(id, n)| (std::cmp::Reverse(n), id));
        let mut fallback = None;
        for (item, count) in inventory {
            let targets = Self::alternatives(stops, home.team, item);
            for i in 0..targets.len() {
                let target = targets[(self.cursor % targets.len() + i) % targets.len()];
                self.destination = Some(target.id);
                self.filter = item;
                fallback = Some((item, count));
                if !target.stale {
                    return fallback;
                }
            }
        }
        fallback
    }

    fn next(&mut self, stops: &[Stop], team: u8, item: i16, after: usize) -> usize {
        self.filter = item;
        let targets = Self::alternatives(stops, team, item);
        self.destination = targets.first().map(|t| t.id);
        for i in 0..targets.len() {
            let index = (after % targets.len() + i + 1) % targets.len();
            if !targets[index].stale {
                self.destination = Some(targets[index].id);
                return index;
            }
        }
        0
    }

    fn load(&mut self, run: &Route, unit: &mut EnemyUnit, home: &DynamicTile) {
        if !approach(run.world, unit, home, run.dt)
            || home.inventory.is_empty()
            || !due(&mut self.search, run.now, 40.)
        {
            return;
        }
        let Some((item, n)) = self.choose(run.stops, home) else {
            return;
        };
        let amount = n.min(unit_stats(MANIFOLD).unwrap().item_capacity);
        let taken = run
            .world
            .tiles
            .get_mut(&home.position)
            .filter(|t| {
                t.identity() == home.identity() && t.team == unit.team && t.stored_amount == unit.id
            })
            .is_some_and(|mut t| inventory_remove(&mut t.inventory, item, amount));
        if taken {
            unit.set_stack(item, amount);
            if let Ok(frame) = encode_take_items_frame(home.position, item, amount, unit.id) {
                run.out.broadcast(frame);
            }
        }
    }

    fn unload(&mut self, run: &Route, unit: &mut EnemyUnit, item: i16, n: i32) {
        let Some(target) = self.destination else {
            if due(&mut self.search, run.now, 40.) {
                self.next(run.stops, unit.team, item, 0);
                if self.destination.is_none() {
                    unit.clear_stack();
                }
            }
            return;
        };
        let Some(t) = run
            .world
            .tiles
            .get(&target.position)
            .filter(|t| {
                t.block == PAD
                    && t.team == unit.team
                    && t.identity() == target
                    && cargo_filter(t) == self.filter
            })
            .map(|t| t.clone())
        else {
            self.destination = None;
            return;
        };
        if !approach(run.world, unit, &t, run.dt) || !due(&mut self.delivery, run.now, DROP_PERIOD)
        {
            return;
        }
        let Some(mut pad) =
            run.world.tiles.get_mut(&target.position).filter(|p| {
                p.identity() == target && p.team == unit.team && cargo_filter(p) == item
            })
        else {
            self.destination = None;
            return;
        };
        let amount =
            n.min((block_stats(PAD).item_capacity - inventory_total(&pad.inventory)).max(0));
        if amount > 0 {
            inventory_add(&mut pad.inventory, item, amount);
        }
        drop(pad);
        if amount > 0 {
            unit.set_stack(item, n - amount);
            if let Ok(frame) = encode_transfer_item_to_frame(
                unit.id,
                item,
                amount,
                unit.x,
                unit.y,
                target.position,
            ) {
                run.out.broadcast(frame);
            }
        }
        if amount < n {
            self.wait += DROP_PERIOD;
        }
        if amount == n || self.wait >= 120. {
            self.cursor = self.next(run.stops, unit.team, item, self.cursor);
            self.wait = 0.;
            if self.destination.is_none() {
                unit.clear_stack();
            }
        }
    }
}

struct Route<'a> {
    world: &'a DynamicWorld,
    out: &'a dyn FrameEmit,
    stops: &'a [Stop],
    dt: f32,
    now: f32,
}

impl Route<'_> {
    fn guide(&self, u: &mut EnemyUnit, home: &DynamicTile) {
        let mut flight = u
            .tether
            .as_mut()
            .and_then(|t| t.flight.take())
            .unwrap_or_else(|| Flight::new(u.id, self.now));
        match u.items.iter().copied().find(|&(_, n)| n > 0) {
            Some((item, n)) => flight.unload(self, u, item, n),
            None => flight.load(self, u, home),
        }
        if let Some(link) = u.tether.as_mut() {
            link.flight = Some(flight);
        }
    }
    fn tick(&self, home: &DynamicTile) -> bool {
        let w = self.world;
        let id = home.stored_amount;
        if !tether::claim(w, home, id, MANIFOLD) {
            return false;
        }
        let Some(mut u) = w.enemies.get(&id).map(|u| u.clone()) else {
            return false;
        };
        let drag = crate::network::combat::terrain_drag(w, &u);
        integrate_world_velocity(w, self.out, &mut u, self.dt, drag);
        steering::visuals(w, &mut u, None, self.dt);
        self.guide(&mut u, home);
        let Some(mut live) = w
            .enemies
            .get_mut(&id)
            .filter(|l| l.unit_type == MANIFOLD && l.team == home.team)
        else {
            return false;
        };
        live.tether = u.tether;
        live.items = u.items;
        live.velocity_x = u.velocity_x;
        live.velocity_y = u.velocity_y;
        live.x = u.x;
        live.y = u.y;
        live.rotation = u.rotation;
        live.elevation = u.elevation;
        true
    }
}

fn locations(w: &DynamicWorld) -> Vec<Stop> {
    let mut stops: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| t.block == PAD)
        .map(|t| Stop {
            id: t.identity(),
            team: t.team,
            item: cargo_filter(&t),
            stale: t.ammo_units > 0.5,
        })
        .collect();
    stops.sort_by_key(|s| (s.id.generation, s.id.position as i16, s.id.position >> 16));
    stops
}

/// The descent step already integrated position, drag and wobble.
pub(crate) fn descending(w: &DynamicWorld, out: &dyn FrameEmit, u: &mut EnemyUnit, dt: f32) {
    let pos = tether::position(Some(w), u);
    let Some(home) = w
        .tiles
        .get(&pos)
        .filter(|t| t.block == LOADER)
        .map(|t| t.clone())
    else {
        return;
    };
    let stops = locations(w);
    let run = Route {
        world: w,
        out,
        stops: &stops,
        dt,
        now: *w.game_state.simulation_time.read(),
    };
    run.guide(u, &home);
}

/// Manifolds compete for capacity in Groups.unit order. Share the ordered
/// stop list for the pass, but read stock and identity again at each drop.
#[derive(Default)]
pub(crate) struct Turns {
    stops: Option<Vec<Stop>>,
}

impl Turns {
    pub(crate) fn update(
        &mut self,
        w: &DynamicWorld,
        out: &dyn FrameEmit,
        u: &EnemyUnit,
        dt: f32,
    ) -> bool {
        // BuildingTetherc runs in this drone's own group slot. A loader
        // being carried references the empty tile, which can never own it.
        if tether::position(None, u) == crate::network::economy::payload::EMPTY_TILE {
            return tether::leave_carrier(w, out, u);
        }
        let home = match u.tether.as_deref() {
            Some(_) => w
                .tiles
                .get(&tether::position(None, u))
                .filter(|t| t.block == LOADER && t.stored_amount == u.id)
                .map(|t| t.clone()),
            // A loader restored from a legacy checkpoint may bind by id.
            None => w
                .tiles
                .iter()
                .find(|t| t.block == LOADER && t.stored_amount == u.id)
                .map(|t| t.clone()),
        };
        let Some(home) = home else { return false };
        let route = Route {
            world: w,
            out,
            stops: self.stops.get_or_insert_with(|| locations(w)),
            dt: dt.max(0.),
            now: *w.game_state.simulation_time.read(),
        };
        route.tick(&home)
    }
}

#[cfg(test)]
pub(crate) fn advance(w: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> bool {
    let mut turns = Turns::default();
    let mut changed = false;
    for id in w.updating_unit_ids() {
        let unit = w
            .enemies
            .get(&id)
            .filter(|u| u.unit_type == MANIFOLD)
            .map(|u| u.clone());
        if let Some(u) = unit {
            changed |= turns.update(w, out, &u, dt);
        }
    }
    changed
}
