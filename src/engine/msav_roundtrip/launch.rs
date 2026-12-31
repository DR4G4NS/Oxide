//! Class 15 is part of both MSAV and the initial NetworkIO entity stream.
//! The smoke timer is transient. The item IDs refer to the save's header.
use super::{DynamicWorld, EntityContent};
use crate::{
    network::codec::{Reads, Writes},
    state::{campaign::ITEMS, launch::Flight},
};
use std::io::{Cursor, Error, ErrorKind, Result};

pub(super) const CLASS: u8 = 15;

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid launch payload")
}

pub(crate) fn write_chunk(out: &mut Vec<u8>, flight: &Flight) -> Result<()> {
    if !flight.valid() {
        return Err(invalid());
    }
    let mut body = Vec::with_capacity(28 + flight.cargo.len() * 6);
    body.write_b(CLASS)?;
    body.write_i(flight.id)?;
    body.write_s(0)?;
    body.write_f(flight.lifetime)?;
    body.write_i(flight.cargo.len() as i32)?;
    for &(item, n) in &flight.cargo {
        body.write_s(item)?;
        body.write_i(n)?;
    }
    body.write_b(flight.team)?;
    body.write_f(flight.elapsed)?;
    body.write_f(flight.at.0)?;
    body.write_f(flight.at.1)?;
    out.write_i(body.len() as i32)?;
    out.extend_from_slice(&body);
    Ok(())
}

fn decode(id: i32, bytes: &[u8], ids: &EntityContent) -> Result<Flight> {
    let mut input = Cursor::new(bytes);
    if input.read_s()? != 0 {
        return Err(invalid());
    }
    let lifetime = input.read_f()?;
    let count = input.read_i()?;
    if !(0..=ITEMS as i32).contains(&count) {
        return Err(invalid());
    }
    let mut cargo = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let item = ids.item(input.read_s()?)?;
        cargo.push((item, input.read_i()?));
    }
    let flight = Flight {
        id,
        lifetime,
        cargo,
        team: input.read_b()?,
        elapsed: input.read_f()?,
        at: (input.read_f()?, input.read_f()?),
        smoke_at: 0.,
    };
    if input.position() != bytes.len() as u64 || !flight.valid() {
        return Err(invalid());
    }
    Ok(flight)
}

pub(super) fn restore_entity(
    w: &DynamicWorld,
    id: i32,
    bytes: &[u8],
    ids: &EntityContent,
) -> Result<()> {
    let flight = decode(id, bytes, ids)?;
    crate::network::simulation::campaign::add_launch(w, flight);
    Ok(())
}

#[test]
fn launch_chunks_reject_short_bodies_ambiguous_stacks_and_invalid_timers() {
    let pod = Flight {
        id: 1456,
        lifetime: 120.,
        cargo: vec![(0, 31), (1, 68)],
        team: 1,
        elapsed: 66.75,
        at: (46., 924.),
        smoke_at: 0.,
    };
    let mut chunk = vec![];
    write_chunk(&mut chunk, &pod).unwrap();
    let body = &chunk[9..];
    let read = |raw: &[u8]| decode(pod.id, raw, &EntityContent::default());
    assert_eq!(read(body).unwrap(), pod);
    for n in 0..body.len() {
        assert!(read(&body[..n]).is_err());
    }
    for (offset, invalid) in [
        (0, &1i16.to_be_bytes()[..]),
        (2, &f32::NAN.to_be_bytes()[..]),
        (6, &i32::MAX.to_be_bytes()[..]),
        (10, &22i16.to_be_bytes()[..]),
        (12, &(-1i32).to_be_bytes()[..]),
        (16, &0i16.to_be_bytes()[..]),
        (23, &120f32.to_be_bytes()[..]),
        (27, &f32::INFINITY.to_be_bytes()[..]),
    ] {
        let mut raw = body.to_vec();
        raw[offset..offset + invalid.len()].copy_from_slice(invalid);
        assert!(read(&raw).is_err(), "offset {offset}");
    }
    assert!(!Flight::valid_group(&[pod.clone(), pod]));
}
