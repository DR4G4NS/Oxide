//! Records produced by the normal wave scheduler and the privileged
//! spawnwave instruction. The JAR reads every emitted effect packet.
use super::{authority_tests::authority_world, wave_tests::place, *};
use crate::{
    game::unit_types::{unit_stats, UNIT_COUNT},
    network::{
        codec::{read_packet, Writes},
        combat::enemy::{spawn_wave, spawn_wave_at},
        outbound::FrameEmit,
        protocol::{packet_unreliable, SPAWN_EFFECT_PACKET_ID},
        world::{BuildingCommand, CarriedPayload},
    },
};
use std::cell::RefCell;

#[derive(Default)]
struct Effects(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Effects {
    fn broadcast(&self, frame: Vec<u8>) {
        let msg = read_packet(&frame[2..]).unwrap();
        if msg[0] == SPAWN_EFFECT_PACKET_ID {
            assert_eq!(msg.len(), 15);
            self.0.borrow_mut().push(msg[1..].to_vec());
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

mod counters;
mod hosting;
mod repulsion;

const HOME: i32 = (17 << 16) | 34;
const RED: i32 = (92 << 16) | 83;
const FIRST: i32 = (8 << 16) | 11;
const MANUAL: i32 = (42 << 16) | 51;

fn scenario(mode: u8, wave: u32) -> DynamicWorld {
    let mut w = authority_world();
    w.width = 128;
    w.height = 112;
    w.floors = vec![33; 128 * 112];
    w.overlays = vec![0; 128 * 112];
    w.base_blocks = vec![0; 128 * 112];
    w.base_centers = vec![false; 128 * 112];
    w.core_position = HOME;
    w.overlays[8 + 11 * 128] = 1;
    w.overlays[106 + 65 * 128] = 1;
    *w.enemy_spawns.write() = vec![(8, 11), (106, 65)];
    *w.game_state.simulation_time.write() = 240.25;
    *w.game_state.wave_time.write() = 345.;
    w.game_state.wave.store(wave, Ordering::Relaxed);
    place(&w, HOME, 339, 1);
    place(&w, RED, 340, 2);
    if mode == 2 {
        for y in 60..100 {
            place(&w, (86 << 16) | y, 216, 2);
        }
    }
    if mode == 3 {
        w.building_commands.insert(
            RED,
            BuildingCommand {
                position: RED,
                target_x: 498.25,
                target_y: 411.5,
            },
        );
    }
    {
        let mut rules = w.wave_rules.write();
        rules.waves_enabled = mode != 7;
        rules.wave_spacing = 602.5;
        // The explicit third team has no core. Match CheckDeployment so
        // Unit.add does not schedule its maces for cap death.
        rules.unit_cap = 5000;
        rules.wave_team = 2;
        rules.default_team = 1;
        rules.drop_zone_radius = 8.;
        rules.air_use_spawns = mode == 1;
        rules.waves_spawn_at_cores = mode != 4;
        rules.attack_mode = (2..=4).contains(&mode);
        rules.spawn_groups.clear();
        if mode != 6 {
            for kind in 0..UNIT_COUNT as i16 {
                let stats = unit_stats(kind).unwrap();
                if stats.internal
                    || (mode > 1 && !matches!(kind, 0 | 1 | 9 | 13 | 15 | 22 | 23 | 52 | 56))
                {
                    continue;
                }
                let filter = match (mode, kind) {
                    (2..=4, 0 | 15) => RED,
                    (2..=4, 1) => FIRST,
                    (5, 1 | 15) => MANUAL,
                    (5, 9) => FIRST,
                    _ => -1,
                };
                rules.spawn_groups.push(MapSpawnGroup {
                    unit_type: kind,
                    begin: 0,
                    end: i32::MAX,
                    spacing: 1,
                    max: 40,
                    scaling: 1000.,
                    shields: 17.,
                    shield_scaling: 1.5,
                    unit_amount: if mode >= 8 {
                        (kind % 4) as u32 + 1
                    } else if mode < 2 {
                        1
                    } else {
                        2
                    },
                    spawn: filter,
                    effect: if mode >= 8 && kind % 2 == 0 {
                        16
                    } else if kind % 3 == 0 {
                        13
                    } else {
                        -1
                    },
                    team: (kind == 1).then_some(4),
                    items: vec![(3, 9999)],
                    payloads: if matches!(kind, 22 | 23 | 1) {
                        vec![0, 11]
                    } else {
                        vec![]
                    },
                });
            }
        }
    }
    if (2..=4).contains(&mode) {
        // Include the real host path. An extra marker at the red core
        // adds another origin for both unfiltered and core-targeted groups.
        use crate::engine::msav_roundtrip::{export_msav_world, load_msav_world};
        let bytes = export_msav_world(&w).unwrap();
        if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("attack-{mode}.msav")),
                &bytes,
            )
            .unwrap();
        }
        w = std::sync::Arc::into_inner(load_msav_world(&bytes, "attack-deployment").unwrap())
            .unwrap();
        let rules = w.wave_rules.read();
        assert!(rules.attack_mode);
        assert_eq!(rules.unit_cap, 5000);
        assert_eq!(rules.waves_spawn_at_cores, mode != 4);
        assert_eq!(rules.spawn_groups.len(), 9);
        assert_eq!(w.building_commands.contains_key(&RED), mode == 3);
    }
    if mode >= 8 {
        use crate::state::campaign::settings::{Difficulty::*, Settings};
        let (planet, id) = if mode < 13 {
            ("serpulo", "serpulo-170")
        } else {
            ("erekir", "erekir-10")
        };
        let mut options = Settings::defaults(planet);
        options.difficulty = [Casual, Easy, Normal, Hard, Eradication][usize::from(mode - 8) % 5];
        let mut campaign = w.game_state.extras.campaign.lock();
        campaign.active = Some(id.into());
        campaign.settings.insert(planet.into(), options);
        drop(campaign);
        let mut rules = w.wave_rules.write();
        rules.details.sector = Some(id.into());
        rules.planet = planet.into();
        crate::network::simulation::campaign::settings::apply(&mut rules, planet, options);
    }
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(4910 + i64::from(mode) + i64::from(wave));
    w
}

#[test]
fn wave_origins_group_loadouts_controller_timers_and_spawn_effect_packets() {
    let mut data = Vec::new();
    assert!(packet_unreliable(SPAWN_EFFECT_PACKET_ID));
    let mut total = 0;
    let mut cases = 0;
    for (mode, wave) in (0..6).chain(7..18).map(|m| (m, 18)).chain(
        [
            1, 8, 14, 29, 36, 43, 47, 61, 75, 121, 146, 181, 211, 320, 451,
        ]
        .map(|w| (6, w)),
    ) {
        let world = scenario(mode, wave);
        let out = Effects::default();
        if mode == 5 {
            spawn_wave_at(&world, &out, 42.375, 51.625);
            assert_eq!(*world.game_state.wave_time.read(), 345.);
        } else {
            spawn_wave(&world, &out);
            if mode < 8 {
                assert_eq!(*world.game_state.wave_time.read(), 602.5);
            }
        }
        assert_eq!(
            world.game_state.wave.load(Ordering::Relaxed),
            wave + u32::from(mode != 5)
        );
        data.write_b(mode).unwrap();
        data.write_i(wave as i32).unwrap();
        data.write_f(*world.game_state.wave_time.read()).unwrap();
        let ids = world.active_unit_ids();
        let effects = out.0.into_inner();
        assert_eq!(ids.len(), effects.len());
        assert!(!ids.is_empty());
        total += ids.len();
        cases += 1;
        data.write_i(ids.len() as i32).unwrap();
        for (id, frame) in ids.into_iter().zip(effects) {
            let u = world.enemies.get(&id).unwrap().clone();
            data.extend(frame);
            data.write_b(u.team).unwrap();
            data.write_f(u.health).unwrap();
            data.write_f(u.shield).unwrap();
            let (item, amount) = u.items.first().copied().unwrap_or((-1, 0));
            data.write_s(item).unwrap();
            data.write_i(amount).unwrap();
            data.write_b(u.payloads.len() as u8).unwrap();
            for payload in u.payloads {
                let CarriedPayload::Unit(unit) = payload else {
                    panic!()
                };
                data.write_s(unit.unit_type).unwrap();
            }
            data.write_b(u.statuses.len() as u8).unwrap();
            for entry in u.statuses {
                data.write_s(entry.effect).unwrap();
                data.write_f(entry.time).unwrap();
            }
            let scan = world
                .game_state
                .extras
                .weapons
                .get(&id)
                .map(|w| w.tracking.scan_time);
            data.write_f(scan.unwrap_or(-1.)).unwrap();
            let stride = world
                .game_state
                .extras
                .ground_contacts
                .get(&id)
                .map(|c| c.distance);
            data.write_f(stride.unwrap_or(-1.)).unwrap();
        }
        data.write_f(world.game_state.extras.destruction.lock().rand.next_float())
            .unwrap();
    }
    assert_eq!((cases, total), (32, 3076));
    eprintln!("Wave deployment cases={cases} units={total}");
    if let Some(path) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&path).join("wave-deployment.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn latum_death_places_renale_with_independent_heading_and_controller_clocks() {
    let mut bytes = Vec::new();
    let mut spills = 0;
    for seed in 0..64 {
        let kind = if seed < 32 { 57 } else { 56 };
        let team = if kind == 57 { 2 } else { 1 };
        let x = ((seed * 13 + 19) % 40) as f32 * 8. - 2.;
        let y = ((seed * 7 + 19) % 40) as f32 * 8. + 1.;
        let world = authority_world();
        world.wave_rules.write().waves_enabled = true;
        *world.game_state.simulation_time.write() = 300.5;
        let id = spawn_unit_world(&world, kind, team, x, y, 113.).unwrap();
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(i64::from(seed));
        crate::network::combat::kill_enemy(&world, &crate::network::outbound::NOOP, id);
        let ids = world.active_unit_ids();
        assert_eq!(ids.len(), if kind == 57 { 5 } else { 0 });
        let kills = world.game_state.game_stats.read().enemy_units_destroyed;
        assert_eq!(kills, if team == 2 { 1 } else { 0 });
        bytes.write_i(seed).unwrap();
        bytes.write_s(kind).unwrap();
        bytes.write_b(team).unwrap();
        bytes.write_f(x).unwrap();
        bytes.write_f(y).unwrap();
        bytes.write_i(kills as i32).unwrap();
        let mut puddles: Vec<_> = world
            .puddles
            .puddles
            .iter()
            .map(|p| (*p.key(), p.liquid, p.amount))
            .collect();
        puddles.sort_unstable_by_key(|p| p.0);
        spills += puddles.len();
        bytes.write_i(puddles.len() as i32).unwrap();
        for (pos, liquid, amount) in puddles {
            assert_eq!(liquid, 4);
            assert!(amount > 0. && amount <= 70.);
            bytes.write_i(pos).unwrap();
            bytes.write_s(liquid).unwrap();
            bytes.write_f(amount).unwrap();
        }
        for child in ids {
            let u = world.enemies.get(&child).unwrap().clone();
            assert_eq!((u.unit_type, u.team), (56, 2));
            assert!((u.x - x).hypot(u.y - y) <= 11.0001);
            let scan = world
                .game_state
                .extras
                .weapons
                .get(&child)
                .unwrap()
                .tracking
                .scan_time;
            for f in [u.x, u.y, u.rotation, scan] {
                bytes.write_f(f).unwrap();
            }
        }
        bytes
            .write_f(world.game_state.extras.destruction.lock().rand.next_float())
            .unwrap();
    }
    assert_eq!(spills, 882);
    if let Some(path) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("wave-children.bin"), bytes).unwrap();
    }
}

