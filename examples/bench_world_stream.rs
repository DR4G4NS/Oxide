//! Time the server's shared projection before per-player assembly and I/O.
use oxide::{
    engine::world_stream::{embedded_template, inspect_map, replace_map_from_msav},
    network::listener::{fresh_world_from_template, network_template_with_plans},
    state::game_state::GameState,
};
use sha2::{Digest, Sha256};
use std::{fmt::Write, io, num::NonZeroU32, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .unwrap_or_else(|| "third_party/mindustry-maps/archipelago.msav".into());
    let count = args
        .next()
        .unwrap_or_else(|| "64".into())
        .parse::<NonZeroU32>()?
        .get();
    if args.next().is_some() {
        return Err("usage: bench_world_stream [map.msav [count]]".into());
    }
    let raw = std::fs::read(&path)?;
    let base = replace_map_from_msav(embedded_template(), &raw)?;
    let world = fresh_world_from_template(&GameState::new(), base, "bench".into(), PathBuf::new())?;
    let expected = network_template_with_plans(&world)?;
    let map = inspect_map(&expected)?;
    let start = Instant::now();
    for i in 1..=count {
        let stream = network_template_with_plans(&world)?;
        if stream.as_slice() != expected.as_slice() {
            return Err(
                io::Error::other(format!("projection {i} changed in a stationary world")).into(),
            );
        }
    }
    let ms = start.elapsed().as_secs_f64() * 1000. / f64::from(count);
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(expected.as_slice()) {
        write!(&mut hash, "{byte:02x}")?;
    }
    println!(
        "map={path} size={}x{} count={count} ms_per_stream={ms:.4} bytes={} sha256={hash}",
        map.width,
        map.height,
        expected.len(),
    );
    Ok(())
}
