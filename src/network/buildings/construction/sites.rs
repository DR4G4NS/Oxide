//! Rule visibility and per-block placement constraints shared by players,
//! autonomous builders and processor plans. All floor reads include live
//! overrides from world processors.
use super::*;
use crate::{
    game::{
        content::{block_navigation, block_requirements, block_size, block_stats, floor_drop},
        environment::environment,
    },
    network::combat::{floor_at_tile, overlay_at_tile},
};

fn coords(key: i32) -> (i32, i32) {
    (key >> 16, i32::from(key as i16))
}

fn core_zone_present(world: &DynamicWorld) -> bool {
    let overrides = &world.game_state.extras.floor_overrides;
    if overrides.iter().any(|floor| environment(*floor).core_zone) {
        return true;
    }
    world.floors.iter().enumerate().any(|(index, &f)| {
        environment(f).core_zone
            && world.width > 0
            && !overrides.contains_key(
                &(((index as i32 % world.width) << 16) | (index as i32 / world.width)),
            )
    })
}

/// BuilderComp checks the host's technology separately from visibility.
/// Existing construction sites are retained while a technology is locked.
pub(crate) fn unlocked(world: &DynamicWorld, team: u8, block: i16) -> bool {
    let rules = world.wave_rules.read_recursive();
    if rules.details.sector.is_none()
        || rules.editor
        || (rules.waves_enabled && team == rules.wave_team)
    {
        return true;
    }
    let progress = world.game_state.extras.campaign.lock();
    progress.active.is_none()
        || crate::game::block_names::block_name_from_id(block)
            .is_some_and(|name| progress.has(name))
}

/// Vanilla build visibility in an active match. Team-specific
/// infinite resources pay for construction but do not reveal sandbox blocks.
pub(crate) fn visible(world: &DynamicWorld, team: u8, block: i16) -> bool {
    let spec = environment(block);
    let rules = world.wave_rules.read();
    if spec.visibility == 0 {
        return false;
    }
    if rules.editor {
        return true;
    }
    if (rules.planet == "serpulo" && !spec.serpulo) || (rules.planet == "erekir" && !spec.erekir) {
        return false;
    }
    let unlimited =
        rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let shown = match spec.visibility {
        1 => true,
        3 => core_zone_present(world),
        4 => rules.allow_edit_world_processors,
        5 => unlimited,
        6 => rules.details.sector.is_some(),
        7 => {
            rules.details.sector.is_some() && {
                let progress = world.game_state.extras.campaign.lock();
                progress.legacy() && progress.has("advanced-launch-pad")
            }
        }
        8 => {
            unlimited
                || (rules.details.sector.is_some()
                    && !world.game_state.extras.campaign.lock().legacy())
        }
        9 => rules.lighting || unlimited,
        10 => rules.fog,
        _ => false,
    };
    if !shown && !rules.revealed_blocks.contains(&block) {
        return false;
    }
    let banned = rules.block_banned(block);
    if team == rules.wave_team && rules.waves_enabled {
        return !(banned && rules.hide_banned_blocks);
    }
    !banned && block_stats(block).supports_env(rules.env)
}

pub(crate) fn dark(world: &DynamicWorld, rules: &WaveRules, key: i32) -> bool {
    let (x, y) = coords(key);
    // Numbered sectors blend a polygonal rim independently of the
    // rectangular map limit, even when borderDarkness is disabled.
    if let Some(region) = rules
        .details
        .sector
        .as_deref()
        .and_then(|name| name.strip_prefix("serpulo-"))
        .and_then(|s| s.parse::<u16>().ok())
        .and_then(crate::engine::serpulo::region)
    {
        if region.rim_at(x, y, world.width, world.height) >= 3 {
            return true;
        }
    }
    if !rules.border_darkness {
        return false;
    }
    let (ox, oy, w, h) = if rules.limit_map_area {
        (
            rules.limit_x,
            rules.limit_y,
            rules.limit_width,
            rules.limit_height,
        )
    } else {
        (0, 0, world.width, world.height)
    };
    x <= ox
        || y <= oy
        || x >= ox.saturating_add(w).saturating_sub(1)
        || y >= oy.saturating_add(h).saturating_sub(1)
}