#[test]
fn wave_shockwave_clears_every_hostile_cell_before_the_next_tick() {
    let mut bytes = Vec::new();
    let mut removed = 0;
    let targets = [
        (4, 4, 216, 1),
        (5, 4, 216, 1),
        (4, 5, 216, 2),
        (7, 8, 216, 1),
        (1, 1, 217, 1),
        (8, 7, 216, 2),
        (4, 9, 216, 1),
        (4, 10, 216, 1),
        (11, 11, 217, 1),
        (103, 4, 216, 1),
        (104, 4, 216, 1),
        (105, 4, 216, 1),
        (107, 4, 217, 1),
        (109, 4, 216, 2),
        (4, 111, 216, 1),
        (113, 6, 217, 1),
        (120, 91, 216, 1),
    ];
    for radius in [
        0., 1., 7.99, 8., 15.99, 16., 24., 32., 39.75, 40., 799.99, 800., 808.5, 824., 865.,
    ] {
        let mut w = authority_world();
        w.width = 128;
        w.height = 112;
        w.floors = vec![33; 128 * 112];
        w.overlays = vec![0; 128 * 112];
        w.base_blocks = vec![0; 128 * 112];
        w.base_centers = vec![false; 128 * 112];
        w.core_position = (120 << 16) | 101;
        *w.enemy_spawns.write() = vec![(4, 4)];
        {
            let mut r = w.wave_rules.write();
            r.waves_enabled = true;
            r.wave_team = 2;
            r.default_team = 1;
            r.drop_zone_radius = radius;
        }
        bytes.write_f(radius).unwrap();
        bytes.write_b(targets.len() as u8).unwrap();
        for (x, y, b, team) in targets {
            let pos = (x << 16) | y;
            place(&w, pos, b, team);
            bytes.write_i(pos).unwrap();
            bytes.write_s(b).unwrap();
            bytes.write_b(team).unwrap();
        }
        spawn_wave(&w, &Effects::default());
        for (x, y, b, team) in targets {
            // Destroyed buildings retain an empty tile with a rebuild plan.
            let pos = (x << 16) | y;
            let lost = crate::network::buildings::construction::effective_block(&w, pos) == 0;
            if lost {
                assert!(w
                    .tiles
                    .get(&pos)
                    .is_none_or(|t| t.block == 0 && t.health <= 0.));
            }
            let extent = (radius / 8.) as i32;
            let side = i32::from(crate::game::content::block_size(b));
            let inside = (0..side).any(|i| {
                (0..side).any(|j| (x + i - 4).pow(2) + (y + j - 4).pow(2) <= extent * extent)
            });
            assert_eq!(lost, team != 2 && inside, "radius={radius}, cell ({x},{y})");
            bytes.write_bool(lost).unwrap();
            removed += usize::from(lost);
        }
    }
    eprintln!("immediate shockwave hits {removed}");
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("wave-shock.bin"), bytes).unwrap();
    }
}

#[test]
fn wave_payloads_without_entity_ids_survive_a_checkpoint() {
    use crate::network::wire::persistence::{load_tiles, tile_tests::checkpoint};
    let world = scenario(2, 18);
    spawn_wave(&world, &Effects::default());
    let carriers: Vec<_> = world
        .enemies
        .iter()
        .filter(|u| !u.payloads.is_empty())
        .map(|u| u.id)
        .collect();
    assert!(!carriers.is_empty());
    let path = checkpoint(&world);
    let loaded = load_tiles(&path, Some((world.width, world.height))).unwrap();
    std::fs::remove_file(path).unwrap();
    for id in carriers {
        let saved = loaded
            .enemies
            .iter()
            .find(|u| u.id == id)
            .expect("lost carrier");
        let mut bodies = saved.clone();
        assert_eq!(bodies.payloads.len(), 2);
        for payload in &mut bodies.payloads {
            let CarriedPayload::Unit(child) = payload else {
                panic!("expected carried unit");
            };
            assert_eq!(child.id, 0);
            child.id = 101;
        }
        // Real, positive network IDs must still be unique.
        assert!(!crate::network::wire::persistence::sanitize_unit_payloads(
            &mut bodies,
            &mut Default::default(),
            0
        ));
    }
}
