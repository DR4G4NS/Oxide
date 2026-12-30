//! Building.updateProximity builds a set of existing peers, while a new
//! neighbour appends itself to each older building's ordered list. A port
//! that merely stopped accepting items keeps its place in that list.
use super::{
    super::{logic_io, unloader},
    edge_buildings, edge_offsets, Router,
};
use crate::network::economy::heat::contacts::stores_order;
use crate::network::world::{BuildingIdentity, DynamicTile, DynamicWorld};

/// Java uses Object.hashCode for buildings. An MSAV carries no JVM object
/// identities. Use a stable local identity and persist the resulting order
/// in Oxide checkpoints. The JAR comparison supplies the observed identities.
pub(crate) fn local_identity(peer: BuildingIdentity) -> i32 {
    match peer.generation {
        0 => peer.position,
        n => n as i32,
    }
}

pub(crate) fn ordered_peers(
    world: &DynamicWorld,
    tile: &DynamicTile,
    removing: Option<i32>,
) -> Vec<i32> {
    ordered_with(world, tile, removing, local_identity)
}

pub(crate) fn ordered_with(
    world: &DynamicWorld,
    tile: &DynamicTile,
    removing: Option<i32>,
    identity: impl Fn(BuildingIdentity) -> i32,
) -> Vec<i32> {
    // The temporary Arc ObjectSet starts with 64 buckets. At most twelve
    // distinct buildings can surround a liquid tank. Probe collisions in
    // Edges order, then iterate occupied buckets from low to high.
    let mut occupied = 0u64;
    let mut peers = edge_buildings(world, tile)
        .into_iter()
        .filter(|peer| Some(peer.position) != removing)
        .map(|peer| {
            let position = peer.position;
            let hash = identity(BuildingIdentity {
                position,
                generation: peer.generation,
            });
            let mut slot = (hash as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58;
            while occupied & (1 << slot) != 0 {
                slot = (slot + 1) & 63;
            }
            occupied |= 1 << slot;
            (slot, position)
        })
        .collect::<Vec<_>>();
    peers.sort_unstable();
    peers.into_iter().map(|(_, p)| p).collect()
}

pub(crate) fn tracks(block: i16) -> bool {
    matches!(block, 270 | 439) || Router::tracks(block) || stores_order(block)
}

pub(crate) fn initialize(world: &DynamicWorld, tile: &DynamicTile, removing: Option<i32>) {
    initialize_with(world, tile, removing, local_identity);
}

pub(crate) fn initialize_with(
    world: &DynamicWorld,
    tile: &DynamicTile,
    removing: Option<i32>,
    identity: impl Fn(BuildingIdentity) -> i32,
) {
    let order = ordered_with(world, tile, removing, identity);
    if stores_order(tile.block) {
        world.strategy.heat.lock().replace(tile.identity(), order);
        return;
    }
    if tile.block == 439 {
        return logic_io::display_edges(world, tile.identity(), order);
    }
    if tile.block == 270 {
        return unloader::refresh(world, tile, order);
    }
    if let Some(mut current) = world
        .tiles
        .get_mut(&tile.position)
        .filter(|b| b.block == tile.block && b.team == tile.team && b.generation == tile.generation)
    {
        Router::on(&mut current).proximity = Some(order);
    }
}

pub(crate) fn changed(world: &DynamicWorld, pos: i32, block: i16, team: Option<u8>) {
    if team.is_none() && stores_order(block) {
        world.strategy.heat.lock().remove(pos);
    }
    if team.is_some() && tracks(block) {
        if let Some(tile) = world
            .tiles
            .get(&pos)
            .filter(|t| t.block == block)
            .map(|t| t.clone())
        {
            initialize(world, &tile, None);
        }
    }
    // A removed payload placed again is a new attachment to adjacent
    // routers and unloaders, even if it keeps the same generation.
    for (dx, dy) in edge_offsets(block) {
        let x = (pos >> 16) + dx;
        let y = i32::from(pos as i16) + dy;
        if !(0..world.width).contains(&x) || !(0..world.height).contains(&y) {
            continue;
        }
        let p = (x << 16) | y;
        let center = world.tile_footprint.get(&p).map_or(p, |cell| *cell);
        if center == pos {
            continue;
        }
        let Some(mut peer) = world.tiles.get_mut(&center).filter(|b| tracks(b.block)) else {
            continue;
        };
        // Tile.changeBuild refreshes the remaining edges before creating
        // a replacement. Combat keeps a tombstone slot until we return.
        if team.is_none() {
            let tile = peer.clone();
            drop(peer);
            initialize(world, &tile, Some(pos));
            continue;
        }
        let append = Some(peer.team) == team;
        if stores_order(peer.block) {
            let identity = peer.identity();
            drop(peer);
            world.strategy.heat.lock().attach(identity, pos, append);
            continue;
        }
        if peer.block == 439 {
            if append && block == 439 {
                let tile = peer.clone();
                drop(peer);
                logic_io::append_display(world, &tile, pos);
            }
            continue;
        }
        if peer.block == 270 {
            let tile = peer.clone();
            drop(peer);
            if append {
                let order = super::neighbors(world, &tile)
                    .into_iter()
                    .map(|(p, _)| p)
                    .collect();
                unloader::refresh(world, &tile, order);
            }
            continue;
        }
        if let Some(order) = &mut Router::on(&mut peer).proximity {
            if append {
                if !order.contains(&pos) {
                    order.push(pos);
                }
            } else {
                order.retain(|&p| p != pos);
            }
        }
    }
}
