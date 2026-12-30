//! MLog senses tiles, seconds, and typed objects. The simulation stores
//! distances in world units (eight per tile) and velocities per tick.

mod buildings;
use super::executor::{LObject, LVar};
use super::ops::{LAccess, LookupKind};
use super::view::{SensorValue, WorldView};
use crate::game::{content, unit_types::unit_stats};
use crate::network::{
    buildings::{
        construction::dynamic_at, payload::processing_payload, snapshot::dynamic_tile_health,
    },
    core_inventory, economy,
    units::{self, StatusContainer},
    world::{CarriedPayload, DynamicTile, EnemyUnit, UnitAuthority},
};

const NULL: SensorValue = SensorValue::Obj(LObject::Null);
fn num(value: impl Into<f64>) -> SensorValue {
    SensorValue::Num(value.into())
}

fn viewport(field: LAccess, session: Option<&crate::network::world::SessionPlayer>) -> SensorValue {
    let index = match field {
        LAccess::CameraX => 0,
        LAccess::CameraY => 1,
        LAccess::CameraWidth => 2,
        LAccess::CameraHeight => 3,
        _ => return NULL,
    };
    num(session.map_or(0., |p| p.viewport[index] / 8.))
}

fn absent(sensor: LAccess) -> SensorValue {
    if sensor == LAccess::Dead {
        num(1)
    } else {
        NULL
    }
}

fn payload_type(payload: &CarriedPayload) -> LObject {
    match payload {
        CarriedPayload::Unit(unit) => LObject::UnitType(unit.unit_type),
        CarriedPayload::Build(build) => LObject::Block(build.tile.block),
    }
}

/// Sensor validity and radar membership are separate. A wreck is still
/// indexed until impact. A native load can clear its transient death flag
/// while leaving a non-positive health value intact.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum BodyState {
    Standard,
    Core,
    Falling { active: bool },
}

