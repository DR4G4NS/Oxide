//! Optional checks against an independent Logic.update run from the same
//! stock map. The JAR obtains the roster and the expected size itself.
use super::DynamicWorld;
use crate::network::{codec::Writes, units::mining::active_mine_tile, world::UnitAuthority};

pub(super) struct Flights {
    ids: Vec<i32>,
    octs: bool,
    stacked: bool,
    pub bytes: Vec<u8>,
}

impl Flights {
    pub(super) fn start(world: &DynamicWorld, name: &str) -> Option<Self> {
        if std::env::var("OXIDE_COMPARE_FLIGHTS").as_deref() != Ok("1") {
            return None;
        }
        let mut ids = world.active_unit_ids();
        ids.sort_unstable();
        let mut result = Self {
            ids,
            octs: name == "maps/serpulo/hidden/111.msav",
            stacked: name == "maps/serpulo/hidden/254.msav",
            bytes: Vec::new(),
        };
        result.observe(world, 0);
        Some(result)
    }

    pub(super) fn observe(&mut self, world: &DynamicWorld, step: i32) {
        if self.stacked && step == 1 {
            // Select by spawn position. The group has already swapped out
            // the two Daggers that died outside this cluster.
            self.ids.extend(
                world
                    .enemies
                    .iter()
                    .filter_map(|u| (u.x.abs() < 1. && u.y.abs() < 1.).then_some(u.id)),
            );
            assert_eq!(self.ids.len(), 6);
            self.ids.sort_unstable();
        }
        if self.octs && step == 2 {
            // Two processors have now deployed the nine Oct. Retain these
            // exact IDs even if another unit with the same type appears.
            let mut octs: Vec<_> = world
                .enemies
                .iter()
                .filter_map(|u| (u.unit_type == 24).then_some(u.id))
                .collect();
            assert_eq!(octs.len(), 9);
            octs.sort_unstable();
            self.ids.extend(octs);
        }
        let data = &mut self.bytes;
        data.write_i(step).unwrap();
        data.write_i(self.ids.len() as i32).unwrap();
        for &id in &self.ids {
            let unit = world
                .enemies
                .get(&id)
                .unwrap_or_else(|| panic!("missing flight {id} on tick {step}"))
                .clone();
            data.write_i(unit.id).unwrap();
            data.write_s(unit.unit_type).unwrap();
            for value in [
                unit.x,
                unit.y,
                unit.velocity_x,
                unit.velocity_y,
                unit.rotation,
                unit.mine_progress,
            ] {
                assert!(value.is_finite());
                data.write_f(value).unwrap();
            }
            let (item, amount) = unit.items.first().copied().unwrap_or((0, 0));
            data.write_s(item).unwrap();
            data.write_i(amount).unwrap();
            data.write_i(active_mine_tile(world, &unit, None).unwrap_or(-1))
                .unwrap();
            let processor = match unit.authority {
                UnitAuthority::Logic { processor_pos, .. } => processor_pos,
                _ => -1,
            };
            data.write_i(processor).unwrap();
        }
    }
}
