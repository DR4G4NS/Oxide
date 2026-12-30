//! Resolve saved IDs using the temporary content header. The same name
//! tables drive the canonical header sent after a world is reconstructed.
use std::{
    collections::HashMap,
    io::{Cursor, Error, ErrorKind, Result},
    sync::LazyLock,
};

pub(in crate::engine) static NAMES: LazyLock<[Vec<&'static str>; 18]> = LazyLock::new(|| {
    use crate::game::{block_names, resources, status, unit_types, weather};
    let mut names: [Vec<&str>; 18] = Default::default();
    let entries = |get: fn(i16) -> Option<&'static str>| (0..).map_while(get).collect();
    names[0] = entries(resources::item_name_from_id);
    names[1] = entries(block_names::block_name_from_id);
    names[4] = entries(resources::liquid_name_from_id);
    names[5] = entries(status::status_name);
    names[6] = entries(unit_types::unit_name_from_id);
    names[7] = entries(|id| weather::get(id).map(|w| w.name));
    for row in include_str!("../../game/sectors.tsv").lines().skip(1) {
        let mut fields = row.split('\t').skip(1);
        let name = fields.next().unwrap();
        assert_eq!(
            fields.next().unwrap().parse::<usize>().unwrap(),
            names[9].len()
        );
        names[9].push(name);
    }
    names[13] = include_str!("../../game/planets.tsv")
        .lines()
        .skip(1)
        .map(|row| row.split_once('\t').unwrap().0)
        .collect();
    for row in include_str!("../../game/unit_orders.tsv").lines().skip(1) {
        let mut fields = row.split('\t');
        let kind = fields.next().unwrap().parse::<usize>().unwrap();
        assert_eq!(
            fields.next().unwrap().parse::<usize>().unwrap(),
            names[kind].len()
        );
        names[kind].push(fields.next().unwrap());
    }
    names
});

static REGISTRY: LazyLock<[HashMap<&'static str, i16>; 18]> = LazyLock::new(|| {
    std::array::from_fn(|kind| {
        NAMES[kind]
            .iter()
            .enumerate()
            .map(|(id, &name)| (name, id as i16))
            .collect()
    })
});

#[derive(Default)]
pub(crate) struct EntityContent {
    tables: [Vec<i16>; 18],
    remapped: bool,
    pub(crate) actors: HashMap<i32, i32>,
    pub(crate) profile: crate::compat_target::SimulationVersion,
}

impl EntityContent {
    pub(super) fn read(header: &[u8]) -> Result<Self> {
        Self::read_from(&mut Cursor::new(header))
    }

    pub(super) fn read_from(cursor: &mut Cursor<&[u8]>) -> Result<Self> {
        if super::take_canonical_header(cursor) {
            // Only registry tables are shared. A world must start with its
            // own entity references and simulation version.
            static CANONICAL: LazyLock<EntityContent> =
                LazyLock::new(|| EntityContent::from_names(&*NAMES));
            return Ok(Self {
                tables: CANONICAL.tables.clone(),
                remapped: CANONICAL.remapped,
                ..Self::default()
            });
        }
        Ok(Self::from_names(&super::read_content_names(cursor)?))
    }

    fn from_names(names: &[Vec<&str>]) -> Self {
        let tables: [Vec<i16>; 18] = std::array::from_fn(|kind| {
            names[kind]
                .iter()
                .map(|&name| {
                    let name = if kind == 1 {
                        super::block_name_fallback(name)
                    } else {
                        name
                    };
                    REGISTRY[kind]
                        .get(name)
                        .copied()
                        .or_else(|| {
                            if kind == 6 {
                                crate::game::unit_types::unit_id_from_name(name)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(-1)
                })
                .collect()
        });
        let remapped = tables
            .iter()
            .any(|ids| ids.iter().enumerate().any(|(i, &id)| id != i as i16));
        Self {
            tables,
            remapped,
            actors: HashMap::new(),
            profile: Default::default(),
        }
    }

    pub(super) fn blocks(&self) -> &[i16] {
        &self.tables[1]
    }

    /// A byte-exact embedded building cannot be reused after its registry
    /// changed. Its next write must use the decoded fields and live IDs.
    pub(crate) fn remapped(&self) -> bool {
        self.remapped || !self.actors.is_empty()
    }

    pub(crate) fn actor(&self, saved: i32) -> i32 {
        self.actors.get(&saved).copied().unwrap_or(saved)
    }

    fn get(&self, kind: usize, id: i16, label: &str) -> Result<i16> {
        let ids = &self.tables[kind];
        if ids.is_empty() || id == -1 {
            return Ok(id);
        }
        ids.get(id as usize)
            .copied()
            .filter(|&resolved| resolved >= 0)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Unsupported,
                    format!("unknown saved {label} ID {id}"),
                )
            })
    }

