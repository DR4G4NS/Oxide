use super::*;
use crate::network::codec::Writes;

#[test]
fn logic_globals_and_simulation_timers_share_fractional_steps_after_load() {
    let world = spawn_logic_world("logic-clock");
    let view = WorldView {
        world: &world,
        processor_pos: (1 << 16) | 1,
        out: &dashmap::DashMap::new(),
    };
    let source = "set k @tick\nset t @time\nset s @second\nset m @minute\nset wt @waveTime\nend";
    let mut executor = ExecutorState::new(compile(source).unwrap(), vec![]);
    let mut data = Vec::new();
    let mut count = 0;
    let state = &world.game_state;
    for start in [0.0, 938.371, 1_555_555.899, 18_000_000.2] {
        state
            .simulation_time
            .restore(crate::state::clock::ClockValue {
                tick: start,
                timers: start,
            });
        data.write_d(start).unwrap();
        let mut expected = start;
        let mut simulated = start;
        for nanos in [
            4_133_333u64,
            16_666_667,
            8_125_070,
            100_000_000,
            0,
            130_000_000,
            2_540_000_000,
            60_000_000_000,
            12_100_020,
        ]
        .into_iter()
        .cycle()
        .take(4096)
        {
            let seconds = nanos as f32 / 1e9;
            let dt = crate::network::simulation::simulation_delta_from_elapsed(nanos as f64 / 1e9);
            let wave_time = 3270.8 - count as f32 * 0.125;
            *state.wave_time.write() = wave_time;
            expected += f64::from(dt);
            simulated += f64::from(dt.min(4.));
            let step = state.simulation_time.advance(dt);
            executor.run_tick(Some(&view), 6);
            let current = *state.simulation_time.read();
            let raw = state.simulation_time.snapshot().timers;
            assert_eq!(current, simulated as f32);
            assert_eq!(raw, simulated);
            data.write_f(seconds).unwrap();
            data.write_f(step).unwrap();
            data.write_f(wave_time).unwrap();
            data.write_f(current).unwrap();
            data.write_d(raw).unwrap();
            for (name, value) in [
                ("k", expected),
                ("t", expected / 60.0 * 1000.),
                ("s", expected / 60.0),
                ("m", expected / 60.0 / 60.0),
                ("wt", f64::from(wave_time / 60.)),
            ] {
                let measured = var_num(&executor, name);
                assert_eq!(measured, value, "{name} on frame {count}");
                data.write_d(measured).unwrap();
            }
            count += 1;
        }
    }
    assert_eq!(count, 16384);
    if let Some(dir) = std::env::var_os("OXIDE_TIME_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("clock.bin"), data).unwrap();
    }
}

#[test]
fn processors_share_the_logic_random_stream_sent_in_state_snapshots() {
    use crate::network::wire::encode::encode_state_snapshot_for;
    use std::sync::atomic::Ordering;
    let world = spawn_logic_world("logic-random");
    let state = &world.game_state;
    let mut data = Vec::new();
    let mut programs = [3.125, -7.75, 0., 65536.].map(|n| {
        let program = compile(&format!("op rand value {n} 0")).unwrap();
        ExecutorState::new(program, vec![])
    });
    for (a, b) in [(1i64, -1i64), (i64::MIN, 918_610_435)] {
        state.extras.restore_logic_random((a, b));
        let mut expected = crate::engine::arc_rand::ArcRand::from_state(a as u64, b as u64);
        data.write_l(a).unwrap();
        data.write_l(b).unwrap();
        for i in 0..2048 {
            let index = (i * 3) % 4;
            let scale = [3.125, -7.75, 0., 65536.][index];
            let view = WorldView {
                world: &world,
                processor_pos: (1 << 16) | (i % 2 + 1) as i32,
                out: &crate::network::outbound::NOOP,
            };
            let program = &mut programs[index];
            program.run_tick(Some(&view), 1);
            let actual = var_num(program, "value");
            assert_eq!(actual, expected.next_double() * scale);
            data.write_d(scale).unwrap();
            data.write_d(actual).unwrap();
            if i % 64 == 63 {
                let rate = [0, 20, 60, 128, 201, 255][(i / 64) % 6];
                state.server_tps.store(rate, Ordering::Relaxed);
                let snapshot = encode_state_snapshot_for(state, Some(&world)).unwrap();
                assert_eq!(snapshot[18], rate);
                let (s0, s1) = expected.state();
                assert_eq!(&snapshot[19..27], &s0.to_be_bytes());
                assert_eq!(&snapshot[27..35], &s1.to_be_bytes());
                data.write_b(rate).unwrap();
                data.write_s(snapshot.len() as i16).unwrap();
                data.extend(snapshot);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_TIME_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-random.bin"), data).unwrap();
    }
}