fn touches_shallows(world: &DynamicWorld, start: i32, size: i32) -> bool {
    let (x, y) = coords(start);
    let shallow = |(i, j)| {
        (0..world.width).contains(&i)
            && (0..world.height).contains(&j)
            && !block_navigation(floor_at_tile(world, i, j)).deep
    };
    (0..size).any(|d| {
        [
            (x - 1, y + d),
            (x + size, y + d),
            (x + d, y - 1),
            (x + d, y + size),
        ]
        .into_iter()
        .any(shallow)
    })
}

fn core_allowed(
    world: &DynamicWorld,
    team: u8,
    block: i16,
    pos: i32,
    cells: &[i32],
    all_zone: bool,
) -> bool {
    let (free, price) = {
        let rules = world.wave_rules.read();
        if rules.editor || rules.core_build_and_config {
            return true;
        }
        (
            rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed),
            rules.build_cost_multiplier,
        )
    };
    if all_zone
        && !cells
            .iter()
            .any(|&key| matches!(effective_block(world, key), 339..=344))
    {
        return true;
    }
    let current = effective_block(world, pos);
    if !matches!(current, 339..=344)
        || block_size(current) >= block_size(block)
        || (environment(block).needs_zone && !all_zone)
        || team_core_snapshot(world, team).is_empty()
    {
        return false;
    }
    if free {
        return true;
    }
    let stock = items_for_team(world, team);
    block_requirements(block).iter().all(|&(item, n)| {
        stock.get(item).copied().unwrap_or(0) >= (n as f32 * price).round() as i32
    })
}

fn assembly_rect(pos: i32, block: i16, rotation: u8) -> (f32, f32, f32) {
    let (x, y) = building_world_center(pos, block);
    let area = f32::from(environment(block).assembly_size);
    let len = (area + f32::from(block_size(block))) * 4.;
    let (dx, dy) = match rotation % 4 {
        0 => (len, 0.),
        1 => (0., len),
        2 => (-len, 0.),
        _ => (0., -len),
    };
    (x + dx, y + dy, area * 4.)
}

fn assembly_clear(world: &DynamicWorld, team: u8, block: i16, pos: i32, rotation: u8) -> bool {
    let (x, y, r) = assembly_rect(pos, block, rotation);
    !world.tiles.iter().any(|t| {
        if t.team != team || t.position == pos {
            return false;
        }
        let actual = if is_construct_block(t.block) {
            i16::try_from(t.stored_amount).unwrap_or_default()
        } else {
            t.block
        };
        if environment(actual).assembly_size == 0 {
            return false;
        }
        let (ox, oy, other) = assembly_rect(t.position, actual, t.rotation);
        (ox - x).abs() < r + other + 0.1 && (oy - y).abs() < r + other + 0.1
    })
}

pub(crate) fn wall_yield(world: &DynamicWorld, block: i16, position: i32, rotation: u8) -> f32 {
    let size = i32::from(block_size(block));
    let (cx, cy) = coords(position);
    let (x, y) = (cx - (size - 1) / 2, cy - (size - 1) / 2);
    (0..size)
        .filter_map(|i| {
            let (px, py) = match rotation % 4 {
                0 => (x + size, y + i),
                1 => (x + i, y + size),
                2 => (x - 1, y + i),
                _ => (x + i, y - 1),
            };
            if !(0..world.width).contains(&px) || !(0..world.height).contains(&py) {
                return None;
            }
            let wall = effective_block(world, (px << 16) | py);
            block_navigation(wall)
                .solid
                .then(|| environment(wall).value(environment(block).wall_attribute))
        })
        .sum()
}

