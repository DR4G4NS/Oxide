//! Shared subclass data in UnitBlock snapshots and map saves. The surrounding
//! Building base and the MSAV chunk revision belong to the respective callers.
use crate::engine::world_stream::entity_content::EntityContent;
use crate::network::codec::{Reads, Writes};
use crate::network::economy::assembly::Cycle;
use crate::network::economy::{
    assembler_plan, assembler_tier, unit_block_pay_rotation, unit_block_pay_vector,
};
use crate::network::units::controller::write_carried_payload;
use crate::network::wire::tile_config::{
    configured_unit_command, factory_plan_config, resolved_unit_factory_plan,
};
use crate::network::world::{BuildingCommand, DynamicTile, DynamicWorld};
use std::io::{Cursor, Error, ErrorKind, Result};

#[derive(Default)]
pub(crate) struct UnitBlockLinks {
    command: Option<BuildingCommand>,
    drones: Vec<i32>,
}

impl UnitBlockLinks {
    pub(crate) fn from_core(t: &DynamicTile, revision: u8, data: &[u8]) -> Option<Self> {
        if revision == 0 {
            return None;
        }
        let mut input = Cursor::new(data);
        let command = read_rally(&mut input, t.position).ok()??;
        Some(Self {
            command: Some(command),
            drones: Vec::new(),
        })
    }

    pub(crate) fn from_source(t: &DynamicTile) -> Option<Self> {
        let (target_x, target_y) = super::payload::Motion::get(t).command?;
        Some(Self {
            command: Some(BuildingCommand {
                position: t.position,
                target_x,
                target_y,
            }),
            drones: Vec::new(),
        })
    }
}

fn read_rally(input: &mut Cursor<&[u8]>, position: i32) -> Result<Option<BuildingCommand>> {
    let target_x = input.read_f()?;
    let target_y = input.read_f()?;
    Ok(
        (target_x.is_finite() && target_y.is_finite()).then_some(BuildingCommand {
            position,
            target_x,
            target_y,
        }),
    )
}

fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

fn plan_time(block: i16, tier: usize) -> f32 {
    assembler_plan(block, tier.min(1)).map_or(1.0, |(_, time, _)| time)
}

pub(crate) fn stack_type(content: i16) -> u8 {
    // The six unit IDs in both tiers of the three vanilla recipes have
    // no overlap with the legal wall inputs. PayloadSeq stores the type.
    if matches!(content, 38 | 39 | 43 | 44 | 49 | 50) {
        6
    } else {
        1
    }
}

pub(crate) fn write_tail(
    out: &mut Vec<u8>,
    tile: &DynamicTile,
    world: Option<&DynamicWorld>,
) -> Result<()> {
    let (x, y) = unit_block_pay_vector(tile);
    out.write_f(x)?;
    out.write_f(y)?;
    out.write_f(if matches!(tile.block, 393..=396) {
        tile.payload_rotation
    } else {
        unit_block_pay_rotation(tile)
    })?;
    if let Some(payload) = tile.payload.as_deref() {
        write_carried_payload(out, payload)?;
    } else {
        out.write_bool(false)?;
    }
    match tile.block {
        396 => return Ok(()),
        393..=395 => {
            let tier = world.map_or(0, |w| assembler_tier(w, tile));
            out.write_f(Cycle::progress(tile, plan_time(tile.block, tier)))?;
            let drones = world
                .filter(|_| !Cycle::pending_drones(tile))
                .map(|w| w.assembler_drone_ids(tile.position))
                .unwrap_or_default();
            out.write_b(drones.len().min(4) as u8)?;
            for drone in drones.iter().take(4) {
                out.write_i(*drone)?;
            }
            let entries = tile.payload_inventory.iter().filter(|(_, n)| *n > 0);
            let size = i16::try_from(entries.clone().count())
                .map_err(|_| invalid("oversized payload inventory"))?;
            out.write_s(-size)?;
            for &(id, amount) in entries {
                out.write_b(stack_type(id))?;
                out.write_s(id)?;
                out.write_i(amount)?;
            }
        }
        377..=379 | 386..=388 => {
            out.write_f(tile.production_progress.max(0.0))?;
            let plan =
                resolved_unit_factory_plan(tile.block, &tile.config).map_or(-1, |(index, _)| index);
            out.write_s(plan)?;
        }
        380..=383 | 389..=392 => out.write_f(tile.production_progress.max(0.0))?,
        _ => return Err(invalid("unexpected unit building")),
    }
    let target = world.and_then(|w| {
        w.building_commands
            .get(&tile.position)
            .map(|cmd| (cmd.target_x, cmd.target_y))
    });
    let (x, y) = target.unwrap_or((f32::NAN, f32::NAN));
    out.write_f(x)?;
    out.write_f(y)?;
    if !matches!(tile.block, 393..=395) {
        out.write_b(configured_unit_command(tile).unwrap_or(255))?;
    }
    Ok(())
}

