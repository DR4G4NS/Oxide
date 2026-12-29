//! Variable-size data present only on buildings that need it. A memory
//! cell keeps its numeric array for old JSON saves. An entry in the sparse
//! map overrides the number at the same address, including an explicit null.

use crate::logic::{LAccess, LObject, LVar, SensorValue};
use crate::network::{
    codec::{Reads, Writes},
    decoders::skip_typeio_object,
    economy::memory_capacity,
    world::DynamicTile,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Cursor, Error, ErrorKind, Result};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum BuildingData {
    /// Between a deconstruct call and the next update of this building.
    Deconstruction,
    PausedDeconstruction,
    /// Native ConstructBuild.read restores the ledger without the transient
    /// wasConstructing and activeDeconstruct flags.
    LoadedConstruction,
    /// Absent accumulator arrays have a distinct native sentinel.
    UninitializedConstruction,
    BuildTower(super::build_tower::Tower),
    Radar {
        power: f32,
        announced: f32,
    },
    Pump {
        efficiency: f32,
        warmup: f32,
        accumulator: f32,
    },
    Incinerator {
        /// Empty slag divided by a zero consumption rate produces NaN
        /// in Java. Preserve the null sensor result without a JSON NaN.
        #[serde(default)]
        dry: bool,
        heat: f32,
        efficiency: f32,
    },
    Craft(crate::network::economy::crafting::Craft),
    Conductor(crate::network::economy::heat::Conductor),
    Separator(crate::network::economy::separation::Separator),
    Battery(f32),
    LiveGenerator(crate::network::economy::generators::Run),
    Drill(crate::network::economy::drilling::Cycle),
    Force(crate::network::combat::force::Cycle),
    BaseShield(crate::network::combat::force::base::State),
    Shockwave(crate::network::combat::shockwave::Cycle),
    Regen(crate::network::economy::regen::Cycle),
    Repair(crate::network::economy::stations::Cycle),
    Assembler(crate::network::economy::assembly::Cycle),
    CargoUnload {
        cursor: u8,
    },
    TargetDummy(super::dummy::Dummy, super::dummy::Counter),
    CargoLoader {
        efficiency: f32,
    },
    Generation {
        efficiency: f32,
        time: f32,
    },
    LaunchEfficiency(f32),
    LandingPriority(i32),
    Landing(super::landing::Landing),
    DoorTimer(f32),
    Belt(super::conveyor::Belt),
    Junction(super::junction::Junction),
    Bridge(super::bridge::Bridge),
    Router(super::router::Router),
    Duct(super::duct::Duct),
    Driver(super::driver::Driver),
    Payload(super::payload::Motion),
    Lane(super::payload_conveyor::Lane),
    Unloader(super::unloader::Unloader),
    Stack {
        dump: u8,
    },
    Display([f32; 9]),
    Projector(super::projector::Projector),
    Processor(super::processor::Processor),
    Memory(#[serde(deserialize_with = "read_slots")] BTreeMap<u16, Object>),
}

// Read the text keys explicitly to reject out-of-range addresses and
// aliases which would silently overwrite the same numeric slot.
fn read_slots<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<BTreeMap<u16, Object>, D::Error> {
    use serde::de::Error;
    let mut slots = BTreeMap::new();
    for (key, value) in BTreeMap::<String, Object>::deserialize(input)? {
        let address = key.parse::<u16>().map_err(D::Error::custom)?;
        if address >= 512 || slots.insert(address, value).is_some() {
            return Err(D::Error::custom("invalid memory address"));
        }
    }
    Ok(slots)
}

/// One complete TypeIO object. Preserve save values outside the current
/// logic instruction set, without exposing unchecked bytes to a client.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "Vec<u8>")]
pub struct Object(Vec<u8>);

fn invalid(text: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, text)
}

impl TryFrom<Vec<u8>> for Object {
    type Error = Error;
    fn try_from(raw: Vec<u8>) -> Result<Self> {
        let mut cursor = Cursor::new(raw.as_slice());
        skip_typeio_object(&mut cursor, 0)?;
        if cursor.position() != raw.len() as u64 {
            return Err(invalid("trailing bytes after saved object"));
        }
        let obj = Self(raw);
        obj.decode()?;
        Ok(obj)
    }
}

