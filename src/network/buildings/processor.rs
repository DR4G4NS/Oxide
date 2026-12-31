//! State shared by LogicBuild's snapshot, map and checkpoint writers.
//! Config links are relative to the processor. Save links are absolute.

pub(crate) mod links;

use super::{
    config,
    data::{BuildingData, Object},
};
use crate::engine::world_stream::entity_content::EntityContent;
use crate::logic::{ExecutorState, Instr, LObject, LogicContainer, LOGIC_MAX_COMPRESSED};
use crate::network::{
    codec::{Reads, Writes},
    world::DynamicTile,
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Error, ErrorKind, Result};

const MAX_VARS: usize = 16_384;
const MAX_WAITS: usize = 1000;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Processor {
    pub(crate) variables: Vec<(String, Object)>,
    pub(crate) waits: Vec<(u16, f32)>,
    pub(crate) accumulator: f32,
    #[serde(skip)]
    pub(crate) efficiency: f32,
    pub(crate) rate: i16,
    pub(crate) tag: Option<String>,
    pub(crate) icon: u16,
}

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid logic processor state")
}

pub(crate) fn budget(block: i16) -> i16 {
    crate::game::logic_blocks::logic_stats(block).ipt
}

pub(crate) fn limit(block: i16) -> i16 {
    crate::game::logic_blocks::logic_stats(block).maximum
}

fn saved_rate(block: i16, rate: i16) -> i16 {
    if block == 443 {
        if rate == 0 {
            budget(block)
        } else {
            rate.clamp(1, limit(block))
        }
    } else if rate == 0 || rate == budget(block) {
        0
    } else {
        rate.clamp(1, budget(block))
    }
}

impl Processor {
    pub(crate) fn valid(&self, block: i16) -> bool {
        budget(block) > 0
            && (0..=limit(block)).contains(&self.rate)
            && self.variables.len() <= MAX_VARS
            && self.waits.len() <= MAX_WAITS
            && self
                .waits
                .iter()
                .all(|&(i, time)| (i as usize) < MAX_WAITS && time.is_finite() && time >= 0.)
            && self.accumulator.is_finite()
            && self.accumulator >= 0.
    }

    /// Variables are saved by name. A changed compiler variable order or a
    /// program missing one of the old names cannot redirect an assignment.
    pub(crate) fn restore(&self, state: &mut ExecutorState) {
        state.rate = f64::from(self.rate);
        state.accumulator = self.accumulator;
        for &(index, time) in &self.waits {
            let i = index as usize;
            if matches!(state.program.instructions.get(i), Some(Instr::Wait(_))) {
                state.wait[i] = time;
            }
        }
        for (name, object) in &self.variables {
            if name == "@unit" {
                if let Ok(LObject::Unit(id)) = object.decode() {
                    state.bound_unit = Some(id);
                }
                continue;
            }
            let Some(index) = state.program.var_index(name) else {
                continue;
            };
            if !state.vars[index].constant {
                object.assign(&mut state.vars[index]);
            }
        }
        state.counter = state.vars[state.program.counter_var].num() as usize;
    }

    pub(crate) fn record(&mut self, state: &ExecutorState, block: i16) {
        self.accumulator = state.accumulator;
        self.rate = saved_rate(block, state.rate as i16);
        self.variables.clear();
        if let Some(id) = state.bound_unit {
            if let Ok(value) = Object::encode(&LObject::Unit(id)) {
                self.variables.push(("@unit".to_owned(), value));
            }
        }
        for var in &state.vars {
            if var.isobj && var.objval == LObject::Null || !var.in_executor_pool() {
                continue;
            }
            if let Ok(value) = Object::from_variable(var) {
                self.variables.push((var.name.clone(), value));
            }
        }
        self.waits.clear();
        for (i, instruction) in state.program.instructions.iter().enumerate() {
            if matches!(instruction, Instr::Wait(_)) {
                self.waits.push((i as u16, state.wait[i]));
            }
        }
    }
}

impl DynamicTile {
    pub(crate) fn processor(&self) -> Option<&Processor> {
        match self.building_data.as_deref()? {
            BuildingData::Processor(p) => Some(p),
            _ => None,
        }
    }

    pub(crate) fn record_processor(&mut self, state: &ExecutorState) {
        let data = self
            .building_data
            .get_or_insert_with(|| Box::new(BuildingData::Processor(Processor::default())));
        if let BuildingData::Processor(p) = data.as_mut() {
            p.record(state, self.block);
        }
    }
}

