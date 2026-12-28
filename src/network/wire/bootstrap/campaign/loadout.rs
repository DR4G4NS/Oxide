//! Validate and debit a launch in the prospective campaign copy. Only a
//! successfully published checkpoint makes the new balances authoritative.
use super::{invalid, playable, preset, Campaign, DynamicWorld, Result};
use crate::{
    engine::{base_parts::Schematic, typeio::TeamBlockPlan},
    game::{
        block_names::{block_id_from_name, block_name_from_id},
        content::{block_requirements, block_size, block_stats, is_core, item_stats},
    },
    network::{
        buildings::construction::{block_footprint, block_footprint_in, replacement},
        wire::tile_config::apply_authorized_config,
        world::team_core_snapshot,
    },
    state::{
        campaign::{Stock, ITEMS},
        LaunchSelection,
    },
};
use std::{collections::HashSet, path::Path};

pub(super) struct Deployment {
    pub from: String,
    pub cargo: Stock,
    cost: Stock,
    center: (i16, i16),
    tiles: Vec<TeamBlockPlan>,
}

pub(super) fn priority(block: i16) -> i32 {
    match block {
        220 | 221 | 305 => 10,
        432..=434 | 443 => 5,
        315 => -5,
        302 | 303 | 319 | 410 => -10,
        304 => -15,
        _ => 0,
    }
}

fn supports(planet: &str, block: i16) -> bool {
    let spec = crate::game::environment::environment(block);
    let on_planet = if planet == "erekir" {
        spec.erekir
    } else {
        spec.serpulo
    };
    on_planet && block_stats(block).supports_env(crate::game::campaign::default_environment(planet))
}

fn single(block: i16) -> Schematic {
    let size = i16::from(block_size(block));
    let center = (size - 1) / 2;
    Schematic {
        width: size,
        height: size,
        tiles: vec![TeamBlockPlan {
            x: center,
            y: center,
            rotation: 0,
            block,
            config: vec![0],
        }],
    }
}

fn compatible(planet: &str, item: i16) -> bool {
    item_stats(item).is_some_and(|i| {
        !i.removed
            && if planet == "erekir" {
                i.erekir
            } else {
                i.serpulo
            }
    })
}

impl Deployment {
    pub(super) fn plan(
        world: &DynamicWorld,
        progress: &Campaign,
        to: &str,
        options: &LaunchSelection,
    ) -> Result<Self> {
        let planet = playable(to).unwrap().0;
        if progress.bases.get(to).is_some_and(|b| b.has_core) {
            return Err(invalid("use campaign play to visit an existing base"));
        }
        let (loadout, designs) = match preset(to) {
            Some(p) => (p.loadout, p.designs),
            None if planet == "serpulo" => (true, true),
            None => return Err(invalid("launch requires an installed Erekir sector map")),
        };
        let default = if planet == "erekir" { 342 } else { 339 };
        let mut cargo: Stock = [0; ITEMS];
        if !loadout {
            for &(item, n) in &world.wave_rules.read().loadout {
                if compatible(planet, item) {
                    let amount = &mut cargo[item as usize];
                    *amount = amount.saturating_add(n.max(0));
                }
            }
        }
        let from = progress
            .launch_candidate(to, (!loadout).then_some(&cargo))
            .ok_or_else(|| invalid("no eligible base with the required launch resources"))?;
        let max_size = progress.bases[from].core_size.max(block_size(default));
        let custom = options.schematic.is_some();
        let mut design = if let Some(path) = &options.schematic {
            if !designs || options.core.is_some() {
                return Err(invalid("this launch cannot use a custom schematic"));
            }
            Schematic::read(Path::new(path))?
        } else {
            let block = if let Some(name) = &options.core {
                block_id_from_name(name)
                    .or_else(|| block_id_from_name(&format!("core-{name}")))
                    .filter(|&id| is_core(id))
                    .ok_or_else(|| invalid("unknown launch core"))?
            } else {
                default
            };
            single(block)
        };
        let mut cores = design.tiles.iter().filter(|t| is_core(t.block));
        let core = cores
            .next()
            .ok_or_else(|| invalid("schematic has no core"))?;
        let center = (core.x, core.y);
        let size = block_size(core.block);
        let dimension = i16::from(size) + 10;
        if cores.next().is_some()
            || size > max_size
            || design.width > dimension
            || design.height > dimension
            || (core.block != default && !designs)
            || (core.block >= 342) != (planet == "erekir")
        {
            return Err(invalid("incompatible core or launch dimensions"));
        }
        let capacity =
            block_stats(core.block).item_capacity / if planet == "erekir" { 4 } else { 2 };
        let mut cost: Stock = [0; ITEMS];
        let mut occupied = HashSet::new();
        for tile in &design.tiles {
            if !supports(planet, tile.block) {
                return Err(invalid("block unavailable on destination planet"));
            }
            if custom
                && (block_stats(tile.block).sandbox_only
                    || !block_name_from_id(tile.block).is_some_and(|name| progress.has(name)))
            {
                return Err(invalid("schematic contains a sandbox or locked block"));
            }
            let key = (i32::from(tile.x) << 16) | i32::from(tile.y);
            let cells = block_footprint_in(
                i32::from(design.width),
                i32::from(design.height),
                key,
                tile.block,
            )
            .ok_or_else(|| invalid("block footprint extends outside the schematic"))?;
            if !(0..=3).contains(&tile.rotation) || cells.iter().any(|cell| !occupied.insert(*cell))
            {
                return Err(invalid("overlapping or invalid blocks in launch schematic"));
            }
            for &(i, n) in block_requirements(tile.block) {
                cost[i] = cost[i]
                    .checked_add(n)
                    .ok_or_else(|| invalid("launch cost overflow"))?;
            }
        }
        if !loadout && !options.items.is_empty() {
            return Err(invalid("this sector requires its fixed cargo"));
        }
        let mut selected = HashSet::new();
        for (name, amount) in &options.items {
            let item = crate::logic::try_item_id_from_name(name)
                .ok_or_else(|| invalid("unknown launch item"))?;
            if !selected.insert(item)
                || !compatible(planet, item)
                || !progress.has(name)
                || !(0..=capacity).contains(amount)
            {
                return Err(invalid(
                    "duplicate, locked, incompatible or over-capacity cargo",
                ));
            }
            cargo[item as usize] = *amount;
        }
        design.tiles.sort_by_key(|t| -priority(t.block));
        Ok(Self {
            from: from.to_owned(),
            cargo,
            cost,
            center,
            tiles: design.tiles,
        })
    }

