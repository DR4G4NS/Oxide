//! Spatial MLog queries. The public operands use tiles, while distance
//! checks run in the same world coordinate system as the server.
use super::ops::TileLayer;
use super::{ExecutorState, LObject, UlocGroup, UlocKind, UlocSpec, WorldView};
use crate::game::{content, unit_types::unit_stats, within};
use crate::network::{
    buildings::{
        construction::{base_block, base_origin, dynamic_at},
        snapshot::dynamic_tile_health,
    },
    combat::enemy::{floor_at_tile, overlay_at_tile, world_to_tile},
    economy::building_center,
    units::mining::ore_index,
    world::UnitAuthority,
};
use crate::state::game_state::LocatedTarget;

impl UlocGroup {
    fn matches(self, block: i16) -> bool {
        // BlockFlag ordinals, independent of block registry order.
        let bit = match self {
            Self::Core => 0,
            Self::Storage => 1,
            Self::Generator => 2,
            Self::Turret => 3,
            Self::Factory => 4,
            Self::Repair => 5,
            Self::Battery => 6,
            Self::Reactor => 7,
            Self::Resupply => 8,
            Self::Drill => 9,
            Self::Shield => 10,
            Self::LaunchPad => 11,
            Self::CargoUnload => 12,
            Self::Unit => 13,
            Self::FogRadius => 14,
            Self::SteamVent => 15,
            Self::BlockRepair => 16,
            Self::Synced => 17,
            Self::All => return true,
        };
        content::block_stats(block).flags & (1 << bit) != 0
    }
}