impl Object {
    pub(crate) fn from_variable(value: &LVar) -> Result<Self> {
        if value.isobj {
            return Self::encode(&value.objval);
        }
        let mut bytes = vec![11];
        bytes.write_l(value.numval.to_bits() as i64)?;
        Ok(Self(bytes))
    }

    pub(crate) fn assign(&self, var: &mut LVar) {
        let value = &self.0[1..];
        let number = match self.0[0] {
            1 => Some(f64::from(i32::from_be_bytes(value.try_into().unwrap()))),
            2 => Some(i64::from_be_bytes(value.try_into().unwrap()) as f64),
            3 => Some(f64::from(f32::from_be_bytes(value.try_into().unwrap()))),
            11 => Some(f64::from_be_bytes(value.try_into().unwrap())),
            _ => None,
        };
        var.isobj = number.is_none();
        var.numval = number.unwrap_or(0.);
        var.objval = self.decode().unwrap_or(LObject::Null);
    }

    pub(crate) fn encode(value: &LObject) -> Result<Self> {
        let mut raw = Vec::new();
        match value {
            // The query sequence belongs to its executor and has no TypeIO tag.
            LObject::Null | LObject::Query(_) | LObject::Bullet(_) => raw.write_b(0)?,
            LObject::Str(s) => {
                raw.write_b(4)?;
                raw.write_typeio_string(Some(s))?;
            }
            LObject::Block(id)
            | LObject::UnitType(id)
            | LObject::Item(id)
            | LObject::Status(id)
            | LObject::Weather(id)
            | LObject::Liquid(id) => {
                raw.write_b(5)?;
                raw.write_b(match value {
                    LObject::Item(_) => 0,
                    LObject::Block(_) => 1,
                    LObject::Liquid(_) => 4,
                    LObject::UnitType(_) => 6,
                    LObject::Status(_) => 5,
                    LObject::Weather(_) => 7,
                    _ => unreachable!(),
                })?;
                raw.write_s(*id)?;
            }
            LObject::Access(field) => {
                let id = field
                    .id()
                    .ok_or_else(|| invalid("unknown sensor property"))?;
                raw.write_b(13)?;
                raw.write_s(id)?;
            }
            LObject::Building(position) => {
                raw.write_b(12)?;
                raw.write_i(*position)?;
            }
            LObject::Unit(id) => {
                raw.write_b(17)?;
                raw.write_i(*id)?;
            }
            LObject::Team(team) => {
                raw.write_b(20)?;
                raw.write_b(*team)?;
            }
        }
        Ok(Self(raw))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn decode(&self) -> Result<LObject> {
        let mut input = Cursor::new(self.0.as_slice());
        Ok(match input.read_b()? {
            4 => input
                .read_typeio_string()?
                .map_or(LObject::Null, LObject::Str),
            5 => {
                let kind = input.read_b()?;
                let id = input.read_s()?;
                match kind {
                    0 => LObject::Item(id),
                    1 => LObject::Block(id),
                    4 => LObject::Liquid(id),
                    5 if crate::game::status::status_name(id).is_some() => LObject::Status(id),
                    6 => LObject::UnitType(id),
                    7 if crate::game::weather::get(id).is_some() => LObject::Weather(id),
                    _ => LObject::Null,
                }
            }
            12 => LObject::Building(input.read_i()?),
            13 => LObject::Access(
                LAccess::from_id(input.read_s()?)
                    .ok_or_else(|| invalid("invalid sensor property"))?,
            ),
            17 => LObject::Unit(input.read_i()?),
            20 => LObject::Team(input.read_b()?),
            _ => LObject::Null,
        })
    }
}

impl DynamicTile {
    pub(crate) fn valid_building_data(&self) -> bool {
        let capacity = memory_capacity(self.block).unwrap_or(0);
        self.memory.len() <= capacity
            && self.memory.iter().all(|n| n.is_finite())
            && match self.building_data.as_deref() {
                Some(
                    BuildingData::Deconstruction
                    | BuildingData::PausedDeconstruction
                    | BuildingData::LoadedConstruction,
                ) => super::construction::is_construct_block(self.block),
                Some(BuildingData::UninitializedConstruction) => {
                    super::construction::is_construct_block(self.block)
                        && self.payload_accum.is_empty()
                }
                Some(BuildingData::Incinerator {
                    heat,
                    efficiency,
                    dry,
                }) => {
                    (!dry || self.block == 209 && *efficiency == 0.)
                        && (0.0..=1.0).contains(efficiency)
                        && match self.block {
                            198 => (0.0..=1.0).contains(heat),
                            209 => *heat == 0.0,
                            _ => false,
                        }
                }
                Some(BuildingData::Craft(c)) => c.valid(self.block),
                Some(BuildingData::Conductor(c)) => c.valid(self.block),
                Some(BuildingData::Separator(s)) => s.valid(self.block),
                Some(BuildingData::Pump {
                    efficiency,
                    warmup,
                    accumulator,
                }) => {
                    crate::network::economy::is_pump(self.block)
                        && (0. ..=1.).contains(efficiency)
                        && (0. ..=1.).contains(warmup)
                        && accumulator.is_finite()
                        && *accumulator >= 0.
                }
                Some(BuildingData::Radar { power, announced }) => {
                    self.block == 251
                        && (0. ..=1.).contains(power)
                        && (0. ..=crate::game::fog::block(self.block).radius).contains(announced)
                }
                Some(BuildingData::LiveGenerator(run)) => run.valid(self.block),
                Some(BuildingData::Drill(c)) => c.valid(self.block),
                Some(BuildingData::Force(c)) => c.valid(self.block),
                Some(BuildingData::BaseShield(c)) => c.valid(self.block),
                Some(BuildingData::Shockwave(c)) => c.valid(self.block),
                Some(BuildingData::Regen(c)) => c.valid(self.block),
                Some(BuildingData::Repair(c)) => c.valid(self.block),
                Some(BuildingData::BuildTower(t)) => t.valid(self.block),
                Some(BuildingData::Assembler(c)) => c.valid(self.block),
                Some(BuildingData::CargoUnload { .. }) => self.block == 282,
                Some(BuildingData::TargetDummy(d, _)) => d.valid(self.block),
                Some(BuildingData::CargoLoader { efficiency }) => {
                    self.block == 281 && (0.0..=1.0).contains(efficiency)
                }
                Some(BuildingData::Generation { efficiency, time }) => {
                    matches!(self.block,308..=314|320..=322)
                        && efficiency.is_finite()
                        && time.is_finite()
                }
                Some(BuildingData::LaunchEfficiency(sample)) => {
                    matches!(self.block, 426 | 427) && (0. ..=1.).contains(sample)
                }
                Some(BuildingData::LandingPriority(_)) => self.block == 428,
                Some(BuildingData::Landing(state)) => self.block == 428 && state.valid(),
                Some(BuildingData::DoorTimer(time)) => {
                    matches!(self.block, 228 | 229) && time.is_finite()
                }
                Some(BuildingData::Battery(level)) => {
                    crate::game::content::block_stats(self.block).buffered_power
                        && level.is_finite()
                        && (-0.000001..=1.0).contains(level)
                }
                Some(BuildingData::Belt(b)) => b.valid(self),
                Some(BuildingData::Junction(j)) => j.valid(self.block),
                Some(BuildingData::Bridge(b)) => b.valid(self.block),
                Some(BuildingData::Router(r)) => r.valid(self.block),
                Some(BuildingData::Duct(d)) => d.valid(self.block),
                Some(BuildingData::Lane(d)) => d.valid(self.block),
                Some(BuildingData::Payload(d)) => d.valid(self.block),
                Some(BuildingData::Driver(d)) => d.valid(self.block),
                Some(BuildingData::Unloader(u)) => u.valid(self.block),
                Some(BuildingData::Stack { dump }) => self.block == 259 && *dump < 4,
                Some(BuildingData::Projector(p)) => p.valid(self.block),
                Some(BuildingData::Processor(p)) => p.valid(self.block),
                Some(BuildingData::Display(m)) => {
                    matches!(self.block, 437..=439) && m.iter().all(|v| v.is_finite())
                }
                Some(BuildingData::Memory(objects)) => {
                    capacity != 0
                        && objects
                            .keys()
                            .all(|&address| usize::from(address) < capacity)
                }
                None => true,
            }
    }

