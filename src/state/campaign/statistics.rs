//! Host progress follows the campaign, separately from the current map's
//! GameStats. A sector visit can replace the map, while a new campaign
//! starts with empty per-planet counters.
use super::{playable, Campaign};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PlanetStats {
    pub sectors_lost: u32,
    pub sectors_captured: u32,
    pub waves_lasted: u32,
    pub buildings_built: BTreeMap<i16, u32>,
    pub buildings_deconstructed: BTreeMap<i16, u32>,
    pub buildings_destroyed: BTreeMap<i16, u32>,
    pub enemy_buildings_destroyed: BTreeMap<i16, u32>,
    pub units_produced: BTreeMap<i16, u32>,
    pub units_destroyed: BTreeMap<i16, u32>,
    pub enemy_units_destroyed: BTreeMap<i16, u32>,
}

impl PlanetStats {
    pub(super) fn valid(&self) -> bool {
        [
            &self.buildings_built,
            &self.buildings_deconstructed,
            &self.buildings_destroyed,
            &self.enemy_buildings_destroyed,
        ]
        .into_iter()
        .all(|m| {
            m.keys()
                .all(|&id| crate::game::block_names::block_name_from_id(id).is_some())
        }) && [
            &self.units_produced,
            &self.units_destroyed,
            &self.enemy_units_destroyed,
        ]
        .into_iter()
        .all(|m| {
            m.keys()
                .all(|&id| crate::game::unit_types::unit_name_from_id(id).is_some())
        })
    }
}

impl Campaign {
    pub fn statistics_mut(&mut self) -> Option<&mut PlanetStats> {
        let (planet, _) = playable(self.active.as_deref()?)?;
        Some(self.statistics.entry(planet.to_owned()).or_default())
    }
}
