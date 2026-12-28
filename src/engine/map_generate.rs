//! Deterministic editor demonstration retained for callers of generate_map.
//! Hosted rounds use their actual recipe and campaign generator instead.
use super::{map_filters, world_stream::NetworkMap};

#[derive(Clone, Debug)]
pub struct GeneratedMap {
    pub width: usize,
    pub height: usize,
    pub floors: Vec<i16>,
    pub overlays: Vec<i16>,
    pub blocks: Vec<i16>,
}

/// A fixed editor recipe for tooling. The hosted map path uses
/// `genfilters` from its own metadata, never this demonstration preset.
pub fn generate_map(width: usize, height: usize, seed: i32) -> GeneratedMap {
    let width = width.clamp(16, usize::from(u16::MAX));
    let height = height.clamp(16, usize::from(u16::MAX));
    let len = width * height;
    let mut map = NetworkMap {
        width: width as u16,
        height: height as u16,
        floors: vec![33; len],
        overlays: vec![0; len],
        blocks: vec![0; len],
        block_centers: vec![true; len],
        tile_data: vec![0; len],
        tile_extras: vec![],
        buildings: vec![],
    };
    let recipe = "[{class:terrain,scl:21,threshold:0.64,circleScl:0.27},
        {class:riverNoise,scl:17,threshold:0.02,threshold2:0.18},
        {class:ore,threshold:0.72},{class:ore,ore:ore-lead,threshold:0.71},
        {class:ore,ore:ore-coal,threshold:0.75},{class:ore,ore:ore-titanium,threshold:0.79},
        {class:ore,ore:ore-thorium,threshold:0.8},{class:ore,ore:ore-scrap,threshold:0.77},
        {class:scatter,flooronto:stone,block:boulder}]";
    map_filters::apply(
        &mut map,
        &[("genfilters".to_owned(), recipe.to_owned())],
        [1, 2],
        seed.into(),
    );
    if let Some(i) = (0..len).find(|&i| {
        let (x, y) = (i % width, i / width);
        let rim = x.min(y).min(width - 1 - x).min(height - 1 - y);
        (1..=3).contains(&rim) && map.blocks[i] == 0 && map.floors[i] == 33
    }) {
        map.overlays[i] = 1;
    }
    GeneratedMap {
        width,
        height,
        floors: map.floors,
        overlays: map.overlays,
        blocks: map.blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_map_is_deterministic_and_has_water() {
        let a = generate_map(32, 32, 7);
        let b = generate_map(32, 32, 7);
        assert_eq!(a.floors, b.floors);
        assert!(a.floors.iter().any(|floor| *floor != a.floors[0]));
        assert_eq!(a.overlays.len(), 32 * 32);
        assert!(a.overlays.iter().any(|overlay| *overlay != 0));
        assert!(a.blocks.iter().any(|block| *block != 0));
    }
}
