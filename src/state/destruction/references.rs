//! Only a projectile handed to a processor needs an object identity.
//! The identity stays with the same timer slot when another shot uses it.
//! Combat, collisions and delayed callbacks always use the flight ID.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub(crate) struct BulletSample {
    pub kind: Option<i16>,
    pub team: u8,
    pub x: f32,
    pub y: f32,
    pub delta: (f32, f32),
    pub vx: f32,
    pub vy: f32,
    pub angle: f32,
    pub damage: f32,
    pub aim: (f32, f32),
    pub age: f32,
    pub life: f32,
}

impl BulletSample {
    fn reset(&mut self) {
        // Team and the velocity vector survive the pooled object reset.
        *self = Self {
            team: self.team,
            vx: self.vx,
            vy: self.vy,
            ..Self::default()
        };
    }

    fn valid(&self) -> bool {
        [
            self.x,
            self.y,
            self.delta.0,
            self.delta.1,
            self.vx,
            self.vy,
            self.angle,
            self.damage,
            self.aim.0,
            self.aim.1,
            self.age,
            self.life,
        ]
        .into_iter()
        .all(f32::is_finite)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
enum Place {
    Flight(i32),
    Retired(usize),
    Free(usize),
    // Still referenced, but outside the reusable pool. The original
    // handle identifies this object even if it has flown many times.
    Discarded(i32),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Binding {
    place: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sample: Option<Box<BulletSample>>,
}

#[derive(Clone, Default, Debug, Serialize)]
#[serde(transparent)]
pub(crate) struct References {
    records: BTreeMap<i32, Binding>,
    #[serde(skip)]
    index: HashMap<Place, i32>,
    #[serde(skip)]
    sweep: Option<u8>,
}

impl<'de> Deserialize<'de> for References {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let records = BTreeMap::<i32, Binding>::deserialize(deserializer)?;
        let index: HashMap<_, _> = records.iter().map(|(&key, b)| (b.place, key)).collect();
        if index.len() != records.len() {
            return Err(serde::de::Error::custom(
                "projectile object has two references",
            ));
        }
        let sweep = index
            .keys()
            .any(|p| matches!(p, Place::Discarded(_)))
            .then_some(0);
        Ok(Self {
            records,
            index,
            sweep,
        })
    }
}

impl References {
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = i32> + '_ {
        self.records.keys().copied()
    }

    /// An untouched slot first becomes observable at a bullet instruction.
    pub fn expose(&mut self, id: i32) -> i32 {
        let place = Place::Flight(id);
        *self.index.entry(place).or_insert_with(|| {
            self.records.insert(
                id,
                Binding {
                    place,
                    sample: None,
                },
            );
            id
        })
    }

    pub fn flight(&self, key: i32) -> Option<i32> {
        match self.records.get(&key).map(|b| b.place) {
            // Older saves and unpooled targets refer directly to the flight.
            None => Some(key),
            Some(Place::Flight(id)) => Some(id),
            _ => None,
        }
    }

    pub fn sample(&self, key: i32) -> Option<BulletSample> {
        self.records.get(&key)?.sample.as_deref().copied()
    }

    pub fn sample_mut(&mut self, key: i32) -> Option<&mut BulletSample> {
        self.records.get_mut(&key)?.sample.as_deref_mut()
    }

    pub(super) fn retire(
        &mut self,
        id: i32,
        slot: Option<usize>,
        read: impl FnOnce() -> BulletSample,
    ) {
        let Some(key) = self.index.remove(&Place::Flight(id)) else {
            return;
        };
        // The last observation survives until the pooling pass, even
        // when the release queue already fills the pool by itself.
        let place = slot.map_or(Place::Discarded(key), Place::Retired);
        self.records.insert(
            key,
            Binding {
                place,
                sample: Some(Box::new(read())),
            },
        );
        self.index.insert(place, key);
    }

    /// Return true only when discarded objects need a reachability check.
    pub(super) fn recycle(&mut self, free: usize, retired: usize, capacity: usize) -> bool {
        if self.records.is_empty() {
            return false;
        }
        if retired == capacity {
            // A type distinguishes this frame's releases beyond the
            // queue limit from earlier resets edited by a processor.
            for b in self.records.values_mut() {
                if matches!(b.place, Place::Discarded(_)) {
                    let sample = b.sample.as_mut().unwrap();
                    if sample.kind.is_some() {
                        sample.reset();
                        self.sweep = Some(0);
                    }
                }
            }
        }
        for i in 0..retired {
            let Some(key) = self.index.remove(&Place::Retired(i)) else {
                continue;
            };
            let b = self.records.get_mut(&key).unwrap();
            b.sample.as_mut().unwrap().reset();
            b.place = if free + i >= capacity {
                self.sweep = Some(0);
                Place::Discarded(key)
            } else {
                Place::Free(free + i)
            };
            self.index.insert(b.place, key);
        }
        match self.sweep.as_mut() {
            None => false,
            Some(0) => true,
            Some(frames) => {
                *frames -= 1;
                false
            }
        }
    }

    /// Sweep on every overflow, then occasionally while any detached
    /// references remain. Ordinary flights never scan the world for them.
    pub(crate) fn retain_discarded(&mut self, seen: &HashSet<i32>) {
        self.sweep = None;
        self.records.retain(|key, b| {
            if matches!(b.place, Place::Discarded(_)) {
                if !seen.contains(key) {
                    self.index.remove(&b.place);
                    return false;
                }
                self.sweep = Some(59);
            }
            true
        });
    }

    pub(super) fn reuse(&mut self, slot: usize, id: i32) {
        let Some(key) = self.index.remove(&Place::Free(slot)) else {
            return;
        };
        let place = Place::Flight(id);
        self.records.insert(
            key,
            Binding {
                place,
                sample: None,
            },
        );
        self.index.insert(place, key);
    }

    pub fn retain_flights(&mut self, live: &HashSet<i32>) {
        self.records.retain(|_, b| {
            if let Place::Flight(id) = b.place {
                if !live.contains(&id) {
                    self.index.remove(&b.place);
                    return false;
                }
            }
            true
        });
    }

    pub(super) fn valid(
        &self,
        next: i32,
        live: &HashSet<i32>,
        free: usize,
        retired: usize,
        known: impl Fn(i16) -> bool,
    ) -> bool {
        self.records.iter().all(|(&key, b)| {
            if !(1..next).contains(&key) || (live.contains(&key) && b.place != Place::Flight(key)) {
                return false;
            }
            match (b.place, b.sample.as_deref()) {
                (Place::Flight(id), None) => id >= key && live.contains(&id),
                (Place::Retired(i), Some(s)) => {
                    i < retired && s.kind.is_some_and(&known) && s.valid()
                }
                (Place::Free(i), Some(s)) => i < free && s.kind.is_none() && s.valid(),
                (Place::Discarded(id), Some(s)) => {
                    id == key
                        && s.valid()
                        && s.kind
                            .is_none_or(|kind| retired == super::BulletTimers::LIMIT && known(kind))
                }
                _ => false,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::BulletTimers;
    use super::*;
    use serde_json::{json, Value};

    fn live() -> BulletSample {
        BulletSample {
            kind: Some(4),
            team: 2,
            vx: -3.25,
            vy: 4.5,
            x: 52.,
            y: 60.,
            damage: 14.,
            life: 120.,
            age: 70.,
            ..Default::default()
        }
    }

    #[test]
    fn overflow_records_reset_once_stay_outside_the_free_list_and_validate() {
        let mut pool = BulletTimers::default();
        for i in 0..BulletTimers::LIMIT {
            pool.retire(-(i as i32), [i as f32; 3], || unreachable!());
        }
        pool.references.expose(10);
        pool.retire(10, [1.; 3], live);
        let valid = |p: &BulletTimers| p.valid_references(12, &HashSet::new(), |kind| kind == 4);
        assert!(valid(&pool));
        assert_eq!(pool.references.sample(10).unwrap().x, 52.);
        let mut broken = pool.clone();
        broken.retired.pop();
        assert!(!valid(&broken));
        let mut raw = serde_json::to_value(&pool).unwrap();
        raw["references"]["10"]["place"]["Discarded"] = json!(11);
        assert!(!valid(&serde_json::from_value(raw).unwrap()));
        assert!(pool.next_frame());
        pool.references.retain_discarded(&HashSet::from([10]));
        assert!(valid(&pool));
        let sample = pool.references.sample_mut(10).unwrap();
        assert_eq!((sample.kind, sample.x, sample.team), (None, 0., 2));
        sample.damage = 75.;
        for i in (0..BulletTimers::LIMIT).rev() {
            assert_eq!(pool.allocate(20 + i as i32), [i as f32; 3]);
            pool.retire(20 + i as i32, [0.; 3], || unreachable!());
        }
        assert_eq!(pool.allocate(25_000), [0.; 3]);
        assert!(!pool.next_frame());
        assert_eq!(pool.references.sample(10).unwrap().damage, 75.);
        assert_eq!(pool.references.flight(10), None);
        pool.references.retain_discarded(&HashSet::new());
        assert!(pool.references.is_empty());
        assert!(pool.references.index.is_empty());
    }

    #[test]
    fn shot_identity_stays_with_the_timer_slot_between_ordinary_rounds() {
        // Start with the former representation, including a timer that
        // was already free before a processor first requested a handle.
        let mut pool: BulletTimers =
            serde_json::from_value(json!({"free":[[1,0,0]],"retired":[]})).unwrap();
        assert!(serde_json::to_value(&pool)
            .unwrap()
            .get("references")
            .is_none());
        let key = pool.references.expose(10);
        pool.retire(10, [9.; 3], live);
        pool.retire(11, [11.; 3], live);
        assert_eq!(pool.references.sample(key).unwrap().x, 52.);
        assert_eq!(pool.allocate(12), [1., 0., 0.]);
        let raw = serde_json::to_vec(&pool).unwrap();
        let mut pool: BulletTimers = serde_json::from_slice(&raw).unwrap();
        pool.next_frame();
        let freed = pool.references.sample(key).unwrap();
        assert_eq!((freed.team, freed.vx, freed.vy), (2, -3.25, 4.5));
        assert_eq!((freed.x, freed.life, freed.kind), (0., 0., None));
        assert_eq!(pool.allocate(13), [11.; 3]);
        assert_eq!(pool.references.flight(key), None);
        assert_eq!(pool.allocate(14), [9.; 3]);
        assert_eq!(pool.references.flight(key), Some(14));
        assert_eq!(pool.references.expose(14), key);
        pool.retire(14, [7.; 3], live);
        pool.next_frame();
        assert_eq!(pool.allocate(15), [7.; 3]);
        assert_eq!(pool.references.flight(key), Some(15));
    }

    #[test]
    fn reference_slots_are_exclusive_in_bounds_and_attached_to_known_flights() {
        let mut pool = BulletTimers::default();
        pool.references.expose(10);
        let ids = HashSet::from([10]);
        assert!(pool.valid_references(12, &ids, |_| true));
        assert!(!pool.valid_references(10, &ids, |_| true));
        assert!(!pool.valid_references(12, &HashSet::new(), |_| true));
        pool.retire(10, [9.; 3], live);
        let ok = |p: &BulletTimers| p.valid_references(12, &HashSet::new(), |id| id == 4);
        assert!(ok(&pool));
        assert!(!pool.valid_references(12, &ids, |_| true));
        assert!(!pool.valid_references(12, &HashSet::new(), |_| false));
        let mut duplicate = serde_json::to_value(&pool).unwrap();
        duplicate["references"]["11"] = duplicate["references"]["10"].clone();
        assert!(serde_json::from_value::<BulletTimers>(duplicate).is_err());
        for field in ["retired", "free"] {
            if field == "free" {
                pool.next_frame();
            }
            let raw = serde_json::to_value(&pool).unwrap();
            let mut missing = raw.clone();
            missing[field] = json!([]);
            assert!(!ok(&serde_json::from_value(missing).unwrap()));
            let mut invalid = raw;
            invalid["references"]["10"]["sample"] = Value::Null;
            assert!(!ok(&serde_json::from_value(invalid).unwrap()));
        }
        pool.references.sample_mut(10).unwrap().age = f32::NAN;
        assert!(!ok(&pool));
    }
}
