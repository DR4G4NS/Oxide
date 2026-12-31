//! Measure a native round trip in a stationary world. File I/O, the
//! comparison and the final verification are outside the timed intervals.
use oxide::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::{load_msav_world_for, save_msav_world},
};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    io,
    num::NonZeroU32,
    time::{Duration, Instant},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .unwrap_or_else(|| "third_party/mindustry-maps/archipelago.msav".into());
    let count = args
        .next()
        .unwrap_or_else(|| "32".into())
        .parse::<NonZeroU32>()?
        .get();
    if args.next().is_some() {
        return Err("usage: bench_msav [map.msav [count]]".into());
    }
    let source = std::fs::read(&path)?;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let initial = load_msav_world_for(&source, "bench", version)?;
        let native = save_msav_world(&initial)?;
        let warm = load_msav_world_for(&native, "bench", version)?;
        let expected = save_msav_world(&warm)?;
        let mut read = Duration::ZERO;
        let mut write = Duration::ZERO;
        for i in 0..count {
            let start = Instant::now();
            let world = load_msav_world_for(&native, "bench", version)?;
            read += start.elapsed();
            let start = Instant::now();
            let output = save_msav_world(&world)?;
            write += start.elapsed();
            if output != expected {
                return Err(
                    io::Error::other(format!("save {i} changed in a stationary world")).into(),
                );
            }
        }
        let restored = load_msav_world_for(&expected, "bench", version)?;
        if (restored.width(), restored.height()) != (initial.width(), initial.height()) {
            return Err("map dimensions changed".into());
        }
        let mean = |d: Duration| d.as_secs_f64() * 1000. / f64::from(count);
        let mut digest = String::with_capacity(64);
        for byte in Sha256::digest(&expected) {
            write!(&mut digest, "{byte:02x}")?;
        }
        println!(
            "map={path} build={} size={}x{} count={count} read_ms={:.4} write_ms={:.4} bytes={} sha256={digest}",
            version.name(), restored.width(), restored.height(), mean(read), mean(write), expected.len(),
        );
    }
    Ok(())
}
