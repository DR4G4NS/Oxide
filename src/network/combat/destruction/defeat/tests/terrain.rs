//! Terrain is part of the local core cleanup even if another core
//! survives. Compare every cell so a boundary error cannot hide in totals.
use super::*;
use crate::network::combat::{floor_at_tile, overlay_at_tile};

fn base(w: &DynamicWorld, position: i32, block: i16) {
    register_team_core(
        w,
        2,
        TeamCore {
            position,
            block,
            health: 1100.,
            max_health: 1100.,
        },
    );
}

fn layout(trace: &mut Vec<u8>, block: i16, zone: u8, trial: usize) -> usize {
    let mut w = world(false);
    let radius = [0., 3.999, 4., 19.999, 20., 40., 112., 209.9, 384.][trial];
    let lost = if trial == 8 { 3 << 16 | 4 } else { LOST };
    let other = if trial % 3 == 2 { 0 } else { 51 << 16 | 41 };
    let ally = if block % 2 == 0 { 339 } else { 340 };
    {
        let mut r = w.wave_rules.write();
        r.enemy_core_build_radius = radius;
        r.details.sector = match zone {
            0 => Some("serpulo-170".into()),
            1 => Some("erekir-10".into()),
            _ => None,
        };
    }
    trace.write_s(block).unwrap();
    trace.write_i(lost).unwrap();
    trace.write_s(ally).unwrap();
    trace.write_i(other).unwrap();
    trace.write_f(radius).unwrap();
    trace.push(zone);
    for i in 0..10_000 {
        w.floors[i] = [33, 148, 154, 154, 148][(i + i / 100) % 5];
        if i % 7 == 0 {
            w.overlays[i] = 167;
        }
    }
    // Keep an existing spawn so losing the last Crux base need not
    // replace an ore marker with the new wave spawn.
    w.overlays[100] = 1;
    w.enemy_spawns.write().push((0, 1));
    base(&w, lost, block);
    if other != 0 {
        base(&w, other, ally);
    }
    assert!(damage_core_at(&w, &NOOP, 2, lost, 10_000.));
    assert_eq!(team_core_snapshot(&w, 2).len(), usize::from(other != 0));
    assert!(apply_losses(&w, &NOOP));
    let mut changed = 0;
    for i in 0..10_000 {
        let (x, y) = (i as i32 % 100, i as i32 / 100);
        let value = floor_at_tile(&w, x, y);
        let ore = overlay_at_tile(&w, x, y);
        assert_eq!(ore, w.overlays[i]);
        changed += usize::from(value != w.floors[i]);
        trace.write_s(value).unwrap();
        trace.write_s(ore).unwrap();
    }
    if zone != 0 || radius < 4. {
        assert_eq!(changed, 0);
    }
    changed
}

#[test]
fn sector_core_loss_replaces_metal_only_outside_surviving_core_cover() {
    let mut trace = Vec::new();
    let mut changed = 0;
    for block in 339..=344 {
        for zone in 0..3 {
            for trial in 0..9 {
                changed += layout(&mut trace, block, zone, trial);
            }
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_DEFEAT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("sector-terrain.bin"), trace).unwrap();
    }
    assert_eq!(changed, 16_404);
}

#[test]
fn capture_distinguishes_an_indexed_floor_from_a_newly_painted_floor_across_reload() {
    use crate::{
        engine::msav_roundtrip::{load_msav_world, save_msav_world},
        network::{
            buildings::construction::{replacement::set_network_block, terrain},
            wire::persistence::tile_tests::restarted,
        },
    };
    let source = save_msav_world(&world(false)).unwrap();
    let mut trace = Vec::new();
    for local in [false, true] {
        for seen in 0..4 {
            let w = load_msav_world(&source, "floor-presence").unwrap();
            w.wave_rules.write().details.sector = Some("serpulo-170".into());
            for (index, floor) in [(0, 154), (1, 148)] {
                let trigger = (80 << 16) | (80 + index);
                if seen & (1 << index) != 0 {
                    terrain::floor(&w, trigger, floor);
                    set_network_block(&w, trigger, 216, 1);
                    terrain::floor(&w, trigger, 33);
                }
                terrain::floor(&w, LOST + index, floor);
            }
            let reloaded = restarted(&w, "floor-presence", &source);
            for state in [&w, &reloaded] {
                if local {
                    let loss = CoreLoss {
                        team: 2,
                        position: LOST,
                        block: 339,
                        destroyed: true,
                    };
                    terrain::sector::core_lost(state, loss, 64., &[]);
                } else {
                    terrain::sector::captured(state);
                }
                for (offset, from, to) in [(0, 154, 153), (1, 148, 152)] {
                    let actual = floor_at_tile(state, 38, 35 + offset);
                    let eligible = seen & (1 << offset) != 0 || (local && seen != 0);
                    assert_eq!(
                        actual,
                        if eligible { to } else { from },
                        "local={local}, seen={seen}"
                    );
                    trace.write_s(actual).unwrap();
                }
            }
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_DEFEAT_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("floor-index.bin"), trace).unwrap();
    }
}