/// Decode into a temporary record. Install links only after all tiles exist,
/// when module adjacency can determine the actual assembler production time.
pub(crate) fn read_tail(
    tile: &mut DynamicTile,
    bytes: &[u8],
    ids: &EntityContent,
) -> Result<UnitBlockLinks> {
    if bytes.is_empty() {
        return Ok(UnitBlockLinks::default());
    }
    let mut input = Cursor::new(bytes);
    let links = read(tile, &mut input, None, 0, ids)?;
    if input.position() != bytes.len() as u64 {
        return Err(invalid("trailing unit building bytes"));
    }
    Ok(links)
}

/// Nested records have no length prefix. The version determines the
/// presence of each optional field, even when another payload follows.
pub(crate) fn read_embedded(
    tile: &mut DynamicTile,
    input: &mut Cursor<&[u8]>,
    revision: u8,
    depth: usize,
    ids: &EntityContent,
) -> Result<()> {
    read(tile, input, Some(revision), depth, ids).map(|_| ())
}

fn read(
    tile: &mut DynamicTile,
    input: &mut Cursor<&[u8]>,
    revision: Option<u8>,
    depth: usize,
    ids: &EntityContent,
) -> Result<UnitBlockLinks> {
    let mut links = UnitBlockLinks::default();
    let end = input.get_ref().len() as u64;
    let x = input.read_f()?;
    let y = input.read_f()?;
    let angle = input.read_f()?;
    if !x.is_finite() || !y.is_finite() || !angle.is_finite() {
        return Err(invalid("non-finite unit building payload position"));
    }
    tile.payload_rotation = angle;
    tile.payload_accum = if x == 0.0 && y == 0.0 {
        Vec::new()
    } else {
        vec![x, y]
    };
    tile.payload = crate::engine::save_io::read_saved_payload(input, depth, ids)?.map(Box::new);
    if tile.block == 396
        || revision.is_none() && input.position() == end
        || revision == Some(0) && matches!(tile.block,380..=383|389..=392)
    {
        return Ok(links);
    }
    let progress = input.read_f()?;
    if !progress.is_finite() || progress < 0.0 {
        return Err(invalid("invalid unit building progress"));
    }
    tile.production_progress = progress;
    let assembler = matches!(tile.block, 393..=395);
    if assembler {
        let time = plan_time(tile.block, 0);
        Cycle::load(tile, progress.min(1.0), time);
        let count = input.read_b()?;
        if count > 4 {
            return Err(invalid("too many assembler drones"));
        }
        for _ in 0..count {
            let drone = input.read_i()?;
            if drone >= 0 && !links.drones.contains(&drone) {
                links.drones.push(drone);
            }
        }
        let count = input.read_s()?;
        if count.unsigned_abs() > 64 {
            return Err(invalid("oversized assembler payload sequence"));
        }
        tile.payload_inventory.clear();
        for _ in 0..count.unsigned_abs() {
            let kind = if count < 0 { input.read_b()? } else { 1 };
            let raw = input.read_s()?;
            let id = match kind {
                1 => ids.block(raw)?,
                6 => ids.unit(raw)?,
                _ => return Err(invalid("invalid assembler payload type")),
            };
            let amount = input.read_i()?;
            if kind != stack_type(id)
                || !crate::game::content::valid_content_id(kind, id)
                || !(0..=1_000_000).contains(&amount)
            {
                return Err(invalid("invalid assembler payload stack"));
            }
            if amount > 0 {
                tile.payload_inventory.push((id, amount));
            }
        }
    } else if matches!(tile.block, 377..=379 | 386..=388) {
        tile.config = factory_plan_config(input.read_s()?.max(-1));
    }
    // Older subclasses ended before commandPos and/or command.
    if revision.map_or(input.position() < end, |v| {
        v >= if assembler { 1 } else { 2 }
    }) {
        links.command = read_rally(input, tile.position)?;
    }
    if !assembler && revision.map_or(input.position() < end, |v| v >= 3) {
        let id = input.read_b()?;
        tile.factory_command = if id == 255 {
            None
        } else {
            ids.content(16, i16::from(id)).map(|id| id as u8)
        };
    }
    Ok(links)
}

pub(crate) fn restore_links(world: &DynamicWorld, position: i32, links: UnitBlockLinks) {
    if let Some(command) = links.command {
        world.building_commands.insert(position, command);
    }
    let Some(tile) = world.tiles.get(&position).map(|tile| tile.clone()) else {
        return;
    };
    if !matches!(tile.block, 393..=395) {
        return;
    }
    let tier = assembler_tier(world, &tile);
    if tier > 0 {
        let progress = Cycle::progress(&tile, plan_time(tile.block, 0));
        let time = plan_time(tile.block, tier);
        if let Some(mut tile) = world.tiles.get_mut(&position) {
            Cycle::load(&mut tile, progress, time);
        }
    }
    if !links.drones.is_empty() {
        world.game_state.extras.assembler_drones.lock().insert(
            position,
            crate::state::game_state::AssemblerDroneBind {
                unit_ids: links.drones,
                progress: 0.0,
            },
        );
    }
}
