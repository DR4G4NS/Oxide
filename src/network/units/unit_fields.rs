//! Unit fields shared by the save and entity sync encoders.
use crate::game::status::{ActiveStatus, DynamicStatus, StationarySpeed, STATUS_DYNAMIC};
use crate::network::codec::{Reads, Writes};
use crate::network::world::EnemyUnit;
use std::io::{Error, ErrorKind, Result};

pub(crate) fn write_abilities(output: &mut Vec<u8>, unit: &EnemyUnit) -> Result<()> {
    let count =
        crate::game::unit_types::unit_stats(unit.unit_type).map_or(0, |stats| stats.abilities);
    output.write_b(count)?;
    for index in 0..count as usize {
        output.write_f(unit.ability_data.get(index).copied().unwrap_or_default())?;
    }
    Ok(())
}

/// UnitEntity carries one item stack. Its owner stays the same across
/// controller changes and when the unit becomes a payload.
/// Empty stacks retain their last item ID in both sync and native saves.
pub(crate) fn stack_record(unit: &EnemyUnit) -> (i16, i32) {
    unit_stack(unit).unwrap_or_else(|| {
        let last = unit
            .items
            .first()
            .filter(|(_, n)| *n == 0)
            .map(|&(id, _)| id)
            .or_else(|| {
                unit.tether
                    .as_ref()
                    .filter(|_| unit.unit_type == 62)
                    .map(|b| b.last_item)
            })
            .unwrap_or(0);
        super::controller::valid_item_stack(last, 0)
    })
}

pub(crate) fn unit_stack(unit: &EnemyUnit) -> Option<(i16, i32)> {
    let stack = unit.items.iter().copied().find(|&(_, count)| count > 0)?;
    let (item, amount) = super::controller::valid_item_stack(stack.0, stack.1);
    (amount > 0).then_some((item, amount))
}

impl EnemyUnit {
    /// Only one stack belongs to a unit. Empty copper is the default and
    /// requires no allocation. Old tether saves may also carry the type.
    pub(crate) fn set_stack(&mut self, item: i16, amount: i32) {
        let stack = super::controller::valid_item_stack(item, amount);
        self.items.clear();
        if stack != (0, 0) {
            self.items.push(stack);
        }
        if let Some(binding) = self.tether.as_mut().filter(|_| self.unit_type == 62) {
            binding.last_item = stack.0;
        }
    }

    pub(crate) fn clear_stack(&mut self) {
        self.set_stack(stack_record(self).0, 0);
    }
}

