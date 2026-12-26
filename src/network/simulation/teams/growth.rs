//! The base planner puts complete designs into the ordinary team queue.
//! The builder controllers below it own travel, progress and resource use.
use crate::{
    engine::{
        base_parts::Design,
        typeio::{TeamBlockPlan, TeamPlans},
    },
    game::{
        arc_cos, arc_sin,
        content::{block_navigation, block_size, block_stats, floor_drop},
        environment::environment,
        within,
    },
    network::{
        buildings::construction::{block_footprint, building_world_center, effective_block, work},
        combat::{
            aim::command::support::due,
            enemy::{
                enemy_goals_field, floor_at_tile, last_ground_spawn, navigation_index,
                overlay_at_tile, world_to_tile, NavigationClass,
            },
        },
        world::{registered_core_teams, team_core_snapshot, DynamicWorld, TeamCore, UnitBuildPlan},
    },
    state::strategy::Base,
};
use std::collections::HashSet;

fn pack(x: i32, y: i32) -> i32 {
    (x << 16) | i32::from(y as u16)
}
fn pos(key: i32) -> (i32, i32) {
    (key >> 16, i32::from(key as i16))
}

fn drop_at(world: &DynamicWorld, x: i32, y: i32) -> Option<(i16, u8)> {
    floor_drop(floor_at_tile(world, x, y), overlay_at_tile(world, x, y))
}

/// Reserve a corridor around the ground route. Recompute at most fifty
/// steps per tick while keeping the previous complete route available.
fn plan_path(world: &DynamicWorld, team: u8, base: &mut Base, now: f32, has_core: bool) {
    if !base.scanning && (due(&mut base.refresh, now, 10800.) || !base.started) && has_core {
        base.started = true;
        base.scanning = true;
        base.path_progress.clear();
    }
    if !base.scanning {
        return;
    }
    if base.steps >= world.width.saturating_mul(world.height) {
        base.scanning = false;
        base.steps = 0;
        base.path_progress.clear();
        return;
    }
    let Some((mut x, mut y)) = base.cursor else {
        base.cursor = last_ground_spawn(world);
        base.scanning = base.cursor.is_some();
        return;
    };
    let opponents: Vec<_> = registered_core_teams(world)
        .into_iter()
        .filter(|&id| id != team && id != 0)
        .flat_map(|id| team_core_snapshot(world, id))
        .filter(|core| core.health > 0.)
        .collect();
    let mut goals = Vec::new();
    let mut occupied = HashSet::new();
    for core in opponents {
        let (cx, cy) = pos(core.position);
        goals.extend(navigation_index(world, cx, cy));
        if let Some(cells) = block_footprint(world, core.position, core.block) {
            occupied.extend(cells);
        }
    }
    {
        let rules = world.wave_rules.read();
        if rules.waves_enabled && rules.default_team == team {
            for &(x, y) in world.enemy_spawns.read().iter() {
                goals.extend(navigation_index(world, i32::from(x), i32::from(y)));
            }
        }
    }
    let weights = enemy_goals_field(world, NavigationClass::Ground, team, goals);
    for _ in 0..50 {
        let mut best = u32::MAX;
        let mut next = None;
        for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            let Some(i) = navigation_index(world, x + dx, y + dy) else {
                continue;
            };
            if weights.passable[i] && weights[i] < best {
                best = weights[i];
                next = Some((x + dx, y + dy));
            }
        }
        let Some(cell) = next else {
            base.steps = i32::MAX;
            return;
        };
        (x, y) = cell;
        base.cursor = next;
        for dx in -1..=1 {
            for dy in -1..=1 {
                base.path_progress.insert(pack(x + dx, y + dy));
            }
        }
        if occupied.contains(&pack(x, y)) {
            base.cursor = None;
            base.scanning = false;
            base.steps = 0;
            std::mem::swap(&mut base.corridor, &mut base.path_progress);
            base.path_progress.clear();
            return;
        }
        base.steps += 1;
    }
}

