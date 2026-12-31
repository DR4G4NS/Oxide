//! Resolve a native entity table before decoding references in buildings,
//! payloads, plans and orders. A connected player's slot can outlive a map.
//! Keep all unaffected IDs and the original order of insertion.
use super::*;
use std::{io::Result, ops::Range};

struct Record {
    slot: WorldEntitySlot,
    class: u8,
    id: Option<i32>,
    body: Range<usize>,
}

pub(crate) struct EntityImport {
    records: Vec<Record>,
    bytes: Vec<u8>,
    ids: EntityContent,
    legacy_plans: Option<crate::engine::typeio::TeamBlocks>,
    reassign_duplicates: bool,
}

/// v4–5 lack IDs, v6–9 include them, and v10+ sizes each chunk with an i32.
fn records(section: &world_stream::MsavWorldEntitySection) -> Result<Vec<Record>> {
    let save_version = section.save_version;
    let bytes = section.bytes.as_slice();
    if bytes.is_empty() {
        // v1–v3 extract no world-entity payload. v4+ always writes an i32 count.
        if save_version >= 4 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "truncated world entity count",
            ));
        }
        return Ok(Vec::new());
    }
    let mut cursor = Cursor::new(bytes);
    let count = cursor.read_i32::<BigEndian>()?;
    if !(0..=crate::state::MAX_WORLD_ENTITIES as i32).contains(&count) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid world entity count",
        ));
    }
    let mapping = resolve_entity_mapping(&section.mapping);
    let short_chunks = save_version <= 9;
    let serialized_ids = save_version >= 6;
    let mut records = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let len = if short_chunks {
            usize::from(cursor.read_u16::<BigEndian>()?)
        } else {
            let raw = cursor.read_i32::<BigEndian>()?;
            usize::try_from(raw)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "negative entity chunk"))?
        };
        let start = cursor.position() as usize;
        let end = start
            .checked_add(len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| Error::new(ErrorKind::UnexpectedEof, "truncated entity chunk"))?;
        let chunk = &bytes[start..end];
        cursor.set_position(end as u64);
        if chunk.is_empty() {
            return Err(Error::new(ErrorKind::InvalidData, "empty entity chunk"));
        }
        let class_id = chunk[0];
        let slot = mapping[usize::from(class_id)];
        if slot == WorldEntitySlot::Unknown {
            // SaveVersion.readWorldEntities: mapping[typeid] == null → skip(len-1).
            continue;
        }
        let (id, offset) = if serialized_ids {
            let bytes = chunk
                .get(1..5)
                .ok_or_else(|| Error::new(ErrorKind::UnexpectedEof, "truncated entity id"))?;
            (Some(i32::from_be_bytes(bytes.try_into().unwrap())), 5)
        } else {
            (None, 1)
        };
        records.push(Record {
            slot,
            class: class_id,
            id,
            body: start + offset..end,
        });
    }
    if cursor.position() != bytes.len() as u64 {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "world entity region has trailing bytes",
        ));
    }
    Ok(records)
}

impl EntityImport {
    pub(crate) fn read(msav: &[u8], reserved: &HashSet<i32>) -> Result<Self> {
        let (section, mut ids, legacy_plans) = world_stream::msav_entity_data(msav)?;
        let records = records(&section)?;
        if !reserved.is_empty() {
            let occupied: HashSet<_> = records.iter().filter_map(|r| r.id).collect();
            let mut free = (3_000_000..i32::MAX - 2)
                .filter(|id| !occupied.contains(id) && !reserved.contains(id));
            for id in records
                .iter()
                .filter_map(|r| r.id)
                .filter(|id| reserved.contains(id))
            {
                // The file has at most 50k records and the connection ID
                // bands cannot occupy the high range. Repeated IDs keep
                // pointing to the first body, as in a cold load.
                ids.actors.entry(id).or_insert_with(|| free.next().unwrap());
            }
        }
        Ok(Self {
            records,
            bytes: section.bytes,
            ids,
            legacy_plans,
            reassign_duplicates: section.save_version >= 10,
        })
    }

    pub(crate) fn remap_building_references(&self, map: &mut EntityContent) {
        map.actors.clone_from(&self.ids.actors);
    }

