//! Entity fields use the temporary content header from SaveVersion.
//! An absent table means current IDs. Ignore unavailable content until
//! the save actually references it, just as for a block in the tile layer.
use std::io::{Cursor, Error, ErrorKind, Result};

#[derive(Default)]
pub(crate) struct EntityContent {
    items: Vec<i16>,
    blocks: Vec<i16>,
    liquids: Vec<i16>,
    statuses: Vec<i16>,
    units: Vec<i16>,
}

impl EntityContent {
    pub(super) fn read(header: &[u8]) -> Result<Self> {
        use crate::{
            game::{block_names::block_id_from_name, unit_types::unit_id_from_name},
            logic::{liquid_id_from_name, try_item_id_from_name},
        };
        let names = super::read_content_names(&mut Cursor::new(header))?;
        let ids = |kind: usize, resolve: fn(&str) -> Option<i16>| {
            names[kind]
                .iter()
                .map(|n| resolve(n).unwrap_or(-1))
                .collect()
        };
        Ok(Self {
            items: ids(0, try_item_id_from_name),
            blocks: ids(1, |name| {
                block_id_from_name(super::block_name_fallback(name))
            }),
            liquids: ids(4, liquid_id_from_name),
            statuses: ids(5, |name| {
                (0..=crate::game::status::STATUS_DYNAMIC)
                    .find(|&id| crate::game::status::status_name(id) == Some(name))
            }),
            units: ids(6, unit_id_from_name),
        })
    }

    fn get(ids: &[i16], id: i16, kind: &str) -> Result<i16> {
        if ids.is_empty() || id == -1 {
            return Ok(id);
        }
        ids.get(id as usize)
            .copied()
            .filter(|&resolved| resolved >= 0)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Unsupported,
                    format!("unknown saved {kind} ID {id}"),
                )
            })
    }

    pub(crate) fn unit(&self, id: i16) -> Result<i16> {
        Self::get(&self.units, id, "unit")
    }
    pub(crate) fn item(&self, id: i16) -> Result<i16> {
        Self::get(&self.items, id, "item")
    }
    pub(crate) fn block(&self, id: i16) -> Result<i16> {
        Self::get(&self.blocks, id, "plan block")
    }
    pub(crate) fn liquid(&self, id: i16) -> Result<i16> {
        Self::get(&self.liquids, id, "liquid")
    }
    pub(crate) fn status(&self, id: i16) -> Result<i16> {
        Self::get(&self.statuses, id, "status")
    }
}