fn dark(world: &DynamicWorld, x: i32, y: i32) -> bool {
    let rules = world.wave_rules.read();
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

fn terrain_allows(
    world: &DynamicWorld,
    team: u8,
    block: i16,
    cells: &[i32],
    ore: Option<i16>,
) -> bool {
    let b = block_stats(block);
    let spec = environment(block);
    let rules = world.wave_rules.read();
    let env = rules.env;
    if matches!(rules.planet.as_str(), "serpulo") && !spec.serpulo
        || matches!(rules.planet.as_str(), "erekir") && !spec.erekir
    {
        return false;
    }
    let wave = rules.waves_enabled && rules.wave_team == team;
    drop(rules);
    if !wave
        && (b.env_enabled & env == 0
            || b.env_disabled & env != 0
            || b.env_required & env != b.env_required)
    {
        return false;
    }
    let mut supported = 0.;
    let mut attributes = 0.;
    let mut liquid = None;
    let mut mineable = false;

    for &key in cells {
        let (x, y) = pos(key);
        if b.size == 2 && dark(world, x, y) {
            return false;
        }
        let ground = floor_at_tile(world, x, y);
        let floor = block_stats(ground);
        if !floor.placeable_floor || (b.requires_water && floor.liquid_drop != 0) {
            return false;
        }
        let value = environment(ground).value(spec.attribute);
        attributes += value;
        if !floor.is_liquid {
            supported += spec.base + value;
        }
        if block_navigation(ground).deep && !b.floating && !b.placeable_liquid && !b.requires_water
        {
            return false;
        }
        if b.pump_liquid == -2 && floor.liquid_drop >= 0 {
            if liquid.is_some_and(|id| id != floor.liquid_drop) {
                return false;
            }
            liquid = Some(floor.liquid_drop);
        }
        if b.drill {
            if let Some((item, hardness)) = drop_at(world, x, y) {
                if ore.is_some_and(|required| required != item) {
                    return false;
                }
                mineable |= spec.drills(item, hardness);
            }
        }
    }
    if b.drill && !mineable {
        return false;
    }
    if b.pump_liquid == -2 {
        return liquid.is_some();
    }
    if spec.thermal && attributes <= spec.minimum {
        return false;
    }
    if spec.attribute >= 0 && !spec.thermal && spec.base + attributes < spec.minimum {
        return false;
    }
    if b.pump_liquid >= 0 && supported <= 0.00001 {
        return false;
    }
    true
}

fn blocked_payload_edge(world: &DynamicWorld, tile: &TeamBlockPlan) -> bool {
    // The source checks these edges in schematic coordinates before
    // applying the origin offset to the queued plans.
    let size = i32::from(block_size(tile.block));
    let x = i32::from(tile.x) - (size - 1) / 2;
    let y = i32::from(tile.y) - (size - 1) / 2;
    (0..size).any(|i| {
        [
            (x - 1, y + i),
            (x + size, y + i),
            (x + i, y - 1),
            (x + i, y + size),
        ]
        .iter()
        .any(|&(px, py)| {
            navigation_index(world, px, py).is_some()
                && block_stats(effective_block(world, pack(px, py))).has_building
        })
    })
}

fn fit(
    world: &DynamicWorld,
    team: u8,
    path: &HashSet<i32>,
    item: Option<i16>,
    mut design: Design,
    at: (i32, i32),
) -> Option<Vec<TeamBlockPlan>> {
    let dx = at.0 - i32::from(design.center.0);
    let dy = at.1 - i32::from(design.center.1);
    for tile in &mut design.tiles {
        let block = tile.block;
        if block_stats(block).payload_path && blocked_payload_edge(world, tile) {
            return None;
        }
        let (x, y) = (dx + i32::from(tile.x), dy + i32::from(tile.y));
        navigation_index(world, x, y)?;
        if dark(world, x, y) {
            return None;
        }
        let key = pack(x, y);
        let cells = block_footprint(world, key, block)?;
        if (block_navigation(block).solid && cells.iter().any(|pos| path.contains(pos)))
            || !terrain_allows(world, team, block, &cells, item)
        {
            return None;
        }
        let plan = UnitBuildPlan {
            position: key,
            block,
            rotation: tile.rotation as u8,
            breaking: false,
            config: vec![],
        };
        if !work::valid(world, team, &plan) || work::occupied_by_ground_unit(world, &plan) {
            return None;
        }
        tile.x = x as i16;
        tile.y = y as i16;
    }
    Some(design.tiles)
}

fn choose(
    world: &DynamicWorld,
    team: u8,
    base: &Base,
    cores: &[TeamCore],
) -> Option<Vec<TeamBlockPlan>> {
    let catalog = &world.game_state.base_parts.groups;
    let spawns = world.enemy_spawns.read().clone();
    let wave = team == world.wave_rules.read().wave_team;
    if cores.is_empty() && (!wave || spawns.is_empty()) {
        return None;
    }
    for _ in 0..6 {
        let (x, y) = {
            let mut state = world.game_state.extras.destruction.lock();
            let rand = &mut state.rand;
            let (ox, oy) = if cores.is_empty() {
                let spawn = spawns[rand.sequence_index(spawns.len())];
                (i32::from(spawn.0), i32::from(spawn.1))
            } else {
                let core = cores[rand.sequence_index(cores.len())];
                let pt = building_world_center(core.position, core.block);
                (world_to_tile(pt.0), world_to_tile(pt.1))
            };
            let length = rand.below(151) as f32;
            let rad = rand.next_float() * std::f32::consts::TAU;
            (
                ((ox as f32 + arc_cos(rad) * length) as i32).clamp(0, world.width - 1),
                ((oy as f32 + arc_sin(rad) * length) as i32).clamp(0, world.height - 1),
            )
        };
        if spawns
            .iter()
            .any(|&(sx, sy)| within(f32::from(sx), f32::from(sy), x as f32, y as f32, 40.))
        {
            continue;
        }
        let ore = drop_at(world, x, y)
            .map(|p| p.0)
            .filter(|id| catalog.contains_key(&Some(*id)));
        let (index, turn) = {
            let mut state = world.game_state.extras.destruction.lock();
            let rand = &mut state.rand;
            if ore.is_none() && rand.next_float() >= 0.01 {
                continue;
            }
            let Some(options) = catalog.get(&ore) else {
                continue;
            };
            (rand.sequence_index(options.len()), rand.below(5) as i16 - 2)
        };
        let design = catalog[&ore][index].rotated(turn);
        if let Some(plans) = fit(world, team, &base.corridor, ore, design, (x, y)) {
            return Some(plans);
        }
    }
    None
}

pub(super) fn update(
    world: &DynamicWorld,
    team: u8,
    cores: &[TeamCore],
    tier: f32,
    now: f32,
) -> bool {
    let mut bases = world.strategy.bases.lock();
    let base = bases.entry(team).or_default();
    if world.game_state.base_parts.is_empty() {
        if !base.started {
            tracing::warn!("Team {team} can rebuild existing plans. New designs require --base-parts-jar or a cached release.");
            base.started = true;
        }
        return false;
    }
    plan_path(world, team, base, now, !cores.is_empty());
    let team_id = i32::from(team);
    if (base.scanning && base.corridor.is_empty())
        || world
            .team_build_plans
            .read()
            .teams
            .iter()
            .any(|g| g.team == team_id && !g.plans.is_empty())
        || !due(&mut base.step, now, 12. + (2. - 12.) * tier)
    {
        return false;
    }
    let Some(plans) = choose(world, team, base, cores) else {
        return false;
    };
    let mut queue = world.team_build_plans.write();
    if let Some(group) = queue.teams.iter_mut().find(|g| g.team == team_id) {
        if !group.plans.is_empty() {
            return false;
        }
        group.plans = plans;
    } else {
        queue.teams.push(TeamPlans {
            team: team_id,
            plans,
        });
    }
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    true
}