fn translate(raw: &[u8], pos: i32, relative: bool) -> Result<Vec<u8>> {
    let mut code = crate::logic::parse_logic_container(raw).ok_or_else(invalid)?;
    if code.links.is_empty() || pos == 0 {
        return Ok(raw.to_vec());
    }
    let (x, y) = ((pos >> 16) as i16, pos as i16);
    for (lx, ly) in &mut code.links {
        let shift = if relative {
            i16::checked_sub
        } else {
            i16::checked_add
        };
        *lx = shift(*lx, x).ok_or_else(invalid)?;
        *ly = shift(*ly, y).ok_or_else(invalid)?;
    }
    code.compress()
}

pub(crate) fn write_tail(out: &mut Vec<u8>, tile: &DynamicTile) -> Result<()> {
    write_tail_revision(out, tile, 5)
}

/// The manual desktop 158 probe also exports unprivileged revision 4 processors.
pub(crate) fn write_tail_revision(
    out: &mut Vec<u8>,
    tile: &DynamicTile,
    revision: u8,
) -> Result<()> {
    if !matches!(revision, 4 | 5) {
        return Err(invalid());
    }
    let bytes = match config::logic_payload(&tile.config) {
        Some(raw) => translate(raw, tile.position, false)?,
        None => LogicContainer::default().compress()?,
    };
    out.write_i(bytes.len() as i32)?;
    out.extend_from_slice(&bytes);
    let empty = Processor::default();
    let p = tile.processor().unwrap_or(&empty);
    if !p.valid(tile.block) {
        return Err(invalid());
    }
    out.write_i(p.variables.len() as i32)?;
    for (name, value) in &p.variables {
        out.write_utf(name)?;
        out.extend_from_slice(value.bytes());
    }
    out.write_i(0)?;
    if revision >= 5 || tile.block == 443 {
        out.write_s(saved_rate(tile.block, p.rate))?;
    }
    out.write_typeio_string(p.tag.as_deref())?;
    out.write_s(p.icon as i16)?;
    out.write_s(p.waits.len() as i16)?;
    for &(index, time) in &p.waits {
        out.write_s(index as i16)?;
        out.write_f(time)?;
    }
    out.write_f(p.accumulator)
}

fn count(input: &mut Cursor<&[u8]>, max: usize) -> Result<usize> {
    let n = input.read_i()?;
    if n < 0 || n as usize > max {
        return Err(invalid());
    }
    Ok(n as usize)
}

pub(crate) fn read_tail(
    tile: &mut DynamicTile,
    raw: &[u8],
    revision: u8,
    ids: &EntityContent,
) -> Result<()> {
    if revision > 5 || budget(tile.block) == 0 {
        return Err(invalid());
    }
    let mut input = Cursor::new(raw);
    let bytes = if revision == 0 {
        let source = input.read_utf()?;
        let links = input.read_s()?;
        if !(0..=crate::logic::LOGIC_MAX_LINKS).contains(&i32::from(links)) {
            return Err(invalid());
        }
        for _ in 0..links {
            input.read_i()?;
        }
        LogicContainer {
            source,
            ..Default::default()
        }
        .compress()?
    } else {
        let len = count(&mut input, LOGIC_MAX_COMPRESSED)?;
        let bytes = raw.get(4..4 + len).ok_or_else(invalid)?;
        input.set_position(4 + len as u64);
        translate(bytes, tile.position, true)?
    };
    let mut config = vec![config::TYPEIO_BYTE_ARRAY];
    config.write_i(bytes.len() as i32)?;
    config.extend_from_slice(&bytes);

    let mut p = Processor::default();
    let vars = count(&mut input, MAX_VARS)?;
    for _ in 0..vars {
        let name = input.read_utf()?;
        let value = Object::try_from(crate::engine::typeio::read_saved_object(&mut input, ids)?)?;
        p.variables.push((name, value));
    }
    let memory = count(&mut input, 65536)?;
    input.set_position(input.position() + 8 * memory as u64);
    if revision >= 5 || tile.block == 443 && revision >= 2 {
        let rate = input.read_s()?;
        if rate != 0 || tile.block == 443 {
            p.rate = rate.clamp(1, limit(tile.block));
        }
    }
    if revision >= 3 {
        p.tag = input.read_typeio_string()?;
        p.icon = input.read_us()?;
    }
    if revision >= 4 {
        let n = input.read_us()? as usize;
        if n > MAX_WAITS {
            return Err(invalid());
        }
        for _ in 0..n {
            p.waits.push((input.read_us()?, input.read_f()?));
        }
        p.accumulator = input.read_f()?;
    }
    if input.position() != raw.len() as u64 || !p.valid(tile.block) {
        return Err(invalid());
    }
    tile.config = config;
    tile.building_data = Some(Box::new(BuildingData::Processor(p)));
    Ok(())
}