    fn debit(&self, progress: &mut Campaign) -> Result<()> {
        let account = progress.bases.get_mut(&self.from).unwrap();
        let mut remaining = account.items;
        for (i, amount) in remaining.iter_mut().enumerate() {
            *amount = amount
                .checked_sub(self.cost[i])
                .and_then(|n| n.checked_sub(self.cargo[i]))
                .filter(|n| *n >= 0)
                .ok_or_else(|| invalid("insufficient stock for the launch core and cargo"))?;
        }
        account.items = remaining;
        Ok(())
    }

    pub(super) fn deploy(
        mut self,
        progress: &mut Campaign,
        id: &str,
        w: &DynamicWorld,
        owner: u8,
        origin: i32,
    ) -> Result<Stock> {
        self.debit(progress)?;
        // FileMapGenerator keeps a map's original core on sectors with
        // fixed loadouts, even if it is larger than the launch core.
        if preset(id).is_some_and(|p| !p.loadout)
            && team_core_snapshot(w, owner)
                .iter()
                .any(|core| core.position == origin)
        {
            self.tiles.clear();
        }
        let delta = (
            (origin >> 16) - i32::from(self.center.0),
            i32::from(origin as i16) - i32::from(self.center.1),
        );
        for tile in self.tiles {
            let x = i32::from(tile.x) + delta.0;
            let y = i32::from(tile.y) + delta.1;
            let key = (x << 16) | i32::from(y as u16);
            if x < 0 || y < 0 || block_footprint(w, key, tile.block).is_none() {
                return Err(invalid("launch schematic exceeds the sector boundary"));
            }
            replacement::set_block(w, key, tile.block, owner, tile.rotation as u8);
            if !tile.config.is_empty() && tile.config != [0] {
                let building = w
                    .tiles
                    .get(&key)
                    .map(|t| t.clone())
                    .ok_or_else(|| invalid("launch configuration has no building"))?;
                if building.config != tile.config
                    && !apply_authorized_config(w, &building, &tile.config)
                {
                    return Err(invalid("invalid launch building configuration"));
                }
            }
        }
        let base = progress.bases.entry(id.to_owned()).or_default();
        base.launched_from = Some(self.from.clone());
        base.destination = Some(self.from);
        Ok(self.cargo)
    }
}

#[cfg(test)]
mod tests;