impl WorldView<'_> {
    pub(super) fn with_body<T>(
        &self,
        id: i32,
        read: impl FnOnce(&EnemyUnit, BodyState) -> T,
    ) -> Option<T> {
        if let Some(u) = self.world.enemies.get(&id) {
            return Some(read(&u, BodyState::Standard));
        }
        if let Some(body) = crate::network::combat::avatar::body(self.world, id) {
            return Some(read(&body, BodyState::Core));
        }
        // The reader may consult other units or the weapon simulator.
        // Never retain the destruction lock during those queries.
        let (body, active) = self
            .world
            .game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .find(|w| w.unit.id == id)
            .map(|w| (w.snapshot(), w.controller_active))?;
        Some(read(&body, BodyState::Falling { active }))
    }

    pub fn unit_sensor(&self, id: i32, item: LAccess) -> SensorValue {
        self.with_body(id, |unit, body| self.read_unit(unit, body, item))
            .unwrap_or_else(|| absent(item))
    }

    fn read_unit(&self, unit: &EnemyUnit, body: BodyState, item: LAccess) -> SensorValue {
        use LAccess::*;
        let id = unit.id;
        let Some(stats) = unit_stats(unit.unit_type) else {
            return NULL;
        };
        // An unlinked BlockUnit has no backing building and is never added.
        let valid = stats.entity_class != 2
            && match body {
                BodyState::Falling { active } => active,
                _ => unit.health > 0.0,
            };
        match item {
            X => num(unit.x / 8.0),
            Y => num(unit.y / 8.0),
            Health => num(unit.health),
            MaxHealth => num(stats.health),
            Team => num(unit.team),
            Color => num(super::control::team_color(unit.team)),
            Dead => num(!valid),
            Range => num(stats.max_range / 8.0),
            Size => num(content::unit_movement(unit.unit_type).hit_size / 8.0),
            TotalItems => num(unit.items.first().map_or(0, |&(_, amount)| amount)),
            ItemCapacity => num(stats.item_capacity),
            Flag => num(unit.flag),
            Shield => num(unit.shield),
            Armor => num(unit
                .status_aggregate()
                .armor_override
                .unwrap_or(stats.armor)),
            Rotation => num(unit.rotation),
            Flying => num(unit.elevation >= 0.09),
            Boosting => num(stats.can_boost && unit.elevation >= 0.09),
            Speed => num(stats.speed * 60.0 / 8.0 * unit.status_aggregate().speed),
            Type => SensorValue::Obj(LObject::UnitType(unit.unit_type)),
            VelocityX => num(unit.velocity_x * 60.0 / 8.0),
            VelocityY => num(unit.velocity_y * 60.0 / 8.0),
            CameraX | CameraY | CameraWidth | CameraHeight | ShootX | ShootY | Shooting | Name
            | Mining | MineX | MineY | SelectedBlock | SelectedRotation => {
                let player = if body == BodyState::Core {
                    self.world.player_sessions.get(&id).map(|s| s.clone())
                } else if matches!(unit.authority, UnitAuthority::Player { .. }) {
                    units::controlling_session_for_unit(self.world, id)
                } else {
                    None
                };
                match item {
                    CameraX | CameraY | CameraWidth | CameraHeight => {
                        viewport(item, player.as_ref())
                    }
                    SelectedRotation => num(player.map_or(0, |p| p.selection.rotation)),
                    SelectedBlock => player
                        .and_then(|p| p.selection.block)
                        .map_or(NULL, |id| SensorValue::Obj(LObject::Block(id))),
                    Name => player.map_or(NULL, |p| SensorValue::Obj(LObject::Str(p.name))),
                    Shooting => num(crate::network::combat::aim::firing(
                        self.world,
                        unit,
                        player.as_ref(),
                    )),
                    ShootX | ShootY => {
                        let (x, y) =
                            crate::network::combat::aim::focus(self.world, id, player.as_ref());
                        num(if item == ShootX { x } else { y } / 8.)
                    }
                    _ => {
                        let mine =
                            units::mining::active_mine_tile(self.world, unit, player.as_ref())
                                .filter(|_| {
                                    crate::network::buildings::plans::active_build_target(
                                        self.world, unit,
                                    )
                                    .is_none()
                                });
                        match item {
                            MineX => num(mine.map_or(-1, |p| p >> 16)),
                            MineY => num(mine.map_or(-1, |p| p as i16)),
                            _ => num(mine.is_some()),
                        }
                    }
                }
            }
            BuildX | BuildY | Building | Breaking => {
                // A paused queue is still visible until cleared or completed.
                let plan = if body != BodyState::Core {
                    unit.build_plans.first().map(|p| (p.position, p.breaking))
                } else {
                    self.world
                        .strategy
                        .player_plans
                        .get(&id)
                        .filter(|q| {
                            q.body == id.into()
                                && q.team == unit.team
                                && unit.authority
                                    == UnitAuthority::Player {
                                        player_id: q.player,
                                    }
                        })
                        .and_then(|q| q.plans.first().map(|p| (p.position, p.breaking)))
                };
                match item {
                    BuildX => num(plan.map_or(-1, |(pos, _)| pos >> 16)),
                    BuildY => num(plan.map_or(-1, |(pos, _)| pos as i16)),
                    _ => plan
                        .filter(|(_, breaking)| *breaking == (item == Breaking))
                        .and_then(|(pos, _)| self.sensed_building(pos))
                        .map_or(NULL, |tile| {
                            SensorValue::Obj(LObject::Building(tile.position))
                        }),
                }
            }
            Controlled if !valid => num(0),
            Controlled => num(match unit.authority {
                UnitAuthority::Logic { .. } => 1,
                UnitAuthority::Player { .. } => 2,
                UnitAuthority::Command if units::unit_has_active_rts_command(self.world, id) => 3,
                _ => 0,
            }),
            Controller if !valid => NULL,
            Controller => SensorValue::Obj(match unit.authority {
                UnitAuthority::Logic { processor_pos, .. } => LObject::Building(processor_pos),
                _ => LObject::Unit(id),
            }),
            PayloadCount => num(unit.payloads.len() as f64),
            TotalPayload => num(economy::payload_used(unit) / 64.0),
            PayloadCapacity => num(stats.type_payload_capacity / 64.0),
            PayloadType => unit
                .payloads
                .last()
                .map_or(NULL, |p| SensorValue::Obj(payload_type(p))),
            FirstItem => unit
                .items
                .first()
                .filter(|(_, n)| *n > 0)
                .map_or(NULL, |&(item, _)| SensorValue::Obj(LObject::Item(item))),
            _ => NULL,
        }
    }

    pub(super) fn sensed_building(&self, pos: i32) -> Option<DynamicTile> {
        if let Some(tile) = dynamic_at(self.world, pos) {
            return (tile.block > 0).then_some(tile);
        }
        let base = self.world.base_buildings.get(&pos)?;
        Some(DynamicTile {
            position: base.position,
            block: base.block,
            team: base.team,
            health: base.health,
            inventory: base.inventory.clone(),
            occupied: base.occupied.clone(),
            ..Default::default()
        })
    }

    pub(super) fn shared_storage(&self, tile: &DynamicTile) -> bool {
        core_inventory::core_block_capacity(tile.block) > 0
            || economy::storage_linked_to_core(self.world, tile)
    }

    pub(super) fn held_items(&self, tile: &DynamicTile) -> Vec<(i16, i32)> {
        if self.shared_storage(tile) {
            economy::inventory::items_for_owner(&self.world.game_state, tile.team)
                .into_iter()
                .enumerate()
                .filter(|(_, n)| *n > 0)
                .map(|(i, n)| (i as i16, n))
                .collect()
        } else if !tile.inventory.is_empty() {
            tile.inventory.clone()
        } else if !tile.conveyor_items.is_empty() {
            tile.conveyor_items
                .iter()
                .map(|&(item, _)| (item, 1))
                .collect()
        // ItemTurret.totalAmmo is separate from the empty ItemModule.
        // The magazine mirrors its top entry in stored_item for old saves.
        } else if tile.stored_amount > 0
            && tile.stored_item >= 0
            && !crate::game::turrets::turret(tile.block).is_some_and(|t| t.item_turret())
        {
            vec![(tile.stored_item, tile.stored_amount)]
        } else {
            vec![]
        }
    }

    pub fn content_sensor(&self, target: &LObject, content: &LObject) -> SensorValue {
        match *target {
            LObject::Bullet(_) => num(0.),
            LObject::Unit(id) => self
                .with_body(id, |unit, _| match content {
                    LObject::Status(id) => {
                        let ticks = if unit.statuses.is_empty() && unit.status_effect == *id {
                            unit.status_duration
                        } else {
                            unit.statuses
                                .iter()
                                .find(|s| s.effect == *id)
                                .map_or(0., |s| s.time)
                        };
                        num(ticks / 60.)
                    }
                    LObject::Item(id) => {
                        let (kind, amount) = crate::network::units::unit_fields::stack_record(unit);
                        if kind == *id {
                            num(amount)
                        } else {
                            NULL
                        }
                    }
                    LObject::Block(_) | LObject::UnitType(_) => num(unit
                        .payloads
                        .iter()
                        .filter(|p| payload_type(p) == *content)
                        .count()
                        as f64),
                    _ => NULL,
                })
                .unwrap_or(NULL),
            LObject::Building(pos) => {
                let Some(tile) = self.sensed_building(pos) else {
                    return NULL;
                };
                let stats = content::block_stats(tile.block);
                if let Some(p) = tile.payload.as_deref() {
                    let matches = payload_type(p) == *content;
                    if processing_payload(&tile) {
                        return num(matches);
                    }
                    if matches {
                        return num(1);
                    }
                }
                match content {
                    LObject::Block(id) | LObject::UnitType(id)
                        if matches!(tile.block, 393..=395) =>
                    {
                        let kind = if matches!(content, LObject::Block(_)) {
                            1
                        } else {
                            6
                        };
                        num(tile
                            .payload_inventory
                            .iter()
                            .filter(|(part, _)| {
                                part == id
                                    && crate::network::buildings::unit_block::stack_type(*part)
                                        == kind
                            })
                            .map(|&(_, n)| n)
                            .sum::<i32>())
                    }
                    LObject::Item(id) if stats.has_items || self.shared_storage(&tile) => num(self
                        .held_items(&tile)
                        .iter()
                        .filter(|(item, _)| item == id)
                        .map(|&(_, n)| n)
                        .sum::<i32>()),
                    LObject::Liquid(id) if stats.has_liquids => {
                        num(economy::stored_liquid_amount(&tile, *id))
                    }
                    LObject::UnitType(id)
                        if core_inventory::core_block_capacity(tile.block) > 0 =>
                    {
                        num(self
                            .world
                            .enemies
                            .iter()
                            .filter(|unit| {
                                unit.unit_type == *id && unit.team == tile.team && unit.health > 0.0
                            })
                            .count() as f64)
                    }
                    _ => NULL,
                }
            }
            LObject::Block(block) => {
                let LObject::Item(id) = *content else {
                    return NULL;
                };
                if self
                    .world
                    .game_state
                    .infinite_resources
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    return num(0);
                }
                let multiplier = self.world.wave_rules.read().build_cost_multiplier;
                let amount = content::block_requirements(block)
                    .iter()
                    .find(|(item, _)| *item == id as usize)
                    .map_or(0, |&(_, n)| n);
                num((amount as f32 * multiplier).round())
            }
            _ => NULL,
        }
    }

    pub fn sensor(&self, target: &LVar, item: LAccess) -> SensorValue {
        use LAccess::*;
        match item {
            Time | Tick | Second | Minute => {
                let ticks = self.world.game_state.simulation_time.tick();
                return num(match item {
                    Time => ticks / 60.0 * 1000.0,
                    Second => ticks / 60.0,
                    Minute => ticks / 60.0 / 60.0,
                    _ => ticks,
                });
            }
            WaveNumber => {
                return num(self
                    .world
                    .game_state
                    .wave
                    .load(std::sync::atomic::Ordering::Relaxed))
            }
            This => return SensorValue::Obj(LObject::Building(self.processor_pos)),
            _ => {}
        }
        match &target.objval {
            LObject::Bullet(id) => self.bullet_sensor(*id, item),
            LObject::Unit(id) => self.unit_sensor(*id, item),
            LObject::Building(pos) => self
                .sensed_building(*pos)
                .map_or_else(|| absent(item), |tile| self.building_sensor(&tile, item)),
            LObject::Str(text) if matches!(item, Size | BufferSize) => {
                num(text.encode_utf16().count() as f64)
            }
            LObject::Null => absent(item),
            target => Self::type_sensor(target, item),
        }
    }

    fn type_sensor(target: &LObject, item: LAccess) -> SensorValue {
        use LAccess::*;
        if let LObject::Status(id) = *target {
            return match item {
                Name => crate::game::status::status_name(id)
                    .map_or(NULL, |s| SensorValue::Obj(LObject::Str(s.to_owned()))),
                Id => num(id),
                _ => NULL,
            };
        }
        let (kind, id) = match *target {
            LObject::Item(id) => (LookupKind::Item, id),
            LObject::Liquid(id) => (LookupKind::Liquid, id),
            LObject::Block(id) => (LookupKind::Block, id),
            LObject::UnitType(id) => (LookupKind::Unit, id),
            LObject::Team(id) => (LookupKind::Team, i16::from(id)),
            _ => return NULL,
        };
        match item {
            Id => return num(kind.logic_id(id)),
            Color => return super::control::color(kind, id).map_or(NULL, num),
            Name => {
                let name =
                    super::executor::printi_to_string(&LVar::new_obj("", target.clone()), None);
                return SensorValue::Obj(LObject::Str(name));
            }
            _ => {}
        }
        match kind {
            LookupKind::Unit => {
                let Some(stats) = unit_stats(id) else {
                    return NULL;
                };
                match item {
                    Health | MaxHealth => num(stats.health),
                    Armor => num(stats.armor),
                    Size => num(content::unit_movement(id).hit_size / 8.0),
                    Range => num(stats.max_range / 8.0),
                    Flying => num(content::unit_movement(id).flying),
                    Speed => num(stats.speed * 60.0 / 8.0),
                    ItemCapacity => num(stats.item_capacity),
                    PayloadCapacity => num(stats.payload_capacity / 64.0),
                    _ => NULL,
                }
            }
            LookupKind::Block => {
                let stats = content::block_stats(id);
                match item {
                    Health | MaxHealth => num(content::block_health(id)),
                    Armor => num(content::block_armor(id)),
                    Size => num(content::block_size(id)),
                    Solid => num(content::block_navigation(id).solid),
                    ItemCapacity => num(stats.item_capacity),
                    MemoryCapacity => economy::memory_capacity(id).map_or(NULL, |n| num(n as f64)),
                    LiquidCapacity => num(stats.liquid_capacity),
                    PowerCapacity => num(stats.power_capacity),
                    _ => NULL,
                }
            }
            _ => NULL,
        }
    }

    fn building_sensor(&self, tile: &DynamicTile, item: LAccess) -> SensorValue {
        use crate::{
            game::building::{FORCE, REGEN, SHOCKWAVE},
            network::combat::{force, shockwave},
        };
        use LAccess::*;
        let block = tile.block;
        let stats = content::block_stats(block);
        if let Some(value) = buildings::weapon(tile, item) {
            return value;
        }
        let size = content::block_size(block);
        let offset = if size % 2 == 0 { 0.5 } else { 0.0 };
        match item {
            Health => num(dynamic_tile_health(tile)),
            Team => num(tile.team),
            Block => num(block),
            Type => SensorValue::Obj(LObject::Block(block)),
            Enabled if matches!(block, 228 | 229 | 239) => num(tile.door_open),
            Enabled => num(tile.enabled),
            Config => SensorValue::Obj(self.sensed_config(tile)),
            Color if block == 420 => num(f64::from_bits(u64::from(tile.light_color as u32))),
            Color => num(super::control::team_color(tile.team)),
            Rotation => num(tile.rotation),
            Armor => num(content::block_armor(block)),
            Solid => num(content::building_check_solid(block, tile.door_open)),
            TotalItems => num(self
                .held_items(tile)
                .iter()
                .map(|&(_, n)| i64::from(n))
                .sum::<i64>() as f64),
            TotalLiquids if stats.output_liquid >= 0 => {
                num(economy::stored_liquid_amount(tile, stats.output_liquid))
            }
            TotalLiquids if stats.pump_liquid == -2 => num(economy::pump_floor_liquid(
                self.world, tile,
            )
            .map_or(0.0, |(liquid, _)| {
                economy::stored_liquid_amount(tile, liquid)
            })),
            TotalLiquids if stats.pump_liquid >= 0 => {
                num(economy::stored_liquid_amount(tile, stats.pump_liquid))
            }
            TotalLiquids => num(tile.liquid_amount),
            X => num(f64::from(tile.position >> 16) + offset),
            Y => num(f64::from(tile.position as i16) + offset),
            Size => num(size),
            Efficiency if crate::game::building::repair_station(block).is_some() => {
                num(economy::stations::efficiency(tile))
            }
            Efficiency if block == REGEN.block => num(economy::regen::sample(tile).0),
            Progress | Heat | Ammo | Shield if block == REGEN.block => NULL,
            Progress if block == SHOCKWAVE.block => {
                num(tile.production_progress / SHOCKWAVE.reload)
            }
            Heat if block == SHOCKWAVE.block => num(tile.transport_progress),
            Efficiency if block == SHOCKWAVE.block => num(shockwave::efficiency(tile)),
            Ammo | Shield if block == SHOCKWAVE.block => NULL,
            Range if block == SHOCKWAVE.block => num(0.),
            Range if block == FORCE.block => num(force::radius(tile) / 8.),
            Heat if block == FORCE.block => num(tile.production_progress),
            Shield if block == FORCE.block => num(force::remaining(tile)),
            Efficiency if block == FORCE.block => num(force::sample(tile, tile.power_stored).0),
            Progress | Ammo if block == FORCE.block => NULL,
            Range => num(stats.range / 8.0),
            PowerCapacity => num(stats.power_capacity),
            Dead => num(0),
            MaxHealth => num(content::block_health(block)),
            Progress if matches!(tile.block, 426 | 427) => {
                num(crate::network::buildings::landing::progress(tile))
            }
            Progress if matches!(block, 193 | 194) => {
                num(economy::separation::Separator::from_tile(tile).progress)
            }
            Efficiency if matches!(block, 193 | 194) => {
                num(economy::separation::Separator::from_tile(tile).efficiency)
            }
            Progress if economy::crafting::handles(block) => {
                num(economy::crafting::Craft::get(tile)
                    .map_or(tile.production_progress / stats.craft_time, |c| c.progress)
                    .clamp(0., 1.))
            }
            Efficiency if economy::crafting::handles(block) => {
                num(economy::crafting::Craft::get(tile).map_or(0., |c| c.efficiency))
            }
            Efficiency if economy::drilling::handles(block) => {
                num(economy::drilling::Cycle::get(tile).map_or(0., |c| c.efficiency))
            }
            Progress if matches!(block, 333..=336) => NULL,
            Progress if economy::drilling::floor(block) => {
                let tier = crate::game::environment::environment(block).tier;
                if economy::dominant_drill_ore(self.world, tile, tier).is_some() {
                    num(tile.production_progress)
                } else {
                    NULL
                }
            }
            Efficiency if economy::is_pump(block) => num(economy::pumps::sense(self.world, tile)),
            Efficiency if economy::generators::handles(block) => {
                num(economy::generators::Run::get(tile).map_or(0., |g| g.efficiency))
            }

            Heat if block == 316 || economy::heat::handles(block) => {
                num(economy::heat::sense(tile))
            }
            BuildX | BuildY if block == 252 => {
                let pos = crate::network::buildings::build_tower::plan_position(tile);
                if item == BuildX {
                    num(pos.map_or(-1, |p| p >> 16))
                } else {
                    num(pos.map_or(-1, |p| p as i16))
                }
            }
            Efficiency if block == 252 => num(crate::network::buildings::build_tower::sample(tile)),
            Progress if matches!(block, 393..=395) => {
                num(economy::assembly::progress(self.world, tile))
            }
            Building | Breaking if matches!(block, 5..=20) => buildings::constructing(tile, item),
            Progress => buildings::progress(tile),
            Efficiency if block == 209 && economy::disposal::dry(tile) => NULL,
            Efficiency => num(buildings::efficiency(tile)),
            FirstItem if economy::drill_parameters(block).is_some() => {
                economy::drill_parameters(block)
                    .and_then(|(tier, _, _)| economy::dominant_drill_ore(self.world, tile, tier))
                    .map_or(NULL, |(item, _, _)| SensorValue::Obj(LObject::Item(item)))
            }
            FirstItem if economy::is_plain_conveyor(block) && !tile.conveyor_items.is_empty() => {
                SensorValue::Obj(LObject::Item(tile.conveyor_items[0].0))
            }
            FirstItem => self
                .held_items(tile)
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|&(item, _)| item)
                .min()
                .map_or(NULL, |id| SensorValue::Obj(LObject::Item(id))),
            ItemCapacity => num(if self.shared_storage(tile) {
                core_inventory::capacity_for_owner(self.world, tile.team)
            } else {
                stats.items
            }),
            LiquidCapacity => num(stats.liquids),
            DisplayWidth | DisplayHeight if matches!(block, 437..=441) => {
                let (w, h) = crate::network::buildings::logic_io::display_size(self.world, tile);
                num(if item == DisplayWidth {
                    w as f64
                } else {
                    h as f64
                })
            }
            BufferSize if matches!(block, 430 | 442 | 445) => num(tile
                .message
                .as_deref()
                .unwrap_or_default()
                .encode_utf16()
                .count() as f64),
            BufferSize | Operations if matches!(block, 437..=439) => {
                buildings::display(self, tile, item)
            }
            MemoryCapacity => economy::memory_capacity(block).map_or(NULL, |n| num(n as f64)),
            PowerNetIn | PowerNetOut | PowerNetStored | PowerNetCapacity | TotalPower => {
                let reading = self
                    .world
                    .game_state
                    .extras
                    .power_meter
                    .read()
                    .values
                    .get(&(tile.position, tile.generation))
                    .copied();
                match item {
                    TotalPower if stats.buffered_power => num(tile.power_stored),
                    TotalPower if stats.unbuffered_consumer => {
                        num(reading.map_or(tile.power_stored, |r| r.status))
                    }
                    PowerNetIn => num(reading.unwrap_or_default().input),
                    PowerNetOut => num(reading.unwrap_or_default().output),
                    PowerNetStored => num(reading.unwrap_or_default().stored),
                    PowerNetCapacity => num(reading.unwrap_or_default().capacity),
                    _ => num(0.),
                }
            }
            CameraX | CameraY | CameraWidth | CameraHeight => viewport(
                item,
                units::controlling_session_for_building(self.world, tile.position).as_ref(),
            ),

            PayloadCount if processing_payload(tile) => num(0),
            PayloadType if processing_payload(tile) => NULL,
            PayloadCount => num(tile.payload_inventory.iter().map(|&(_, n)| n).sum::<i32>()
                + i32::from(tile.payload.is_some())),
            PayloadType => tile
                .payload
                .as_deref()
                .map_or(NULL, |p| SensorValue::Obj(payload_type(p))),
            MaxUnits if core_inventory::core_block_capacity(block) > 0 => {
                num(economy::team_unit_cap(self.world, tile.team))
            }
            Controlled => num(
                if units::controlling_session_for_building(self.world, tile.position).is_some() {
                    2
                } else {
                    0
                },
            ),
            Timescale => num(tile.modifiers.time_scale),
            _ => NULL,
        }
    }
}