    pub(crate) fn apply(mut self, world: &DynamicWorld) -> Result<()> {
        self.ids.profile = world.game_state.simulation_version;
        let ids = &self.ids;
        let mut used_ids = HashSet::new();
        let mut restored_units = Vec::new();
        let mut deferred = Vec::new();
        let mut add = |slot, class_id, assigned_id, body: &[u8]| -> std::io::Result<()> {
            match slot {
                WorldEntitySlot::Launch => launch::restore_entity(world, assigned_id, body, ids)?,
                WorldEntitySlot::Weather => {
                    crate::network::wire::weather::restore_entity(world, assigned_id, body)?
                }
                WorldEntitySlot::Fire => restore_fire(world, assigned_id, body)?,
                WorldEntitySlot::Puddle => restore_puddle(world, assigned_id, body, ids)?,
                WorldEntitySlot::Unit => {
                    restore_unit(world, assigned_id, class_id, body, ids)?;
                    restored_units.push(assigned_id);
                }
                WorldEntitySlot::Skip => {}
                WorldEntitySlot::Unknown => {}
            }
            Ok(())
        };
        for record in self.records {
            let (slot, class_id, body) = (record.slot, record.class, &self.bytes[record.body]);
            let id = if let Some(saved) = record.id {
                // A fresh entity claims an ID before its saved ID replaces it.
                // Records after the largest ID still advance the sequence, even
                // when their final assignment is deferred as a duplicate.
                next_entity_id(world);
                let id = ids.actor(saved);
                check_next_id(world, id);
                if self.reassign_duplicates && !used_ids.insert(id) {
                    // SaveVersion adds duplicates after all first occurrences.
                    deferred.push((slot, class_id, body));
                    continue;
                }
                id
            } else {
                next_entity_id(world)
            };
            add(slot, class_id, id, body)?;
        }
        for (slot, class_id, body) in deferred {
            // On counter wrap, avoid reclaiming any live record's ID.
            let mut id = next_entity_id(world);
            while !used_ids.insert(id) {
                id = next_entity_id(world);
            }
            add(slot, class_id, id, body)?;
        }
        // Snapshot ids first: DashMap deadlocks if `iter()` is held across
        // `enemies.get_mut` inside `finalize_controller_after_load`.
        for id in restored_units {
            finalize_controller_after_load(world, id);
        }
        if let Some(plans) = self.legacy_plans {
            *world.team_build_plans.write() = plans;
            crate::network::simulation::units::builder::prebuild::sort_plans(world);
        }
        world.restore_payload_ids();
        Ok(())
    }
}

/// A paused host can checkpoint a core avatar before the first unit
/// update despawns it. Old maps can be cropped around that saved body.
/// Consult the original source only when a class or position would
/// otherwise be lost. Never admit extra copies from the JSON file.
pub(crate) struct CoreSpawns<'a> {
    source: Option<(&'a [u8], SimulationVersion)>,
    remaining: HashMap<Spawn, usize>,
}

#[derive(Hash, Eq, PartialEq)]
struct Spawn {
    id: Option<i32>,
    class: u8,
    kind: i16,
    team: u8,
    position: [u32; 2],
}

impl Spawn {
    fn new(body: &crate::network::world::EnemyUnit, id: Option<i32>) -> Self {
        Self {
            id,
            class: body.entity_class,
            kind: body.unit_type,
            team: body.team,
            position: [body.x.to_bits(), body.y.to_bits()],
        }
    }
}

impl<'a> CoreSpawns<'a> {
    pub(crate) fn new(source: Option<(&'a [u8], SimulationVersion)>) -> Self {
        Self {
            source,
            remaining: HashMap::new(),
        }
    }

    pub(crate) fn claim(&mut self, body: &crate::network::world::EnemyUnit) -> Result<bool> {
        if !body.spawned_by_core {
            return Ok(false);
        }
        if let Some((bytes, profile)) = self.source.take() {
            let mut table = EntityImport::read(bytes, &HashSet::new())?;
            table.ids.profile = profile;
            for record in table.records {
                if record.slot != WorldEntitySlot::Unit {
                    continue;
                }
                let mut input = Cursor::new(&table.bytes[record.body]);
                let (unit, _) = read_saved_unit(
                    &mut input,
                    record.class,
                    record.id.unwrap_or_default(),
                    0,
                    &table.ids,
                )?;
                if unit.spawned_by_core {
                    *self
                        .remaining
                        .entry(Spawn::new(&unit, record.id))
                        .or_default() += 1;
                }
            }
        }
        // Save4 and Save5 did not serialize entity IDs.
        for id in [Some(body.id), None] {
            if let Some(n) = self.remaining.get_mut(&Spawn::new(body, id)) {
                if *n > 0 {
                    *n -= 1;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