    pub(crate) fn memory_value(&self, address: i64) -> Option<SensorValue> {
        let index = usize::try_from(address).ok()?;
        if index >= memory_capacity(self.block)? {
            return None;
        }
        if let Some(BuildingData::Memory(objects)) = self.building_data.as_deref() {
            if let Some(value) = objects.get(&(index as u16)) {
                return Some(SensorValue::Obj(value.decode().ok()?));
            }
        }
        Some(SensorValue::Num(
            self.memory.get(index).copied().unwrap_or_default(),
        ))
    }

    pub(crate) fn set_memory_value(&mut self, address: i64, value: &LVar) -> bool {
        let (Some(capacity), Ok(index)) = (memory_capacity(self.block), usize::try_from(address))
        else {
            return false;
        };
        if index >= capacity {
            return false;
        }
        if value.isobj {
            let Ok(object) = Object::encode(&value.objval) else {
                return false;
            };
            let data = self
                .building_data
                .get_or_insert_with(|| Box::new(BuildingData::Memory(BTreeMap::new())));
            let BuildingData::Memory(objects) = data.as_mut() else {
                return false;
            };
            objects.insert(index as u16, object);
        } else {
            if let Some(BuildingData::Memory(objects)) = self.building_data.as_deref_mut() {
                objects.remove(&(index as u16));
                if objects.is_empty() {
                    self.building_data = None;
                }
            }
            self.memory.resize(capacity, 0.0);
            self.memory[index] = value.num();
        }
        true
    }
}

pub(crate) fn write_memory(out: &mut Vec<u8>, tile: &DynamicTile) -> Result<()> {
    let capacity = memory_capacity(tile.block).ok_or_else(|| invalid("not a memory block"))?;
    out.write_i(capacity as i32)?;
    let objects = match tile.building_data.as_deref() {
        Some(BuildingData::Memory(values)) => Some(values),
        _ => None,
    };
    for index in 0..capacity {
        if let Some(obj) = objects.and_then(|values| values.get(&(index as u16))) {
            out.extend_from_slice(obj.bytes());
        } else {
            out.write_b(11)?;
            out.write_l(
                tile.memory
                    .get(index)
                    .copied()
                    .unwrap_or_default()
                    .to_bits() as i64,
            )?;
        }
    }
    Ok(())
}

/// Revision 0 used a plain array of doubles. The following revision
/// prepends a value tag to each slot. Decode off-tile before committing.
pub(crate) fn read_memory(
    tile: &mut DynamicTile,
    raw: &[u8],
    revision: u8,
    ids: &crate::engine::world_stream::entity_content::EntityContent,
) -> Result<()> {
    let capacity = memory_capacity(tile.block).ok_or_else(|| invalid("not a memory block"))?;
    let mut input = Cursor::new(raw);
    let count = usize::try_from(input.read_i()?).map_err(|_| invalid("negative memory size"))?;
    if count > 512 || revision > 1 {
        return Err(invalid("invalid memory shape"));
    }
    let mut numbers = vec![0.0; capacity];
    let mut objects = BTreeMap::new();
    for index in 0..count {
        if revision == 0 || raw.get(input.position() as usize) == Some(&11) {
            if revision != 0 {
                input.read_b()?;
            }
            let value = f64::from_bits(input.read_l()? as u64);
            if let Some(slot) = numbers.get_mut(index) {
                *slot = value;
            }
        } else {
            let object =
                Object::try_from(crate::engine::typeio::read_saved_object(&mut input, ids)?)?;
            if index < capacity {
                objects.insert(index as u16, object);
            }
        }
    }
    if input.position() != raw.len() as u64 {
        return Err(invalid("trailing memory data"));
    }
    tile.memory = numbers;
    tile.building_data = (!objects.is_empty()).then(|| Box::new(BuildingData::Memory(objects)));
    Ok(())
}
