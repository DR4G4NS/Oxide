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
    crate::network::economy::grid_order::initialize_with(w, |peer| ids[&peer.position]);
    bytes
}

/// Sector 76 contains a large, initially charged bank. Its consumers
/// include a centrifuge near a multi-press with a fractional time scale.
const GRID_SAMPLE: i32 = (158 << 16) | 171;

pub(super) fn grid(w: &DynamicWorld, name: &str) -> Option<Vec<u8>> {
    use crate::network::{
        codec::Writes,
        economy::{power_graph_components, power_role_vertices},
    };
    if name != "maps/serpulo/hidden/76.msav"
        || std::env::var_os("OXIDE_OBSERVED_IDENTITIES").is_none()
        || std::env::var("OXIDE_MATCH_PROJECTORS").as_deref() != Ok("1")
    {
        return None;
    }
    let vertices = power_role_vertices(w);
    let groups = power_graph_components(w, &vertices);
    let origin = vertices
        .iter()
        .position(|(t, _)| t.position == GRID_SAMPLE)
        .unwrap();
    let id = groups[origin];
    let mut data = Vec::new();
    for ((tile, _), &group) in vertices.iter().zip(&groups) {
        if group == id {
            data.write_i(tile.position).unwrap();
        }
    }
    assert_eq!(data.len(), 1156 * 4);
    Some(data)
}

pub(super) fn sample_grid(w: &DynamicWorld, data: &mut Vec<u8>) {
    use crate::network::codec::Writes;
    let generation = w.tiles.get(&GRID_SAMPLE).unwrap().generation;
    let reading = w.game_state.extras.power_meter.read().values[&(GRID_SAMPLE, generation)];
    for value in [reading.output, reading.stored, reading.status] {
        data.write_f(value).unwrap();
    }
}
