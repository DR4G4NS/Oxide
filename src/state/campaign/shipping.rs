//! Per-sector resource flows. Each sample covers a second of game time.
//! A shipment belongs to its launch sector until the payload expires.
use super::{invalid, Base, Campaign, Stock, ITEMS};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Result};

const WINDOW: usize = 60;
pub(crate) const TURN: f32 = 7200.;
const CORE: usize = 0;
const MADE: usize = 1;
const SENT: usize = 2;
const RECEIVED: usize = 3;
type Counts = [i32; 4];
type Rates = [f32; 4];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct Flow {
    counters: Counts,
    samples: Vec<Counts>,
    cursor: usize,
    mean: Rates,
    // After Sector.loadInfo, all 60 slots initially hold the stored
    // fractional mean. Only persist the fill until every slot is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fill: Option<Rates>,
}

impl Flow {
    fn add(&mut self, channel: usize, n: i32) {
        self.counters[channel] = self.counters[channel].saturating_add(n);
    }

    fn refresh(&mut self, available: f32) {
        let frame = std::mem::take(&mut self.counters);
        if self.samples.len() == WINDOW {
            self.samples[self.cursor] = frame;
            self.cursor = (self.cursor + 1) % WINDOW;
        } else {
            self.samples.push(frame);
        }
        if self.samples.len() == WINDOW {
            self.fill = None;
        }
        for (channel, mean) in self.mean.iter_mut().enumerate() {
            let mut sum = self.samples.iter().map(|s| s[channel] as f32).sum::<f32>();
            if let Some(fill) = self.fill {
                // WindowedMean sums in array order, rounding each addition.
                for _ in self.samples.len()..WINDOW {
                    sum += fill[channel];
                }
            }
            *mean = sum / WINDOW as f32;
        }
        self.mean[CORE] = self.mean[CORE].min(self.mean[MADE]);
        self.mean[SENT] = self.mean[SENT].min(self.mean[MADE] + (-self.mean[CORE]).max(0.));
        self.mean[RECEIVED] = self.mean[RECEIVED].min(available);
    }

