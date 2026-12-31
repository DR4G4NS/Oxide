//! Native sector re-entry runs both world and save-load callbacks. Use
//! two visits to expose rule multipliers that are applied on every load.
use super::*;
use crate::{
    network::{
        codec::Writes,
        units::{parse_wave_rules_report, serialize_live_rules_json},
    },
    state::campaign::settings::Settings,
};

#[test]
fn archived_sectors_reapply_planet_rules_and_restore_authoritative_wave_metadata() {
    let mut data = vec![];
    let mut total = 0;
    let sectors = include_str!("../../../../../game/sectors.tsv");
    for id in sectors
        .lines()
        .skip(1)
        .map(|row| row.split_once('\t').unwrap().0)
        .chain(["serpulo-12", "erekir-2"])
    {
        let (planet, _) = playable(id).unwrap();
        let erekir = planet == "erekir";
        for variant in 0..4 {
            let mut base = Base {
                has_core: true,
                wave: 17 + variant,
                win_wave: [0, 44, -1, 35][variant as usize],
                waves: matches!(variant, 0 | 3),
                attack: variant == 2,
                ..Default::default()
            };
            let hostile = variant == 1;
            let mut raw=serde_json::json!({
                "waves":variant<2,"winWave":7,"waveSpacing":123.25,"attackMode":false,
                "waveTeam":if erekir{3}else{2},"planet":planet,"sector":id,
                "teams":{"2":{"buildSpeedMultiplier":1.25,"unitFactoryActivationDelay":if variant==2{500}else{0}},
                         "3":{"buildSpeedMultiplier":0.75}},
                "infiniteResources":true,"canGameOver":false,"allowEditRules":true,
                "allowEditWorldProcessors":true,"worldProcessorPlayerLink":true,
                "placeRangeCheck":true,"onlyDepositCore":false,"derelictRepair":false,
                "coreDestroyClear":false,"coreIncinerates":false,"lighting":true,
                "mission":"survey","tags":{"station":"north"},"cloudColor":"ff0000ff",
                "spawns":[{"type":"dagger","begin":2,"amount":3,"unitAmount":7}]
            }).to_string();
            data.write_utf(id).unwrap();
            data.write_utf(&raw).unwrap();
            data.write_bool(hostile).unwrap();
            data.write_bool(base.waves).unwrap();
            data.write_bool(base.attack).unwrap();
            data.write_i(base.wave as i32).unwrap();
            data.write_i(base.win_wave).unwrap();
            for visit in 1..=2 {
                let (mut r, warnings) = parse_wave_rules_report(&raw);
                assert!(warnings.is_empty(), "{id} {warnings:?}");
                assert_eq!(r.details.sector.as_deref(), Some(id));
                r.apply_map_spawns();
                resume_rules(&mut r, id, &base, hostile);
                progress::settings::apply(&mut r, planet, Settings::defaults(planet));
                assert!(r.core_incinerates && r.can_game_over && !r.allow_edit_rules);
                assert_eq!(r.attack_mode, hostile || variant == 2);
                assert_eq!(r.waves_enabled, matches!(variant, 0 | 3));
                if !erekir && variant == 0 {
                    assert_eq!(r.win_wave, 30);
                }
                if erekir {
                    let speed = r.team_rule(3).build_speed_multiplier;
                    assert!((speed - 0.75 * 0.4f32.powi(visit)).abs() < 1e-6);
                }
                raw = serialize_live_rules_json(&raw, &r);
                data.write_utf(&raw).unwrap();
                data.write_i(base.wave as i32).unwrap();
                base.attack = r.attack_mode;
                base.win_wave = r.win_wave;
                total += 1;
            }
        }
    }
    assert_eq!(total, 776);
    if let Some(dir) = std::env::var_os("OXIDE_SECTOR_REVISITS") {
        fs::write(PathBuf::from(dir).join("revisits.bin"), data).unwrap();
    }
}

#[test]
fn revisiting_a_sector_runs_world_load_once_and_keeps_the_saved_wave_clock() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/revisit-{}-{}",
            version.name(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = initial(dir.join("world.json"), version);
        let clients = DashMap::new();
        play(&store, &clients, "groundZero", None).unwrap();
        let original = store.load();
        {
            let mut rules = original.wave_rules.write();
            rules.win_wave = 0;
            rules.waves_enabled = true;
            rules.wave_spacing = 741.25;
            rules.core_incinerates = false;
            rules.can_game_over = false;
            rules.allow_edit_rules = true;
        }
        original.game_state.wave.store(4, Ordering::Relaxed);
        *original.game_state.wave_time.write() = 467.125;
        // The offline suite uses bundled terrain. Real client smoke opens Onset from the JAR.
        play(&store, &clients, "onset", Some("groundZero")).unwrap();
        let live = store.load();
        let speed = live.wave_rules.read().team_rule(3).build_speed_multiplier;
        play(&store, &clients, "groundZero", None).unwrap();
        let back = store.load();
        {
            let r = back.wave_rules.read();
            assert_eq!(r.win_wave, 30);
            assert!(r.core_incinerates && r.can_game_over && !r.allow_edit_rules);
            assert_eq!(r.wave_spacing, 741.25);
        }
        assert_eq!(back.game_state.wave.load(Ordering::Relaxed), 4);
        assert_eq!(*back.game_state.wave_time.read(), 467.125);
        play(&store, &clients, "onset", None).unwrap();
        assert_eq!(
            store
                .load()
                .wave_rules
                .read()
                .team_rule(3)
                .build_speed_multiplier,
            speed * 0.4
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
