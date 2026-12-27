use super::super::{read_unit_write, write_unit_entity_body};
use crate::{game::unit_types::UNIT_STATS, network::codec::Writes};
use std::{
    collections::BTreeSet,
    io::{Cursor, Result},
};

/// Synthetic old records. Nonzero retired fields and distinct neighboring
/// values make a one-field offset error observable in the JAR as well.
fn record(kind: i16, class: u8, rev: i16, current: i16) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    b.write_s(rev)?;
    if rev >= current - 2 {
        b.write_b(0)?; // no saved ability data
    }
    if rev < current {
        b.write_f(23.75)?;
    }
    if rev < current - 3 {
        b.write_f(4.25)?;
    }
    if matches!(class, 4 | 17 | 19 | 32) {
        b.write_f(51.125)?;
    }
    if matches!(class, 36 | 49) {
        b.write_i(-1)?;
    }
    b.write_b(2)?; // default controller
    if rev == 0 && matches!(class, 2 | 3 | 4 | 5 | 16 | 17 | 18 | 20 | 21 | 23 | 24) {
        b.write_bool(true)?;
    }
    b.write_f(0.75)?;
    if rev >= 2 || current < 7 || (class == 26 && rev == 1) {
        b.write_d(1048.125)?;
    }
    b.write_f(0.625)?;
    b.write_bool(false)?;
    if class == 39 {
        b.write_f(102.)?;
    }
    if !((current == 9 || matches!(class, 21 | 23)) && rev < 3 || (class == 26 && rev < 2)) {
        b.write_i(-1)?;
    }
    b.write_b(0)?; // mounts
    if matches!(class, 5 | 23 | 26 | 36) {
        b.write_i(0)?;
    }
    if !((current == 9 && rev < 4) || (class == 16 && rev < 3)) {
        b.write_i(0)?;
    }
    b.write_f(31.125)?;
    b.write_f(12.5)?;
    b.write_bool(false)?;
    b.write_s(1)?;
    b.write_i(1)?;
    b.write_i(0)?; // statuses
    b.write_b(2)?;
    if class == 39 {
        b.write_f(14.)?;
    }
    b.write_s(kind)?;
    if rev >= current - 4 {
        b.write_bool(false)?;
    }
    if rev >= current - 3 {
        b.write_f(0.125)?;
        b.write_f(-0.25)?;
    }
    b.write_f(96.25)?;
    b.write_f(85.75)?;
    Ok(b)
}

#[test]
fn every_registered_unit_loads_all_its_historical_entity_bodies() -> Result<()> {
    let mut output = Vec::new();
    let mut count = 0;
    let mut classes = BTreeSet::new();
    for (kind, spec) in UNIT_STATS.iter().enumerate() {
        let kind = kind as i16;
        let class = spec.entity_class;
        classes.insert(class);
        let current = crate::network::units::controller::unit_save_revision(class);
        for rev in 0..=current {
            let raw = record(kind, class, rev, current)?;
            let mut input = Cursor::new(raw.as_slice());
            let unit = read_unit_write(&mut input, class)
                .unwrap_or_else(|error| panic!("type {kind} class {class} rev {rev}: {error}"));
            assert_eq!(input.position() as usize, raw.len());
            assert_eq!((unit.unit_type, unit.team), (kind, 2));
            assert_eq!(
                (unit.x, unit.y, unit.health, unit.rotation),
                (96.25, 85.75, 0.625, 31.125)
            );
            assert!(read_unit_write(&mut Cursor::new(&raw[..raw.len() - 1]), class).is_err());
            let native = write_unit_entity_body(&unit, class, None)?;
            output.write_b(class)?;
            output.write_s(kind)?;
            output.write_s(rev)?;
            for body in [raw, native] {
                output.write_i(body.len() as i32)?;
                output.extend_from_slice(&body);
            }
            count += 1;
        }
    }
    assert_eq!((UNIT_STATS.len(), classes.len(), count), (70, 25, 532));
    if let Some(dir) = std::env::var_os("OXIDE_HISTORY_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("unit-history.bin"), output)?;
    }
    Ok(())
}
