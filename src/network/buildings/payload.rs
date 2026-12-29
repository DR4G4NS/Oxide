//! Payload conveyor and payload building save records. The position of a
//! held payload belongs to the carrier. Deconstruction has a second slot
//! once the cargo reaches the centre of the building.
use super::{data::BuildingData, distribution::invalid, driver};
use crate::engine::world_stream::entity_content::EntityContent;
use crate::{
    engine::save_io::read_saved_payload,
    game::content::valid_content_id,
    network::{
        codec::{Reads, Writes},
        economy::configured_link,
        units::controller::write_carried_payload,
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Launcher {
    #[serde(default)]
    pub efficiency: f32,
    pub phase: u8,
    pub angle: f32,
    pub reload: f32,
    pub charge: f32,
    pub loaded: bool,
    pub charging: bool,
    pub length: f32,
    pub delay: f32,
    pub queue: Vec<(i32, u64)>,
}
impl Default for Launcher {
    fn default() -> Self {
        Self {
            efficiency: 0.,
            phase: driver::IDLE,
            angle: 90.,
            reload: 0.,
            charge: 0.,
            loaded: false,
            charging: false,
            length: 0.,
            delay: -1.,
            queue: vec![],
        }
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Motion {
    pub(crate) last_item: f32,
    pub(crate) dump_clock: f32,
    pub(crate) dump_cursor: u8,
    pub(crate) sample: Option<f32>,
    pub(crate) x: f32,
    pub(crate) y: f32,
    /// The building was positioned before the last slide. The vector
    /// already points to the next update by the time its guns can fire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cargo_offset: Option<(f32, f32)>,
    pub(crate) inbound: bool,
    pub(crate) launcher: Option<Launcher>,
    pub(crate) command: Option<(f32, f32)>,
}

/// Deconstruction moves the payload into a dedicated work slot at the
/// centre. The input is then empty, but a content sensor can still query
/// the material being dismantled.
pub(crate) fn processing_payload(t: &DynamicTile) -> bool {
    matches!(t.block, 404 | 405) && t.payload.is_some() && !Motion::get(t).inbound
}

/// Use the last passenger position for a delayed shot or for destruction.
pub(crate) fn cargo_center(t: &DynamicTile) -> (f32, f32) {
    if matches!(t.block, 398..=401) {
        super::payload_conveyor::cargo_center(t)
    } else {
        Motion::get(t).center(t)
    }
}

impl Motion {
    pub(crate) fn valid(&self, block: i16) -> bool {
        matches!(block, 402..=409 | 416 | 417)
            && self.last_item.is_finite()
            && self.last_item >= 0.
            && (0.0..1.).contains(&self.dump_clock)
            && self.dump_cursor < 32
            && self.sample.is_none_or(|v| (0.0..=1.).contains(&v))
            && self.x.abs() <= 128.
            && self.y.abs() <= 128.
            && self
                .cargo_offset
                .is_none_or(|(x, y)| x.abs() <= 128. && y.abs() <= 128.)
            && (!self.inbound || matches!(block, 404 | 405))
            && self
                .command
                .is_none_or(|(x, y)| block == 416 && x.is_finite() && y.is_finite())
            && self.launcher.as_ref().is_none_or(|s| {
                matches!(block, 402 | 403)
                    && (0.0..=1.).contains(&s.efficiency)
                    && driver::valid_angle(s.angle)
                    && s.phase <= driver::SHOOTING
                    && (0.0..=1.).contains(&s.reload)
                    && (0.0..=256.).contains(&s.charge)
                    && s.length.is_finite()
                    && s.delay.is_finite()
                    && s.queue.len() <= 4096
            })
    }

    pub(crate) fn center(&self, tile: &DynamicTile) -> (f32, f32) {
        let (x, y) = crate::network::economy::building_center(tile.position, tile.block);
        let (dx, dy) = self.cargo_offset.unwrap_or((self.x, self.y));
        (x + dx, y + dy)
    }

    pub(crate) fn get(tile: &DynamicTile) -> Self {
        match tile.building_data.as_deref() {
            Some(BuildingData::Payload(p)) => p.clone(),
            _ => Self::default(),
        }
    }

    pub(crate) fn store(self, tile: &mut DynamicTile) {
        tile.building_data = Some(Box::new(BuildingData::Payload(self)));
    }
}

fn selection(kind: u8, id: i16, ids: &EntityContent) -> Result<Vec<u8>> {
    if id == -1 || kind == u8::MAX {
        return Ok(vec![0]);
    }
    let id = match kind {
        1 => ids.block(id)?,
        6 => ids.unit(id)?,
        _ => return Err(invalid("invalid payload kind")),
    };
    if !valid_content_id(kind, id) {
        return Err(invalid("unknown payload content"));
    }
    let [h, l] = id.to_be_bytes();
    Ok(vec![5, kind, h, l])
}
fn finite(r: &mut Cursor<&[u8]>) -> Result<f32> {
    let v = r.read_f()?;
    if !v.is_finite() {
        return Err(invalid("non-finite payload position"));
    }
    Ok(v)
}

pub(crate) fn read(
    tile: &mut DynamicTile,
    r: &mut Cursor<&[u8]>,
    v: u8,
    depth: usize,
    ids: &EntityContent,
) -> Result<()> {
    let conveyor = matches!(tile.block, 398..=401);
    let mut state = Motion::default();
    if conveyor {
        tile.payload_progress = finite(r)?;
    } else {
        state.x = finite(r)?;
        state.y = finite(r)?;
    }
    tile.payload_rotation = finite(r)?;
    tile.payload = read_saved_payload(r, depth, ids)?.map(Box::new);
    match tile.block {
        399 | 401 if v >= 1 => {
            let kind = r.read_b()?;
            tile.config = selection(kind, r.read_s()?, ids)?;
            let dir = r.read_b()?;
            if dir >= 4 {
                return Err(invalid("invalid payload router direction"));
            }
            tile.stored_amount = i32::from(dir) + 1;
        }
        402 | 403 => {
            tile.config = driver::config(tile.position, r.read_i()?)?;
            let mut d = Launcher {
                angle: r.read_f()?,
                phase: r.read_b()?,
                ..Default::default()
            };
            if v >= 1 {
                d.reload = r.read_f()?;
                d.charge = r.read_f()?;
                d.loaded = r.read_bool()?;
                d.charging = r.read_bool()?;
            }
            state.launcher = Some(d);
        }
        404 | 405 => {
            tile.payload_progress = finite(r)?;
            let n = usize::from(r.read_us()?);
            if n > 64 {
                return Err(invalid("excessive payload refund count"));
            }
            tile.payload_accum.clear();
            for _ in 0..n {
                tile.payload_accum.push(finite(r)?);
            }
            state.inbound = tile.payload.is_some();
            if let Some(payload) = read_saved_payload(r, depth, ids)? {
                if state.inbound {
                    return Err(invalid("simultaneous inbound and active deconstruction"));
                }
                tile.payload = Some(Box::new(payload));
            }
        }
        406 | 407 => {
            tile.production_progress = finite(r)?;
            tile.config = selection(1, r.read_s()?, ids)?;
        }
        408 | 409 if v >= 1 => tile.production_progress = if r.read_bool()? { 1. } else { 0. },
        416 => {
            let unit = r.read_s()?;
            let block = r.read_s()?;
            tile.config = if unit >= 0 {
                selection(6, unit, ids)?
            } else {
                selection(1, block, ids)?
            };
            if v >= 1 {
                let x = r.read_f()?;
                let y = r.read_f()?;
                if x.is_finite() && y.is_finite() {
                    state.command = Some((x, y));
                }
            }
        }
        _ => {}
    }
    if !conveyor {
        if !state.valid(tile.block) {
            return Err(invalid("invalid payload building state"));
        }
        state.store(tile);
    }
    Ok(())
}

fn cargo(out: &mut Vec<u8>, t: &DynamicTile, present: bool) -> Result<()> {
    if let Some(payload) = t.payload.as_deref().filter(|_| present) {
        write_carried_payload(out, payload)
    } else {
        out.write_bool(false)
    }
}

pub(crate) fn write(
    out: &mut Vec<u8>,
    t: &DynamicTile,
    world: Option<&DynamicWorld>,
) -> Result<()> {
    let state = Motion::get(t);
    out.write_f(state.x)?;
    out.write_f(state.y)?;
    out.write_f(t.payload_rotation)?;
    cargo(out, t, state.inbound || !matches!(t.block, 404 | 405))?;
    match t.block {
        402 | 403 => {
            let d = state.launcher.unwrap_or_default();
            let link = configured_link(t, 8192, 8192).unwrap_or(-1);
            out.write_i(link)?;
            out.write_f(d.angle)?;
            out.write_b(d.phase)?;
            out.write_f(d.reload)?;
            out.write_f(d.charge)?;
            out.write_bool(d.loaded)?;
            out.write_bool(d.charging)?;
        }
        404 | 405 => {
            out.write_f(t.payload_progress)?;
            out.write_s(
                i16::try_from(t.payload_accum.len())
                    .map_err(|_| invalid("excessive refund count"))?,
            )?;
            for value in &t.payload_accum {
                out.write_f(*value)?;
            }
            cargo(out, t, !state.inbound)?;
        }
        406 | 407 => {
            out.write_f(t.production_progress)?;
            out.write_s(
                crate::network::economy::decode_constructor_recipe(t.block, &t.config)
                    .unwrap_or(-1),
            )?;
        }
        408 | 409 => out.write_bool(t.production_progress >= 1.)?,
        416 => {
            let content = |kind| match t.config.as_slice() {
                [5, k, h, l] if *k == kind => i16::from_be_bytes([*h, *l]),
                _ => -1,
            };
            out.write_s(content(6))?;
            out.write_s(content(1))?;
            let point = world.map_or(state.command, |w| {
                w.building_commands
                    .get(&t.position)
                    .map(|c| (c.target_x, c.target_y))
            });
            let (x, y) = point.unwrap_or((f32::NAN, f32::NAN));
            out.write_f(x)?;
            out.write_f(y)?;
        }
        _ => {}
    }
    Ok(())
}
