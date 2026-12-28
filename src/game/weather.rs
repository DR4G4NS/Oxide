//! Initialized weather content and the schedule embedded in Rules.
//! WeatherEntry in a map is a schedule. Its live entity has a separate ID,
//! lifetime, opacity, effect clock and direction.
use serde_json::Value;
use std::sync::LazyLock;

pub(crate) const FADE: f32 = 240.;
pub(crate) const LIMIT: usize = 256;

pub(crate) struct Weather {
    pub id: i16,
    pub name: &'static str,
    pub status: i16,
    pub duration: f32,
    pub status_duration: f32,
    pub air: bool,
    pub ground: bool,
    pub force: f32,
    pub attrs: [f32; 7],
}

static CATALOG: LazyLock<Vec<Weather>> = LazyLock::new(|| {
    include_str!("weather.tsv")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
        .enumerate()
        .map(|(i, row)| {
            let mut parts = row.split('\t');
            let mut next = || parts.next().expect("missing weather field");
            let id = next().parse().unwrap();
            assert_eq!(i, id as usize);
            let name = next();
            let duration = next().parse().unwrap();
            let w = Weather {
                id,
                name,
                status: next().parse().unwrap(),
                duration,
                status_duration: next().parse().unwrap(),
                air: next().parse().unwrap(),
                ground: next().parse().unwrap(),
                force: next().parse().unwrap(),
                attrs: std::array::from_fn(|_| next().parse().unwrap()),
            };
            assert!(parts.next().is_none());
            w
        })
        .collect()
});

pub(crate) fn get(id: i16) -> Option<&'static Weather> {
    CATALOG.get(id as usize)
}
pub(crate) fn find(name: &str) -> Option<i16> {
    CATALOG.iter().find(|w| w.name == name).map(|w| w.id)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Schedule {
    pub id: i16,
    pub min_frequency: f32,
    pub max_frequency: f32,
    pub min_duration: f32,
    pub max_duration: f32,
    pub cooldown: f32,
    pub intensity: f32,
    pub always: bool,
}

impl Schedule {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        let obj = value.as_object().ok_or("expected a weather schedule")?;
        let number = |key: &str, default: f32| -> Result<f32, &'static str> {
            let Some(field) = obj.get(key) else {
                return Ok(default);
            };
            if key == "cooldown" && field.as_str() == Some("Infinity") {
                return Ok(f32::INFINITY);
            }
            field
                .as_f64()
                .map(|x| x as f32)
                .filter(|x| x.is_finite())
                .ok_or("expected finite weather parameters")
        };
        // Arc omits fields equal to those of the empty WeatherEntry.
        let id = match obj.get("weather") {
            // Explicit null survives the initial world packet. Logic
            // removes it on the first active weather update.
            Some(Value::Null) => Some(-1),
            None => find("rain"),
            Some(v) => v.as_str().and_then(find),
        }
        .ok_or("unknown weather type")?;
        let rule = Self {
            id,
            min_frequency: number("minFrequency", 0.)?,
            max_frequency: number("maxFrequency", 0.)?,
            min_duration: number("minDuration", 0.)?,
            max_duration: number("maxDuration", 0.)?,
            cooldown: number("cooldown", 0.)?,
            intensity: number("intensity", 1.)?,
            always: match obj.get("always") {
                None => false,
                Some(x) => x.as_bool().ok_or("expected boolean weather always flag")?,
            },
        };
        if [
            rule.min_duration,
            rule.max_duration,
            rule.min_frequency,
            rule.max_frequency,
        ]
        .iter()
        .any(|x| *x < 0. || *x > f32::MAX / 4.)
        {
            return Err("invalid weather interval");
        }
        Ok(rule)
    }

    pub(crate) fn json(&self) -> Value {
        let cooldown = if self.cooldown.is_infinite() {
            Value::String("Infinity".to_string())
        } else {
            Value::from(self.cooldown)
        };
        serde_json::json!({
            "weather":get(self.id).map(|weather|weather.name),
            "minFrequency":self.min_frequency, "maxFrequency":self.max_frequency,
            "minDuration":self.min_duration, "maxDuration":self.max_duration,
            "cooldown":cooldown, "intensity":self.intensity, "always":self.always
        })
    }
}

/// Terrain-derived weather uses event lifetimes. Unit statuses have a
/// separate, much shorter refresh period.
pub(crate) fn climate(
    terrain: impl Iterator<Item = (i16, i16, i16)>,
    random: &mut crate::engine::arc_rand::ArcRand,
) -> Vec<Schedule> {
    use crate::game::{
        block_names::block_name_from_id,
        content::{block_pathing, block_stats, BLOCK_COUNT},
    };
    let mut occurrences = [0u32; BLOCK_COUNT];
    let mut water = false;
    for (floor, ore, wall) in terrain {
        water |= block_stats(floor).liquid_drop == 0;
        if !block_pathing(wall).is_static {
            occurrences[floor as usize] += 1;
            if ore != 0 {
                occurrences[ore as usize] += 1;
            }
        }
    }
    let Some((id, _)) = occurrences
        .into_iter()
        .enumerate()
        .filter(|(_, n)| *n >= 30)
        .max_by_key(|(_, n)| *n)
    else {
        return vec![];
    };
    let name = block_name_from_id(id as i16).unwrap_or_default();
    let mut conditions = Vec::new();
    if name.contains("ice") || name.contains("snow") {
        conditions.push(0);
    } else if water && !name.contains("sand") {
        conditions.extend([1, 4]);
    } else if id == 39 {
        conditions.push(2);
    }
    if name.contains("spore") || name.contains("moss") || name.contains("tainted") {
        conditions.push(3);
    }
    conditions
        .into_iter()
        .map(|id| {
            let duration = get(id).unwrap().duration;
            let min_frequency = duration * 2.;
            let max_frequency = duration * 6.;
            Schedule {
                id,
                min_frequency,
                max_frequency,
                min_duration: duration / 2.,
                max_duration: duration * 1.5,
                cooldown: min_frequency + random.next_float() * (max_frequency - min_frequency),
                intensity: 1.,
                always: false,
            }
        })
        .collect()
}

/// Reject invalid live rule changes atomically. Maps may contain weather
/// contributed by a mod. Keep the entries that have a vanilla definition.
pub(crate) fn schedules(val: &Value, strict: bool) -> Result<Vec<Schedule>, &'static str> {
    let entries = val
        .as_array()
        .ok_or("expected an array of weather schedules")?;
    if entries.len() > LIMIT {
        return Err("too many weather schedules");
    }
    let mut rows = Vec::with_capacity(entries.len());
    for e in entries {
        match Schedule::parse(e) {
            Ok(row) => rows.push(row),
            Err(error) if strict => return Err(error),
            Err(_) => {}
        }
    }
    Ok(rows)
}

#[test]
fn climate_uses_event_duration_separately_from_the_status_refresh() {
    use crate::engine::arc_rand::ArcRand;
    let mut rand = ArcRand::new(68);
    let sand = climate(std::iter::repeat_n((39, 0, 0), 30), &mut rand);
    assert_eq!(sand.len(), 1);
    let event = &sand[0];
    assert_eq!(event.id, 2);
    assert_eq!(get(event.id).unwrap().status_duration, 120.);
    assert_eq!((event.min_duration, event.max_duration), (12600., 37800.));
    assert_eq!(
        (event.min_frequency, event.max_frequency),
        (50400., 151200.)
    );
    assert!((event.min_frequency..=event.max_frequency).contains(&event.cooldown));
}
