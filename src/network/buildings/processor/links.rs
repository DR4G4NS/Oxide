//! Link edits sent as a packed tile position leave the program intact.
use crate::game::content::{block_placement, block_stats};
use crate::logic::{LogicContainer, LOGIC_MAX_LINKS};
use crate::network::{
    buildings::{
        config,
        construction::{building_world_center, dynamic_at},
        data::BuildingData,
    },
    codec::{Reads, Writes},
    world::{DynamicTile, DynamicWorld},
};
use std::io::Cursor;

pub(crate) struct LinkAccess {
    center: (f32, f32),
    range: f32,
    team: u8,
    privileged: bool,
    excluded: Option<u8>,
}

impl LinkAccess {
    pub(crate) fn new(world: &DynamicWorld, position: i32, block: i16, team: u8) -> Self {
        let rules = world.wave_rules.read();
        Self {
            center: building_world_center(position, block),
            range: match block {
                432 => 80.,
                433 => 176.,
                434 => 336.,
                _ => f32::MAX,
            },
            team,
            privileged: block == 443,
            excluded: (!rules.world_processor_player_link).then_some(rules.default_team),
        }
    }

    pub(crate) fn valid(&self, target: &DynamicTile) -> bool {
        if !(1..447).contains(&target.block)
            || !block_stats(target.block).has_building
            || (5..=20).contains(&target.block)
        {
            return false;
        }
        if self.privileged {
            return Some(target.team) != self.excluded;
        }
        let (tx, ty) = building_world_center(target.position, target.block);
        let distance = self.range + f32::from(block_stats(target.block).size) * 4.;
        target.team == self.team
            && !block_placement(target.block).privileged
            && (tx - self.center.0).powi(2) + (ty - self.center.1).powi(2) <= distance * distance
    }
}

fn next_name(code: &LogicContainer, block: i16) -> Option<String> {
    let name = crate::game::block_names::block_name_from_id(block)?;
    let mut parts = name.rsplit('-');
    let tail = parts.next()?;
    let prefix = if tail == "large" || tail.parse::<f32>().is_ok() {
        parts.next().unwrap_or(tail)
    } else {
        tail
    };
    let mut used = vec![false; code.names.len() + 2];
    for n in &code.names {
        if let Some(index) = n.strip_prefix(prefix).and_then(|s| s.parse::<usize>().ok()) {
            if let Some(slot) = used.get_mut(index) {
                *slot = true;
            }
        }
    }
    let next = (1..used.len()).find(|&i| !used[i])?;
    Some(format!("{prefix}{next}"))
}

pub(crate) fn reset_targets(world: &DynamicWorld, origin: i32, links: &[i32], removing: bool) {
    for pos in links {
        if let Some(mut target) = world.tiles.get_mut(pos) {
            if target.disabled_by == Some(origin) {
                if removing || target.block != 431 {
                    target.enabled = true;
                }
                target.disabled_by = None;
            }
        }
    }
}

fn toggle(world: &DynamicWorld, tile: &DynamicTile, pos: i32) -> Option<(Vec<u8>, Option<i32>)> {
    let block = dynamic_at(world, pos)?;
    let access = LinkAccess::new(world, tile.position, tile.block, tile.team);
    if !access.valid(&block) {
        return None;
    }
    let mut code = if tile.config == [0] || tile.config.is_empty() {
        LogicContainer::default()
    } else {
        crate::logic::parse_logic_container(config::logic_payload(&tile.config)?)?
    };
    let (x, y) = ((tile.position >> 16) as i16, tile.position as i16);
    let target = (
        ((block.position >> 16) as i16).checked_sub(x)?,
        (block.position as i16).checked_sub(y)?,
    );
    let mut removed = None;
    for index in (0..code.links.len()).rev() {
        let (dx, dy) = code.links[index];
        let at = (i32::from(x.checked_add(dx)?) << 16) | i32::from(y.checked_add(dy)? as u16);
        if (dx, dy) == target || dynamic_at(world, at).is_some_and(|t| t.position == block.position)
        {
            code.names.remove(index);
            code.links.remove(index);
            removed = Some(block.position);
        }
    }
    if removed.is_none() {
        if code.links.len() >= LOGIC_MAX_LINKS as usize {
            return None;
        }
        code.names.push(next_name(&code, block.block)?);
        code.links.push(target);
    }
    let bytes = code.compress().ok()?;
    let mut config = vec![config::TYPEIO_BYTE_ARRAY];
    config.write_i(bytes.len() as i32).ok()?;
    config.extend_from_slice(&bytes);
    Some((config, removed))
}

fn tag(raw: &[u8]) -> Option<String> {
    let (4, bytes) = raw.split_first()? else {
        return None;
    };
    let mut cursor = Cursor::new(bytes);
    let value = cursor.read_typeio_string().ok()??;
    (cursor.position() == bytes.len() as u64
        && value.encode_utf16().count() < crate::logic::LOGIC_MAX_NAME_LENGTH)
        .then_some(value)
}

pub(crate) fn valid_config(block: i16, raw: &[u8]) -> bool {
    matches!(raw, [1, _, _, _, _])
        || config::valid_logic_object(raw)
        || (block == 443 && tag(raw).is_some())
}

pub(crate) fn apply_config(world: &DynamicWorld, tile: &DynamicTile, raw: &[u8]) -> bool {
    if tile.block == 443 {
        let rules = world.wave_rules.read();
        if !rules.editor && !rules.allow_edit_world_processors {
            return false;
        }
    }
    let mut data = tile.processor().cloned().unwrap_or_default();
    let (config, removed) = match raw {
        [1, a, b, c, d] => {
            let Some(result) = toggle(world, tile, i32::from_be_bytes([*a, *b, *c, *d])) else {
                return false;
            };
            result
        }
        [4, ..] if tile.block == 443 => {
            let Some(value) = tag(raw) else {
                return false;
            };
            if data.tag.as_ref() == Some(&value) {
                return false;
            }
            data.tag = Some(value);
            (tile.config.clone(), None)
        }
        _ if config::valid_logic_object(raw) && tile.config != raw => {
            data.variables.clear();
            data.waits.clear();
            (raw.to_vec(), None)
        }
        _ => return false,
    };
    let Some(mut current) = world.tiles.get_mut(&tile.position) else {
        return false;
    };
    if current.generation != tile.generation
        || current.block != tile.block
        || current.config != tile.config
        || current.team != tile.team
    {
        return false;
    }
    current.config = config;
    current.building_data = Some(Box::new(BuildingData::Processor(data)));
    drop(current);
    if let Some(target) = removed {
        reset_targets(world, tile.position, &[target], false);
    }
    if raw == [0] {
        world.logic_executors.remove(&tile.position);
    }
    true
}