/// Zero and null are distinct MLog results, even for an empty stack.
#[cfg(test)]
pub(crate) fn record_item_sensors(
    data: &mut Vec<u8>,
    world: &crate::network::world::DynamicWorld,
    unit: &EnemyUnit,
) {
    use crate::logic::{LAccess, LObject, SensorValue, WorldView};
    let view = WorldView {
        world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    data.write_s(stack_record(unit).0).unwrap();
    let first = match view.unit_sensor(unit.id, LAccess::FirstItem) {
        SensorValue::Obj(LObject::Item(id)) => id,
        SensorValue::Obj(LObject::Null) => -1,
        other => panic!("unexpected first item {other:?}"),
    };
    data.write_s(first).unwrap();
    for item in 0..=1 {
        let result = match view.content_sensor(&LObject::Unit(unit.id), &LObject::Item(item)) {
            SensorValue::Num(n) => n as i32,
            SensorValue::Obj(LObject::Null) => -1,
            other => panic!("unexpected item sensor {other:?}"),
        };
        data.write_i(result).unwrap();
    }
}

/// Exercise a different empty stack on each chassis through a JSON
/// checkpoint, native write, immediate readback and a periodic record.
#[cfg(test)]
pub(crate) fn check_empty_stack(mut unit: EnemyUnit, entries: &mut Vec<u8>) {
    use crate::engine::save_io::{read_unit_write, write_unit_entity_body};
    let kind = unit.unit_type;
    let item = (kind + 1) % 22;
    unit.set_stack(item, 1);
    unit.clear_stack();
    let bytes = serde_json::to_vec(&unit).unwrap();
    let saved: EnemyUnit = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(stack_record(&saved), (item, 0));
    assert_eq!(unit_stack(&saved), None);
    let class = saved.entity_class;
    let body = write_unit_entity_body(&saved, class, None).unwrap();
    let mut sync = Vec::new();
    crate::network::wire::encode::write_unit_sync(&mut sync, None, &saved, 0., 0., None, None)
        .unwrap();
    let official = std::env::var_os("OXIDE_OFFICIAL_UNIT_BODIES").map(|dir| {
        std::fs::read(std::path::PathBuf::from(dir).join(format!("empty-{kind}.unit"))).unwrap()
    });
    for bytes in std::iter::once(&body).chain(official.as_ref()) {
        let mut input = std::io::Cursor::new(bytes.as_slice());
        let decoded = read_unit_write(&mut input, class).unwrap();
        assert_eq!(stack_record(&decoded), (item, 0), "kind {kind}");
        assert_eq!(input.position() as usize, bytes.len());
    }
    for bytes in [body, sync] {
        entries.write_i(bytes.len() as i32).unwrap();
        entries.extend_from_slice(&bytes);
    }
}

pub(crate) fn write_statuses(
    output: &mut Vec<u8>,
    statuses: &[ActiveStatus],
    legacy_effect: i16,
    legacy_time: f32,
) -> Result<()> {
    let fallback;
    let entries = if statuses.is_empty() && legacy_effect >= 0 {
        fallback = [ActiveStatus::simple(legacy_effect, legacy_time)];
        &fallback[..]
    } else {
        statuses
    };
    output.write_i(entries.len() as i32)?;
    for status in entries {
        output.write_s(status.effect)?;
        output.write_f(
            if status.effect == STATUS_DYNAMIC && status.time == f32::MAX {
                f32::INFINITY
            } else {
                status.time.max(0.)
            },
        )?;
        if status.effect != STATUS_DYNAMIC {
            continue;
        }
        // TypeIO.writeStatus omits default multipliers. A dynamic entry
        // always has a flag byte, even if no multiplier is set.
        let Some(data) = &status.dynamic else {
            output.write_b(0)?;
            continue;
        };
        let values = [
            data.damage,
            data.health,
            match data.stationary_speed {
                Some(StationarySpeed::Infinite) => f32::INFINITY,
                Some(StationarySpeed::Undefined) => f32::NAN,
                None => data.speed,
            },
            data.reload,
            data.build_speed,
            data.drag,
        ];
        let armor = data.armor_override.filter(|a| *a >= 0.0);
        let mut flags = u8::from(armor.is_some()) << 6;
        for (bit, value) in values.iter().enumerate() {
            flags |= u8::from(*value != 1.0) << bit;
        }
        output.write_b(flags)?;
        for value in values.into_iter().filter(|v| *v != 1.0).chain(armor) {
            output.write_f(value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn read_statuses(input: &mut impl Reads) -> Result<Vec<ActiveStatus>> {
    read_mapped_statuses(input, Ok)
}

pub(crate) fn read_mapped_statuses(
    input: &mut impl Reads,
    resolve: impl Fn(i16) -> Result<i16>,
) -> Result<Vec<ActiveStatus>> {
    let count = input.read_i()?;
    if !(0..=256).contains(&count) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid unit status count",
        ));
    }
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let effect = resolve(input.read_s()?)?;
        let time = input.read_f()?;
        if !crate::game::content::valid_content_id(5, effect) || time.is_nan() {
            return Err(Error::new(ErrorKind::InvalidData, "invalid unit status"));
        }
        let mut status = ActiveStatus::simple(effect, time);
        if effect == STATUS_DYNAMIC {
            if time == f32::INFINITY {
                status.time = f32::MAX;
            }
            let flags = input.read_b()?;
            if flags & 0x80 != 0 {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "unknown dynamic status field",
                ));
            }
            let mut stationary_speed = None;
            let mut value = |bit: u8| -> Result<f32> {
                if flags & (1 << bit) == 0 {
                    return Ok(1.0);
                }
                let value = input.read_f()?;
                // The save reader checks the unit type immediately after
                // the status list, when its content ID becomes available.
                if bit == 2 && (value == f32::INFINITY || value.to_bits() == f32::NAN.to_bits()) {
                    stationary_speed = Some(if value.is_nan() {
                        StationarySpeed::Undefined
                    } else {
                        StationarySpeed::Infinite
                    });
                    return Ok(1.);
                }
                if !value.is_finite() {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "invalid dynamic status value",
                    ));
                }
                Ok(value)
            };
            status.dynamic = Some(DynamicStatus {
                damage: value(0)?,
                health: value(1)?,
                speed: value(2)?,
                reload: value(3)?,
                build_speed: value(4)?,
                drag: value(5)?,
                armor_override: (flags & 64 != 0).then(|| value(6)).transpose()?,
                stationary_speed,
            });
        }
        entries.push(status);
    }
    Ok(entries)
}
