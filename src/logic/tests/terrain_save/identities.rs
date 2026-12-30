//! Rebuild contacts with the same object identities as a recorded official
//! load. Neither the ordering nor any delivery decisions come from the file.
use super::DynamicWorld;
use crate::network::{buildings::router::proximity, codec::Reads};
use std::{collections::HashMap, path::Path};

pub(super) fn restore(w: &DynamicWorld, index: usize, name: &str, dir: &Path) -> Vec<u8> {
    let bytes = std::fs::read(dir.join(format!("{index}.bin"))).unwrap();
    let mut input = bytes.as_slice();
    assert_eq!(
        input.read_utf().unwrap(),
        w.game_state.simulation_version.name()
    );
    assert_eq!(input.read_utf().unwrap(), name);
    let count = usize::try_from(input.read_i().unwrap()).unwrap();
    assert_eq!(input.len(), count * 8);
    let mut ids = HashMap::with_capacity(count);
    for _ in 0..count {
        let position = input.read_i().unwrap();
        assert!(ids.insert(position, input.read_i().unwrap()).is_none());
    }
    let sites = w
        .tiles
        .iter()
        .filter(|t| proximity::tracks(t.block))
        .map(|t| t.value().clone())
        .collect::<Vec<_>>();
    for tile in &sites {
        proximity::initialize_with(w, tile, None, |peer| {
            *ids.get(&peer.position)
                .unwrap_or_else(|| panic!("{name} missing neighbour at {}", peer.position))
        });
    }
    bytes
}