/// Caller supplies the complete, in-bounds footprint. Placement tests sum
/// raw ground attributes. Running machines separately apply their boosts.
pub(crate) fn terrain(
    world: &DynamicWorld,
    team: u8,
    block: i16,
    pos: i32,
    rotation: u8,
    cells: &[i32],
) -> bool {
    let b = block_stats(block);
    let spec = environment(block);
    let size = i32::from(b.size);
    if cells.len() != (size * size) as usize || cells.is_empty() {
        return false;
    }
    let rules = world.wave_rules.read();
    if rules.static_fog && crate::network::fog::applies(&rules, team) {
        let view = world.strategy.fog.read();
        if !cells.iter().all(|&p| {
            let (x, y) = coords(p);
            view.discovered(team, x, y)
        }) {
            return false;
        }
    }
    if (!spec.ignore_darkness && dark(world, &rules, pos))
        || (size == 2 && cells.iter().any(|&key| dark(world, &rules, key)))
    {
        return false;
    }
    drop(rules);
    let (start_x, start_y) = coords(cells[0]);
    let mut shallow = false;
    let mut all_zone = true;
    let mut supported = 0.;
    let mut attributes = 0.;
    let mut liquid = None;
    let mut mineable = false;
    for &key in cells {
        let (x, y) = coords(key);
        let ground = floor_at_tile(world, x, y);
        let floor = block_stats(ground);
        if (!floor.placeable_floor && !spec.ignore_darkness)
            || (b.requires_water && floor.liquid_drop != 0)
        {
            return false;
        }
        let deep = block_navigation(ground).deep;
        if deep && !b.floating && !b.requires_water && !b.placeable_liquid {
            return false;
        }
        if !deep
            && (x == start_x || x == start_x + size - 1 || y == start_y || y == start_y + size - 1)
        {
            shallow = true;
        }
        let props = environment(ground);
        all_zone &= props.core_zone;
        let value = props.value(spec.attribute);
        attributes += value;
        if !floor.is_liquid {
            supported += spec.base + value;
        }
        if b.pump_liquid == -2 && floor.liquid_drop >= 0 {
            if liquid.is_some_and(|id| id != floor.liquid_drop) {
                return false;
            }
            liquid = Some(floor.liquid_drop);
        }
        if b.drill && !mineable && !environment(effective_block(world, key)).static_wall {
            mineable = floor_drop(ground, overlay_at_tile(world, x, y))
                .is_some_and(|(item, hardness)| spec.drills(item, hardness));
        }
    }
    if !b.requires_water
        && !b.placeable_liquid
        && !shallow
        && !touches_shallows(world, cells[0], size)
    {
        return false;
    }
    if b.drill && !mineable {
        return false;
    }
    if b.pump_liquid == -2 {
        return liquid.is_some();
    }
    if b.pump_liquid >= 0 {
        return supported > 0.00001;
    }
    if spec.thermal {
        return attributes > spec.minimum;
    }
    if spec.attribute >= 0 {
        return spec.base + attributes >= spec.minimum;
    }
    if spec.wall_attribute >= 0 {
        return wall_yield(world, block, pos, rotation) > 0.;
    }
    if spec.cargo_unit >= 0 {
        return can_create_unit(world, team, spec.cargo_unit);
    }
    if spec.assembly_size > 0 {
        return assembly_clear(world, team, block, pos, rotation);
    }
    if matches!(block, 339..=344) {
        return core_allowed(world, team, block, pos, cells, all_zone);
    }
    if module_tier(block) > 0 || erekir_drill_spec(block).is_some() {
        let candidate = DynamicTile {
            block,
            position: pos,
            rotation,
            team,
            ..Default::default()
        };
        if let Some(stats) = erekir_drill_spec(block) {
            return !beam_drill_facing(world, &candidate, &stats).is_empty();
        }
        return assembler_for_module(world, &candidate).is_some();
    }
    true
}