    pub(crate) fn unit(&self, id: i16) -> Result<i16> {
        self.get(6, id, "unit")
    }
    pub(crate) fn item(&self, id: i16) -> Result<i16> {
        self.get(0, id, "item")
    }
    pub(crate) fn block(&self, id: i16) -> Result<i16> {
        self.get(1, id, "block")
    }
    pub(crate) fn liquid(&self, id: i16) -> Result<i16> {
        self.get(4, id, "liquid")
    }
    pub(crate) fn status(&self, id: i16) -> Result<i16> {
        self.get(5, id, "status")
    }

    /// ContentLoader.getByID uses entry zero for a missing name in a
    /// nonempty temporary table. This applies to orders and plans.
    /// Entity bodies above require a known layout for safe deserialization.
    pub(crate) fn content(&self, kind: u8, id: i16) -> Option<i16> {
        let table = self.tables.get(usize::from(kind))?;
        if id < 0 {
            return None;
        }
        let resolved = if table.is_empty() {
            id
        } else {
            table.get(id as usize).copied().unwrap_or(-1).max(0)
        };
        crate::game::content::valid_content_id(kind, resolved).then_some(resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_content_ends_at_the_map_and_does_not_share_world_ids() {
        let header = crate::engine::save_io::write_msav_content_region().unwrap();
        let mut parsed = Cursor::new(header.as_slice());
        let names = super::super::read_content_names(&mut parsed).unwrap();
        let expected = EntityContent::from_names(&names);
        assert_eq!(parsed.position(), header.len() as u64);
        assert_eq!(names, NAMES.as_slice());
        let mut packet = vec![23, 49];
        packet.extend_from_slice(&header);
        let end = packet.len() as u64;
        packet.extend_from_slice(&[0, 40, 0, 40]);
        let mut cursor = Cursor::new(packet.as_slice());
        cursor.set_position(2);
        let mut ids = EntityContent::read_from(&mut cursor).unwrap();
        assert_eq!(cursor.position(), end);
        assert_eq!(ids.tables, expected.tables);
        assert_eq!(ids.remapped(), expected.remapped());
        ids.actors.insert(1, 90);
        ids.profile = crate::compat_target::SimulationVersion::Previous;
        cursor.set_position(2);
        super::super::skip_content_header(&mut cursor).unwrap();
        assert_eq!(cursor.position(), end);
        let independent = EntityContent::read(&header).unwrap();
        assert_eq!(independent.actor(1), 1);
        assert_eq!(
            independent.profile,
            crate::compat_target::SimulationVersion::default()
        );
    }

    #[test]
    fn a_changed_final_name_still_requires_a_valid_complete_content_header() {
        let mut header = crate::engine::save_io::write_msav_content_region().unwrap();
        let last = header.len() - 1;
        assert_eq!(
            EntityContent::read(&header[..last]).err().unwrap().kind(),
            ErrorKind::UnexpectedEof
        );
        header[last] = 255;
        assert_eq!(
            EntityContent::read(&header).err().unwrap().kind(),
            ErrorKind::InvalidData
        );
        header[last] = b'?';
        let ids = EntityContent::read(&header).unwrap();
        assert!(ids.remapped());
        assert_eq!(
            ids.tables.iter().rev().find_map(|row| row.last()),
            Some(&-1)
        );
        let mut cursor = Cursor::new(header.as_slice());
        super::super::skip_content_header(&mut cursor).unwrap();
        assert_eq!(cursor.position(), header.len() as u64);
    }
}
