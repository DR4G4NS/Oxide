//! Headless objective markers. Visibility is stored as -1 or an enabled
//! index. MapMarkers.read rebuilds the three client draw lists from it.
use super::{
    executor::{lvar_bool, printi_to_string},
    Expr, LObject, LVar, WorldView,
};
use crate::engine::world_stream::{self, markers as bin};
use bin::{boolean, float, integer, number, object, read_text, text, Fields};
use std::sync::atomic::Ordering;

#[derive(Clone, Debug)]
pub struct Spec {
    pub action: Option<Action>,
    pub id: Expr,
    pub operands: [Expr; 3],
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Make(&'static str),
    Set(&'static str),
}

impl Action {
    pub(super) fn make(key: &str) -> Option<Self> {
        Some(Self::Make(match key {
            "ShapeText" | "shapeText" => "ShapeText",
            "point" | "Point" | "minimap" | "Minimap" => "Minimap",
            "shape" | "Shape" => "Shape",
            "text" | "Text" => "Text",
            "line" | "Line" => "Line",
            "texture" | "Texture" => "Texture",
            "quad" | "Quad" => "Quad",
            "light" | "Light" => "Light",
            _ => return None,
        }))
    }
    pub(super) fn set(key: &str) -> Option<Self> {
        [
            "remove",
            "world",
            "minimap",
            "light",
            "autoscale",
            "pos",
            "endPos",
            "drawLayer",
            "color",
            "radius",
            "stroke",
            "outline",
            "rotation",
            "shape",
            "arc",
            "flushText",
            "fontSize",
            "textHeight",
            "textAlign",
            "lineAlign",
            "labelFlags",
            "texture",
            "textureSize",
            "posi",
            "uvi",
            "colori",
        ]
        .into_iter()
        .find(|name| *name == key)
        .map(Self::Set)
    }
}

fn numeric(value: &LVar) -> Option<f64> {
    (!value.isobj || !matches!(value.objval, LObject::Null)).then(|| value.num())
}

fn enabled(value: f64) -> bool {
    (value as f32).abs() > 0.000001
}
fn scale(value: f64) -> f32 {
    value as f32 * 8.
}
fn rgba(value: f64) -> Vec<u8> {
    text(&format!("{:08x}", value.to_bits() as u32))
}
fn packed(value: f64) -> f32 {
    f32::from_bits((value.to_bits() as u32).swap_bytes() & 0xfeff_ffff)
}

fn visibility(fields: &mut Fields, key: &str, a: f64) {
    let on = enabled(a);
    let value = if key == "autoscale" {
        boolean(on)
    } else {
        integer(if on { 1 } else { -1 })
    };
    fields.insert(key.into(), value);
}

fn update_quad(fields: &mut Fields, key: &str, [a, b, c]: [Option<f64>; 3]) {
    let mut points = match fields.get("vertices") {
        Some(raw) => match bin::vertices(raw) {
            Ok(points) => points,
            Err(_) => return,
        },
        None => {
            let mut v = [0.; 24];
            for point in v.as_chunks_mut::<6>().0 {
                point[2] = f32::from_bits(0xfeff_ffff);
            }
            v
        }
    };
    let Some(first) = a else { return };
    let i = first as i32;
    match key {
        // The headless Quad implementation uses the first argument on
        // both axes. Indexed updates use x and y independently.
        "pos" => {
            points[0] = scale(first);
            if b.is_some() {
                points[1] = scale(first);
            }
        }
        "color" => {
            for point in points.as_chunks_mut::<6>().0 {
                point[2] = packed(first);
            }
        }
        "posi" | "colori" if (0..4).contains(&i) => {
            let base = i as usize * 6;
            if key == "colori" {
                if let Some(color) = b {
                    points[base + 2] = packed(color);
                }
            } else {
                if let Some(x) = b {
                    points[base] = scale(x);
                }
                if let Some(y) = c {
                    points[base + 1] = scale(y);
                }
            }
        }
        // UV coordinates are remapped by the graphical client.
        _ => return,
    }
    fields.insert("vertices".into(), bin::quad(points));
}

fn label(fields: &mut Fields, key: &str, a: Option<f64>, b: Option<f64>) {
    let mut flags = fields.get("flags").and_then(|v| number(v)).unwrap_or(3.) as u8;
    for (value, bit) in [(a, if key == "outline" { 2 } else { 1 }), (b, 2)] {
        if let Some(on) = value.map(enabled) {
            if on {
                flags |= bit;
            } else {
                flags &= !bit;
            }
        }
        if key == "outline" {
            break;
        }
    }
    fields.insert("flags".into(), integer(i32::from(flags)));
}

fn apply(fields: &mut Fields, class: &str, key: &str, values: [Option<f64>; 3]) {
    let [a, b, c] = values;
    if matches!(key, "world" | "minimap" | "light" | "autoscale") {
        if let Some(value) = a {
            visibility(fields, key, value);
        }
        return;
    }
    if class == "Quad" && key != "drawLayer" {
        return update_quad(fields, key, values);
    }
    let labels = matches!(class, "Text" | "ShapeText");
    match key {
        "pos" => return bin::point(fields, "pos", a.map(scale), b.map(scale)),
        "endPos" if class == "Line" => return bin::point(fields, key, a.map(scale), b.map(scale)),
        "posi" if class == "Line" && a.is_some() => {
            match a.unwrap() as i32 {
                0 => bin::point(fields, "pos", b.map(scale), c.map(scale)),
                1 => bin::point(fields, "endPos", b.map(scale), c.map(scale)),
                _ => {}
            }
            return;
        }
        "outline" | "labelFlags" if labels => return label(fields, key, a, b),
        "shape" if class == "Shape" => {
            if let Some(v) = b {
                fields.insert("fill".into(), boolean(enabled(v)));
            }
            if let Some(v) = c {
                fields.insert("outline".into(), boolean(enabled(v)));
            }
        }
        "arc" if class == "Shape" => {
            if let Some(v) = b {
                fields.insert("endAngle".into(), float(v as f32));
            }
        }
        "textureSize" if class == "Texture" => {
            if let Some(v) = b {
                fields.insert("height".into(), float(scale(v)));
            }
        }
        _ => {}
    }
    let Some(v) = a else { return };
    let (name, value) = match key {
        "drawLayer" => (key, float(v as f32)),
        "radius" if matches!(class, "Minimap" | "Shape" | "ShapeText" | "Light") => {
            (key, float(v as f32))
        }
        "rotation" if matches!(class, "Shape" | "ShapeText" | "Texture") => (key, float(v as f32)),
        "stroke" if matches!(class, "Minimap" | "Shape" | "Line") => (key, float(v as f32)),
        "outline" if matches!(class, "Shape" | "Line") => (key, boolean(enabled(v))),
        "color" if class == "Line" => {
            fields.insert("color1".into(), rgba(v));
            ("color2", rgba(v))
        }
        "color" if class != "Text" => (key, rgba(v)),
        "colori" if class == "Line" => {
            let Some(col) = b else { return };
            match v as i32 {
                0 => ("color1", rgba(col)),
                1 => ("color2", rgba(col)),
                _ => return,
            }
        }
        "shape" if matches!(class, "Shape" | "ShapeText") => ("sides", integer(v as i32)),
        "arc" if class == "Shape" => ("startAngle", float(v as f32)),
        "textureSize" if class == "Texture" => ("width", float(scale(v))),
        "textHeight" if class == "ShapeText" => (key, float(v as f32)),
        "fontSize" if labels => (key, float(v as f32)),
        "textAlign" | "lineAlign" if labels => (key, integer(v as i32)),
        _ => return,
    };
    fields.insert(name.into(), value);
}

fn texture(v: &LVar) -> Vec<u8> {
    let (name, value) = match &v.objval {
        LObject::Building(p) => ("building", integer(*p)),
        LObject::Str(s) => ("string", text(s)),
        LObject::Item(_)
        | LObject::Block(_)
        | LObject::Liquid(_)
        | LObject::UnitType(_)
        | LObject::Status(_)
        | LObject::Weather(_) => ("content", text(&printi_to_string(v, None))),
        _ => return b"{}".to_vec(),
    };
    object([(name, value.as_slice())])
}

fn create(class: &str, x: f64, y: f64) -> Fields {
    let mut fields = Fields::new();
    fields.insert("class".into(), text(class));
    apply(&mut fields, class, "pos", [Some(x), Some(y), None]);
    fields
}

fn update(fields: &mut Fields, key: &str, args: &[LVar; 3], buffer: &mut String) {
    let Some(class) = fields
        .get("class")
        .and_then(|v| read_text(v))
        .map(str::to_owned)
    else {
        return;
    };
    let class = match class.as_str() {
        "Point" => "Minimap",
        c => c,
    };
    match key {
        "flushText" => {
            if matches!(class, "Text" | "ShapeText") {
                fields.insert("text".into(), text(buffer));
            }
            buffer.clear();
        }
        "texture" => {
            let flush = lvar_bool(&args[0]);
            if matches!(class, "Texture" | "Quad") {
                let encoded = if flush {
                    object([("string", text(buffer).as_slice())])
                } else {
                    texture(&args[1])
                };
                fields.remove("textureName");
                fields.insert("texture".into(), encoded);
            }
            if flush {
                buffer.clear();
            }
        }
        _ => apply(fields, class, key, args.each_ref().map(numeric)),
    }
}

impl WorldView<'_> {
    pub(super) fn marker(&self, action: Action, id: i32, args: &[LVar; 3], buffer: &mut String) {
        let mut state = self.world.strategy.markers.write();
        if state.is_none() {
            let original = if self.world.network_template.is_empty() {
                bin::Map::default()
            } else {
                let Ok(map) = world_stream::inspect_markers(&self.world.network_template)
                    .and_then(|bytes| bin::Map::decode(&bytes))
                else {
                    return;
                };
                map
            };
            *state = Some(original);
        }
        let entries = &mut state.as_mut().unwrap().0;
        match action {
            Action::Make(class) => {
                if entries.len() >= 20_000 || !lvar_bool(&args[2]) && entries.contains_key(&id) {
                    return;
                }
                entries.insert(id, create(class, args[0].num(), args[1].num()));
            }
            Action::Set("remove") => {
                if entries.remove(&id).is_none() {
                    return;
                }
            }
            Action::Set(name) => {
                let Some(fields) = entries.get_mut(&id) else {
                    return;
                };
                update(fields, name, args, buffer);
            }
        }
        self.world.persistence_dirty.store(true, Ordering::Relaxed);
    }

    pub(super) fn localize(&self, key: &str) -> String {
        let bundle = self.world.strategy.locales.get_or_init(|| {
            let raw = world_stream::inspect_metadata(&self.world.network_template)
                .map(|m| m.locales)
                .unwrap_or_default();
            let source = crate::network::units::arc_json_to_strict(&raw);
            let data = serde_json::from_str::<serde_json::Value>(&source).unwrap_or_default();
            data.get("en")
                .and_then(|v| v.as_object())
                .into_iter()
                .flatten()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        value
                            .as_str()
                            .map_or_else(|| value.to_string(), str::to_owned),
                    )
                })
                .collect()
        });
        bundle
            .get(key)
            .cloned()
            .unwrap_or_else(|| format!("???{key}???"))
    }
}