    fn valid(&self) -> bool {
        self.samples.len() <= WINDOW
            && self.cursor < WINDOW
            && (self.cursor == 0 || self.samples.len() == WINDOW)
            && (self.fill.is_none() || self.samples.len() < WINDOW)
            && self.fill.iter().chain([&self.mean]).all(|rates| {
                rates
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= i32::MAX as f32)
                    && rates[MADE..].iter().all(|v| *v >= 0.)
            })
            && self
                .samples
                .iter()
                .chain([&self.counters])
                .all(|s| s[MADE..].iter().all(|&v| v >= 0))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct LegacyFlight {
    elapsed: f32,
    cargo: Stock,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) enum Location {
    Pickup,
    EmptyTile,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Request {
    pub pos: i32,
    pub generation: u64,
    pub item: i16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried: Option<Location>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Freight {
    sampled_at: f32,
    /// The first SectorInfo update allocates a production entry for every
    /// item, including those with zero production. These survive loadInfo.
    sampled_production: bool,
    // A statistics entry can outlive the last positive import sample.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tracks_imports: bool,
    // The active sector reads this table until the next Universe turn.
    // A named checkpoint resumes mid-turn. A cold start discards it.
    #[serde(skip_serializing_if = "Option::is_none")]
    import_rates: Option<[f32; ITEMS]>,
    // Early revision 15 campaign checkpoints stored the active age only.
    #[serde(rename = "elapsed", skip_serializing_if = "Option::is_none")]
    carried: Option<f32>,
    flows: BTreeMap<usize, Flow>,
    // Older host checkpoints stored only cargo and age on the base.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    flights: Vec<LegacyFlight>,
    pub timers: [f32; ITEMS],
    pub waiting: Vec<Request>,
    /// Units and buildings share the first landing pad update of each frame.
    #[serde(skip)]
    pub queue_updated: bool,
}

impl Freight {
    pub fn validate(&self) -> Result<()> {
        if !self.sampled_at.is_finite()
            || self.sampled_at < 0.
            || self.carried.is_some_and(|n| !(0. ..=120.).contains(&n))
            || self
                .flows
                .iter()
                .any(|(&i, flow)| i >= ITEMS || !flow.valid())
            || self
                .flights
                .iter()
                .any(|f| !(0. ..120.).contains(&f.elapsed) || f.cargo.iter().any(|&n| n < 0))
            || self.import_rates.iter().flatten().any(|v| {
                // No source can exceed one sector's maximum sample.
                let sources = crate::game::campaign::grid::CELLS.len() as f32;
                !(0. ..=sources * i32::MAX as f32).contains(v)
            })
            || self.timers.iter().any(|n| !n.is_finite() || *n < 0.)
            || self.waiting.iter().any(|r| {
                r.item as usize >= ITEMS || r.carried.is_some() && r.retired_priority.is_none()
            })
        {
            return Err(invalid("invalid sector shipping data"));
        }
        Ok(())
    }

    pub fn core(&mut self, item: i16, n: i32) {
        self.flows.entry(item as usize).or_default().add(CORE, n);
    }

    pub fn produce(&mut self, item: i16, n: i32) {
        self.flows.entry(item as usize).or_default().add(MADE, n);
    }

    pub fn receive(&mut self, item: i16, n: i32) {
        self.tracks_imports = true;
        self.flows
            .entry(item as usize)
            .or_default()
            .add(RECEIVED, n);
    }

    pub fn depart(&mut self, active_pads: bool) {
        // Pad requests belong to this instance of the map.
        self.flights.clear();
        self.waiting.clear();
        self.queue_updated = false;
        if !active_pads {
            self.clear_exports();
        }
    }

    fn clear_exports(&mut self) {
        for flow in self.flows.values_mut() {
            flow.mean[SENT] = 0.;
            flow.counters[SENT] = 0;
            if let Some(fill) = &mut flow.fill {
                fill[SENT] = 0.;
            }
            for frame in &mut flow.samples {
                frame[SENT] = 0;
            }
        }
    }

    pub fn exports(&self) -> [f32; ITEMS] {
        let mut result = [0.; ITEMS];
        for (&item, flow) in &self.flows {
            result[item] = flow.mean[SENT];
        }
        result
    }

    #[cfg(test)]
    pub fn rates(&self, item: usize) -> Rates {
        self.flows.get(&item).map_or([0.; 4], |flow| flow.mean)
    }

    fn advance(&mut self, dt: f32, has_target: bool) -> Stock {
        let mut shipped: Stock = [0; ITEMS];
        self.flights.retain_mut(|f| {
            f.elapsed += dt;
            if f.elapsed < 120. {
                return true;
            }
            if has_target {
                for (i, &n) in f.cargo.iter().enumerate().filter(|&(_, n)| *n > 0) {
                    shipped[i] = shipped[i].saturating_add(n);
                    self.flows.entry(i).or_default().add(SENT, n);
                }
            }
            false
        });
        shipped
    }
}

impl Base {
    fn credit(&mut self, amounts: &Stock) {
        for (index, &n) in amounts.iter().enumerate() {
            if n != 0 {
                self.adjust(index, n);
            }
        }
    }
}

impl Campaign {
    /// The sector JSON persists rates and import cooldowns. Sample
    /// buffers, unreported deltas and landing requests are process-local.
    /// Named checkpoints and in-process travel keep their live histories.
    pub fn restart_freight(&mut self, active_pads: bool) {
        self.freight_time = 0.;
        for (id, base) in &mut self.bases {
            let freight = &mut base.freight;
            freight.sampled_at = 0.;
            freight.import_rates = None;
            freight.carried = None;
            freight.waiting.clear();
            freight.queue_updated = false;
            if !active_pads && self.active.as_ref() == Some(id) {
                freight.clear_exports();
            }
            for flow in freight.flows.values_mut() {
                *flow = Flow {
                    mean: flow.mean,
                    fill: (flow.mean != [0.; 4]).then_some(flow.mean),
                    ..Default::default()
                };
            }
        }
    }

    pub fn freight(&mut self) -> Option<&mut Freight> {
        self.bases
            .get_mut(self.active.as_ref()?)
            .filter(|b| b.has_core)
            .map(|b| &mut b.freight)
    }

    pub fn legacy(&self) -> bool {
        self.legacy_pads
            && self
                .active
                .as_ref()
                .is_some_and(|s| s.starts_with("serpulo-"))
    }

    pub fn imports(&mut self) -> [f32; ITEMS] {
        let Some(freight) = self.freight() else {
            return [0.; ITEMS];
        };
        if let Some(rates) = freight.import_rates {
            return rates;
        }
        let rates = self.source_rates();
        self.freight().unwrap().import_rates = Some(rates);
        rates
    }

    /// Entering a sector or changing its supply routes refreshes a
    /// previously observed table. Leave a first read lazy.
    pub fn refresh_imports(&mut self) {
        if self.freight().is_some_and(|f| f.import_rates.is_some()) {
            let rates = self.source_rates();
            self.freight().unwrap().import_rates = Some(rates);
        }
    }

    fn source_rates(&self) -> [f32; ITEMS] {
        let mut rates = [0.; ITEMS];
        if let Some(active) = &self.active {
            let mut sources: Vec<_> = self
                .bases
                .iter()
                .filter(|(_, b)| b.has_core && b.destination.as_ref() == Some(active))
                .collect();
            // Planet.sectors iterates numeric indices, including those above 99.
            sources.sort_unstable_by_key(|(id, _)| super::playable(id).unwrap().1);
            for (_, base) in sources {
                if base
                    .freight
                    .flows
                    .values()
                    .map(|f| f.mean[SENT])
                    .sum::<f32>()
                    < 0.01
                {
                    continue;
                }
                for (&i, flow) in &base.freight.flows {
                    rates[i] += flow.mean[SENT];
                }
            }
        }
        rates
    }

    /// A pad reads its destination at removal, so redirection also
    /// affects cargo that is already above the launch site.
    pub fn settle_launches(&mut self, team: u8, flights: &[crate::state::launch::Flight]) {
        let legacy = self.legacy();
        let Some(id) = self.active.as_ref() else {
            return;
        };
        let Some(source) = self.bases.get_mut(id) else {
            return;
        };
        let Some(to) = source.destination.clone().filter(|to| to != id) else {
            return;
        };
        let mut cargo: Stock = [0; ITEMS];
        for flight in flights.iter().filter(|f| f.team == team) {
            for &(item, n) in &flight.cargo {
                let i = item as usize;
                cargo[i] = cargo[i].saturating_add(n);
                source.freight.flows.entry(i).or_default().add(SENT, n);
            }
        }
        if legacy {
            if let Some(target) = self.bases.get_mut(&to).filter(|b| b.has_core) {
                target.credit(&cargo);
            }
        }
    }

    /// Universe advances only the played planet. Return live credits to
    /// the caller so it can apply them without holding the progress lock.
    fn turn(&mut self) -> Stock {
        let active = self.active.clone().unwrap();
        let planet = super::playable(&active).unwrap().0;
        let legacy = self.legacy();
        let mut incoming = BTreeMap::<String, Stock>::new();
        let seconds = TURN / 60.;
        if legacy {
            for (key, base) in &self.bases {
                if key == &active || !base.captured() || super::playable(key).unwrap().0 != planet {
                    continue;
                }
                if let Some(dest) = base
                    .destination
                    .as_ref()
                    .filter(|to| self.bases.get(*to).is_some_and(|b| b.has_core))
                {
                    let cargo = incoming.entry(dest.clone()).or_default();
                    for (item, flow) in &base.freight.flows {
                        cargo[*item] =
                            cargo[*item].saturating_add((flow.mean[SENT] * seconds) as i32);
                    }
                }
            }
        }
        // Production may cap exports as a supplier runs dry. An already
        // active landing pad sees caps from lower indices this turn and
        // those from higher indices on the next refresh.
        let mut order: Vec<_> = self
            .bases
            .iter()
            .filter_map(|(id, b)| {
                let (p, i) = super::playable(id)?;
                (b.has_core && p == planet).then(|| (i, id.clone()))
            })
            .collect();
        order.sort_unstable_by_key(|&(i, _)| i);
        for (_, key) in order {
            if key == active {
                self.refresh_imports();
                continue;
            }
            let base = self.bases.get_mut(&key).unwrap();
            let arrivals = incoming.remove(&key).unwrap_or_default();
            base.credit(&arrivals);
            if base.captured() {
                for (i, &arrived) in arrivals.iter().enumerate() {
                    let rate = base
                        .freight
                        .flows
                        .get(&i)
                        .map_or(0., |flow| flow.mean[CORE]);
                    if rate != 0. || (base.freight.sampled_production && base.overflow[i] > 0) {
                        base.adjust(i, (rate * seconds) as i32);
                    }
                    if legacy && rate < 0. && base.items[i] == 0 {
                        let flow = base.freight.flows.get_mut(&i).unwrap();
                        flow.mean[SENT] = flow.mean[SENT].min(arrived as f32 / seconds);
                    }
                }
            }
        }
        incoming.remove(&active).unwrap_or_default()
    }

    /// Sample the previous frame before advancing time. Payloads already
    /// in the entity group expire before this frame's buildings update.
    pub fn advance(&mut self, dt: f32) -> (Stock, bool) {
        let now = self.freight_time as f32;
        let Some(freight) = self.freight() else {
            return ([0; ITEMS], false);
        };
        freight.queue_updated = false;
        if now - freight.sampled_at + freight.carried.unwrap_or(0.) >= 60.
            || now < freight.sampled_at
        {
            // Old checkpoints predate tracks_imports. A recorded rate or
            // an unreported delivery also means an import statistic exists.
            freight.tracks_imports |= freight
                .flows
                .values()
                .any(|f| f.mean[RECEIVED] > 0. || f.counters[RECEIVED] != 0);
            let rates = if freight.tracks_imports {
                self.imports()
            } else {
                [0.; ITEMS]
            };
            let current = self.freight().unwrap();
            current.sampled_at = now;
            current.sampled_production = true;
            current.carried = None;
            for (&i, flow) in &mut current.flows {
                flow.refresh(rates[i]);
            }
        }
        self.freight_time += f64::from(dt);
        self.turn_time += dt;
        let due = self.turn_time >= TURN;
        let live = if due {
            self.turn_time = 0.;
            self.turn()
        } else {
            [0; ITEMS]
        };
        let base = self.bases.get_mut(self.active.as_ref().unwrap()).unwrap();
        if !base.freight.flights.is_empty() {
            let cargo = base.freight.advance(dt, base.destination.is_some());
            let destination = base.destination.clone();
            if self.legacy() {
                if let Some(target) = destination
                    .and_then(|id| self.bases.get_mut(&id))
                    .filter(|b| b.has_core)
                {
                    target.credit(&cargo);
                }
            }
        }
        (live, due)
    }
}

#[cfg(test)]
impl Freight {
    pub(crate) fn production_delta(&self, item: usize) -> i32 {
        self.flows.get(&item).map_or(0, |flow| flow.counters[MADE])
    }
    pub(crate) fn core_delta(&self, item: usize) -> i32 {
        self.flows.get(&item).map_or(0, |flow| flow.counters[CORE])
    }

    pub(crate) fn source(&mut self, item: usize, core: f32, export: f32) {
        let flow = self.flows.entry(item).or_default();
        flow.mean = [core, core.max(0.) + export, export, 0.];
    }
}

#[cfg(test)]
mod tests;