impl WorldView<'_> {
    pub(super) fn ucontrol_within(
        &self,
        state: &ExecutorState,
        x: f64,
        y: f64,
        r: f64,
    ) -> Option<bool> {
        let id = state.bound_unit?;
        let (ux, uy, was_logic) = self
            .world
            .enemies
            .get(&id)
            .map(|u| (u.x, u.y, matches!(u.authority, UnitAuthority::Logic { .. })))?;
        if was_logic {
            self.refresh_logic_control(state);
        }
        Some(within(
            ux,
            uy,
            x as f32 * 8.0,
            y as f32 * 8.0,
            r as f32 * 8.0,
        ))
    }

    fn block_at(&self, pos: i32) -> (i16, Option<i32>) {
        if let Some(tile) = dynamic_at(self.world, pos) {
            return (
                tile.block,
                content::block_stats(tile.block)
                    .has_building
                    .then_some(tile.position),
            );
        }
        let block = base_block(self.world, pos);
        (
            block,
            content::block_stats(block)
                .has_building
                .then(|| base_origin(self.world, pos)),
        )
    }

    pub(super) fn tile_layer(&self, x: i32, y: i32, layer: TileLayer) -> LObject {
        if !(0..self.world.width).contains(&x) || !(0..self.world.height).contains(&y) {
            return LObject::Null;
        }
        let pos = (x << 16) | y;
        match layer {
            TileLayer::Floor => LObject::Block(floor_at_tile(self.world, x, y)),
            TileLayer::Ore => LObject::Block(overlay_at_tile(self.world, x, y)),
            TileLayer::Block => LObject::Block(self.block_at(pos).0),
            TileLayer::Building => self
                .block_at(pos)
                .1
                .map_or(LObject::Null, LObject::Building),
        }
    }

    pub(super) fn ucontrol_getblock(
        &self,
        state: &ExecutorState,
        x: f64,
        y: f64,
    ) -> (LObject, LObject, LObject) {
        let none = (LObject::Null, LObject::Null, LObject::Null);
        let (wx, wy) = (x as f32 * 8.0, y as f32 * 8.0);
        let (x, y) = (world_to_tile(wx), world_to_tile(wy));
        if !(0..self.world.width).contains(&x) || !(0..self.world.height).contains(&y) {
            return none;
        }
        let in_range = state
            .bound_unit
            .and_then(|id| self.world.enemies.get(&id))
            .is_some_and(|unit| {
                unit_stats(unit.unit_type).is_some_and(|stats| {
                    within(
                        unit.x,
                        unit.y,
                        wx,
                        wy,
                        stats.max_range.max(stats.build_range),
                    )
                })
            });
        if !in_range {
            return none;
        }
        let (block, building) = self.block_at((x << 16) | y);
        let ore = overlay_at_tile(self.world, x, y);
        let ground = if ore == 0 {
            floor_at_tile(self.world, x, y)
        } else {
            ore
        };
        (
            LObject::Block(block),
            building.map_or(LObject::Null, LObject::Building),
            LObject::Block(ground),
        )
    }

    /// Use the bound unit's own team, location and reusable instruction
    /// result. Failed searches leave the caller's coordinate variables alone.
    pub(crate) fn ulocate_find(
        &self,
        state: &ExecutorState,
        spec: &UlocSpec,
        enemy: bool,
        ore: Option<i16>,
    ) -> Option<(LObject, f64, f64)> {
        let id = state.bound_unit?;
        let key = (state.instance_id, state.counter);
        let controls = &self.world.game_state.extras.logic_controls;
        let cached = controls.get(&id).and_then(|c| c.locates.get(&key).copied());
        let result = if let Some(cached) = cached {
            cached
        } else {
            let result = self.locate_now(id, spec, enemy, ore);
            controls.entry(id).or_default().locates.insert(key, result);
            result
        }?;
        Some((
            result.building.map_or(LObject::Null, LObject::Building),
            f64::from(result.x),
            f64::from(result.y),
        ))
    }

    fn locate_now(
        &self,
        id: i32,
        spec: &UlocSpec,
        enemy: bool,
        ore: Option<i16>,
    ) -> Option<LocatedTarget> {
        let (ux, uy, team, kind) = self
            .world
            .enemies
            .get(&id)
            .map(|u| (u.x, u.y, u.team, u.unit_type))?;
        let range = unit_stats(kind)?.max_range.max(220.0);
        let distance = |x: f32, y: f32| (ux - x) * (ux - x) + (uy - y) * (uy - y);
        let processor_team = self.processor_team();
        let world = self.world;
        if matches!(spec.kind, UlocKind::Ore | UlocKind::Spawn) {
            let pos =
                if spec.kind == UlocKind::Ore {
                    ore_index(world).closest(ux, uy, ore?, false)?
                } else {
                    let (x, y) = world.enemy_spawns.read().iter().copied().min_by(
                        |&(ax, ay), &(bx, by)| {
                            distance(f32::from(ax) * 8.0, f32::from(ay) * 8.0)
                                .total_cmp(&distance(f32::from(bx) * 8.0, f32::from(by) * 8.0))
                        },
                    )?;
                    (i32::from(x) << 16) | i32::from(y)
                };
            let (block, building) = self.block_at(pos);
            let building = building.filter(|&origin| {
                let (x, y) = building_center(origin, block);
                within(ux, uy, x, y, range)
                    || crate::network::buildings::construction::effective_building_team(
                        world, origin,
                    ) == processor_team
            });
            return Some(LocatedTarget {
                x: (pos >> 16) as f32,
                y: pos as i16 as f32,
                building,
            });
        }
        let group = if spec.kind == UlocKind::Core {
            UlocGroup::Core
        } else {
            spec.group
        };
        let include_derelict = world.wave_rules.read().core_capture;
        let mut best: Option<(f32, i32, LocatedTarget)> = None;
        let mut consider = |position: i32, block: i16, owner: u8, health: f32| {
            if block <= 0 || !content::block_stats(block).has_building || health <= 0.0 {
                return;
            }
            if spec.kind == UlocKind::Damaged {
                if owner != team || health >= content::block_health(block) {
                    return;
                }
            } else if (owner != team) != enemy
                || (enemy && owner == 0 && !include_derelict)
                || !group.matches(block)
            {
                return;
            }
            let (x, y) = building_center(position, block);
            let d = distance(x, y);
            if best.as_ref().is_some_and(|(distance, pos, _)| {
                d > *distance || (d == *distance && position >= *pos)
            }) {
                return;
            }
            let building =
                (owner == processor_team || within(ux, uy, x, y, range)).then_some(position);
            best = Some((
                d,
                position,
                LocatedTarget {
                    x: x / 8.0,
                    y: y / 8.0,
                    building,
                },
            ));
        };
        for tile in world.tiles.iter() {
            consider(
                tile.position,
                tile.block,
                tile.team,
                dynamic_tile_health(&tile),
            );
        }
        for base in world.base_buildings.iter() {
            if !world.tiles.contains_key(&base.position) {
                consider(base.position, base.block, base.team, base.health);
            }
        }
        best.map(|(_, _, target)| target)
    }
}
