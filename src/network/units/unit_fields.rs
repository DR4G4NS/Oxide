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
            .tether
            .as_ref()
            .filter(|_| unit.unit_type == 62)
            .map_or(0, |b| b.last_item);
        (last, 0)
    })
}

pub(crate) fn unit_stack(unit: &EnemyUnit) -> Option<(i16, i32)> {
    let stack = unit.items.iter().copied().find(|&(_, count)| count > 0)?;
    let (item, amount) = super::controller::valid_item_stack(stack.0, stack.1);
    (amount > 0).then_some((item, amount))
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
