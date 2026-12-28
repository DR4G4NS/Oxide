//! Decode editor tags. An absent recipe and an explicitly empty list have
//! different meanings, including on maps written before build 83.
use super::{noise::Noise, TERRAIN};
use crate::engine::{arc_json::arc_json_to_strict, world_stream::block_name_fallback};
use crate::game::block_names::block_id_from_name as id;
use serde_json::Value;

#[derive(Debug)]
pub(super) enum Filter {
    Scatter {
        on: i16,
        floor: i16,
        block: i16,
        chance: f32,
    },
    Ore {
        target: i16,
        ore: i16,
        noise: Noise,
    },
    Paint {
        target: i16,
        block: i16,
        floor: i16,
        noise: Noise,
    },
    River {
        target: i16,
        block: i16,
        floor: i16,
        second: i16,
        threshold: f32,
        noise: Noise,
    },
    Terrain {
        block: i16,
        floor: i16,
        magnitude: f32,
        circle: f32,
        noise: Noise,
    },
    Mirror {
        angle: i32,
        rotate: bool,
        axes: [f32; 2],
    },
    Clear {
        target: i16,
        replace: i16,
        ignore: i16,
    },
    Limit {
        cores: bool,
        count: usize,
    },
    Blend {
        radius: i32,
        block: i16,
        floor: i16,
        ignore: i16,
    },
    Median {
        radius: i32,
        percentile: f32,
        ores: bool,
    },
    Distort {
        scale: f32,
        magnitude: f32,
    },
    Path {
        radius: i32,
        block: i16,
    },
    Logic {
        code: String,
        repeat: bool,
    },
}

fn defaults() -> Vec<Filter> {
    let mut list = vec![];
    for (floor, tile) in TERRAIN.iter().enumerate() {
        if tile.decoration != 0 {
            list.push(Filter::Scatter {
                on: floor as i16,
                floor: 0,
                block: tile.decoration,
                chance: 0.013,
            });
        }
    }
    for (ore, tile) in TERRAIN.iter().enumerate() {
        if tile.default_ore {
            list.push(Filter::Ore {
                target: 0,
                ore: ore as i16,
                noise: Noise {
                    scale: tile.scale,
                    octaves: 2.,
                    falloff: 0.3,
                    threshold: tile.threshold,
                    tilt: 0.,
                },
            });
        }
    }
    list
}

fn parse(obj: &Value) -> Option<Filter> {
    let name = obj.get("class")?.as_str()?.rsplit('.').next()?;
    let class = name
        .strip_suffix("Filter")
        .unwrap_or(name)
        .to_ascii_lowercase();
    let num = |key: &str, fallback: f32| {
        obj.get(key)
            .and_then(|v| {
                v.as_f64()
                    .map(|n| n as f32)
                    .or_else(|| v.as_str()?.parse().ok())
            })
            .filter(|v| v.is_finite())
            .unwrap_or(fallback)
    };
    let block = |key: &str, fallback: &str| {
        let value = obj.get(key).and_then(Value::as_str).unwrap_or(fallback);
        id(block_name_fallback(value)).unwrap_or(0)
    };
    let noise = |scale, threshold, octaves, falloff| Noise {
        scale: num("scl", scale),
        threshold: num("threshold", threshold),
        octaves: num("octaves", octaves).clamp(0., 32.),
        falloff: num("falloff", falloff),
        tilt: num("tilt", 0.),
    };
    let radius = |default| num("radius", default).clamp(0., 32.) as i32;
    let target = block("target", "air");
    let ignore = block("ignore", "air");
    Some(match class.as_str() {
        "scatter" => Filter::Scatter {
            on: block("flooronto", "air"),
            floor: block("floor", "air"),
            block: block("block", "air"),
            chance: num("chance", 0.013),
        },
        "ore" => Filter::Ore {
            target,
            ore: block("ore", "ore-copper"),
            noise: noise(23., 0.81, 2., 0.3),
        },
        "noise" => Filter::Paint {
            target,
            block: block("block", "stone-wall"),
            floor: block("floor", "stone"),
            noise: noise(40., 0.5, 3., 0.5),
        },
        "terrain" => Filter::Terrain {
            block: block("block", "stone-wall"),
            floor: block("floor", "air"),
            magnitude: num("magnitude", 1.),
            circle: num("circleScl", 2.1),
            noise: noise(40., 0.9, 3., 0.5),
        },
        "rivernoise" => Filter::River {
            target,
            block: block("block", "sand-wall"),
            floor: block("floor", "shallow-water"),
            second: block("floor2", "deep-water"),
            threshold: num("threshold2", 0.1),
            noise: noise(40., 0., 1., 0.5),
        },
        "corespawn" | "enemyspawn" => Filter::Limit {
            cores: class == "corespawn",
            count: num("amount", 1.) as usize,
        },
        "clear" => Filter::Clear {
            target: block("target", "stone"),
            replace: block("replace", "air"),
            ignore,
        },
        "mirror" => Filter::Mirror {
            angle: num("angle", 45.) as i32,
            rotate: obj.get("rotate").and_then(Value::as_bool).unwrap_or(false),
            axes: [num("axisX", 0.5), num("axisY", 0.5)],
        },
        "blend" => Filter::Blend {
            radius: radius(2.),
            block: block("block", "sand-floor"),
            floor: block("floor", "sand-water"),
            ignore,
        },
        "median" | "oremedian" => Filter::Median {
            radius: radius(2.),
            percentile: num("percentile", 0.5).clamp(0., 1.),
            ores: class == "oremedian",
        },
        "distort" => Filter::Distort {
            scale: num("scl", 40.),
            magnitude: num("mag", 5.),
        },
        "spawnpath" => Filter::Path {
            radius: radius(3.),
            block: block("block", "air"),
        },
        "logic" => Filter::Logic {
            repeat: obj.get("loop").and_then(Value::as_bool).unwrap_or(false),
            code: obj
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        _ => return None,
    })
}

pub(super) fn filters(tags: &[(String, String)]) -> Vec<Filter> {
    let tag = |k: &str| {
        tags.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    let raw = tag("genfilters").unwrap_or("");
    if raw.is_empty() {
        let build = tag("build")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(-1);
        return if build != -1 && build < 83 {
            vec![]
        } else {
            defaults()
        };
    }
    match serde_json::from_str::<Value>(&arc_json_to_strict(raw)) {
        Ok(Value::Array(entries)) => entries
            .iter()
            .map(parse)
            .collect::<Option<_>>()
            .unwrap_or_else(defaults),
        Ok(Value::Object(v)) if v.is_empty() => vec![],
        _ => defaults(),
    }
}
