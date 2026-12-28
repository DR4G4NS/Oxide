//! Unit controllers can run after a native read resets the transient death flag.
//! Drive only the descending aircraft so displaced targets and bullets
//! cannot mask changes in the controller's steering.
use super::*;
use crate::network::decoders::{apply_command_units_for_team, CommandUnitsRequest};

fn request(id: i32, foe: i32, path: u8) -> CommandUnitsRequest {
    let attack = matches!(path, 1 | 2 | 5);
    CommandUnitsRequest {
        unit_ids: vec![id],
        build_target: -1,
        unit_target_type: if attack { 2 } else { 0 },
        unit_target_id: if attack { foe } else { -1 },
        pos_x: if path == 3 { 105. } else { 265.5 },
        pos_y: if path == 3 { 164. } else { 233.25 },
        queue_command: false,
        final_batch: true,
    }
}

fn run(dir: Option<&std::path::Path>, kind: i16, path: u8) -> usize {
    let (mut base, _) = test_world();
    let team = if path >= 7 { 2 } else { 1 };
    base.floors.fill(33);
    {
        let mut r = base.wave_rules.write();
        r.unit_cap = 100;
        r.unit_cap_variable = false;
        r.unit_crash_damage_multiplier = 0.;
        r.damage_explosions = false;
        r.env = 1;
        if path >= 7 {
            r.waves_enabled = path <= 9 || path == 12;
            r.wave_team = team;
            if path >= 10 {
                r.attack_mode = true;
                let rules = r.team_rules.entry(team).or_default();
                rules.rts_ai = path == 12;
                rules.prebuild_ai = path == 13;
            }
        }
    }
    if path >= 11 {
        use crate::network::{
            buildings::construction::block_footprint,
            world::{register_team_core, DynamicTile, TeamCore},
        };
        let position = (32 << 16) | 32;
        let health = crate::game::content::block_health(339);
        let occupied = block_footprint(&base, position, 339).unwrap();
        register_team_core(
            &base,
            team,
            TeamCore {
                position,
                block: 339,
                health,
                max_health: health,
            },
        );
        base.tiles.insert(
            position,
            DynamicTile {
                position,
                block: 339,
                health,
                team,
                enabled: true,
                occupied,
                ..Default::default()
            },
        );
    }
    let id = spawn_unit_world(&base, kind, team, 80., 160., 90.).unwrap();
    let x = if matches!(path, 2 | 6 | 7 | 9..=13) {
        170.
    } else {
        275.
    };
    let foe = spawn_unit_world(&base, 0, 3 - team, x, 186., 0.).unwrap();
    if path == 9 {
        spawn_unit_world(&base, 0, team, 154., 98., 0.).unwrap();
    }
    let order = request(id, foe, path);
    if matches!(path, 4 | 5) {
        assert!(apply_command_units_for_team(&base, 1, &order));
    }
    {
        let mut u = base.enemies.get_mut(&id).unwrap();
        u.health = -11.5;
        u.elevation = 0.875;
        u.velocity_x = 0.53125;
        u.velocity_y = -0.125;
    }
    let native = save_msav_world(&base).unwrap();
    let (t, data) = trace(&native, id, foe, kind, path, false);
    let (again, resumed) = trace(&native, id, foe, kind, path, true);
    assert_eq!(
        (again, resumed.len()),
        (t, data.len()),
        "kind={kind} path={path}"
    );
    if let Some(index) = data.iter().zip(&resumed).position(|(a, b)| a != b) {
        panic!(
            "changed flight after restart kind={kind} path={path} byte={index} before={} after={}",
            data[index], resumed[index]
        );
    }
    if let Some(dir) = dir {
        let name = format!("orders-{kind}-{path}");
        fs::write(dir.join(format!("{name}.msav")), native).unwrap();
        fs::write(dir.join(format!("{name}.bin")), data).unwrap();
    }
    t
}

fn trace(native: &[u8], id: i32, foe: i32, kind: i16, path: u8, resume: bool) -> (usize, Vec<u8>) {
    let mut order = request(id, foe, path);
    let mut w = load_msav_world(native, "last-orders").unwrap();
    w.game_state.extras.destruction.lock().rand.set_seed(854);

    assert!(!w.enemies.contains_key(&id));
    let falling = w.descending_controller(id).unwrap();
    assert_eq!(
        crate::network::units::unit_uses_command_ai(Some(&w), &falling),
        path < 7
    );
    let ally = (path == 9).then(|| w.synced_units()[2].id);
    if path < 4 {
        assert!(!apply_command_units_for_team(&w, 2, &order));
        assert!(
            apply_command_units_for_team(&w, 1, &order),
            "kind={kind} path={path}"
        );
        if path == 3 {
            order.queue_command = true;
            order.pos_x = 240.;
            order.pos_y = 55.;
            assert!(apply_command_units_for_team(&w, 1, &order));
        }
    }
    let mut data = Vec::new();
    let mut t = 0;
    loop {
        if resume && matches!(t, 13 | 34) {
            w = std::sync::Arc::new(restarted(&w, "flight under orders", native));
        }
        if t > 0 {
            // Start beyond the randomized targeting intervals.
            *w.game_state.simulation_time.write() = 1000. + t as f32;
            advance_destruction(&w, &NOOP, 1.);
        }
        let fired: Vec<_> = w
            .active_unit_ids()
            .into_iter()
            .filter(|&actor| actor != foe && actor != id && Some(actor) != ally)
            .collect();
        data.write_b(fired.len() as u8).unwrap();
        for missile in fired {
            let (_, body) = w.enemies.remove(&missile).unwrap();
            assert_eq!(body.entity_class, 39);
            data.write_s(body.unit_type).unwrap();
            data.write_b(body.team).unwrap();
            w.unregister_unit_group(missile);
        }
        sample(&w, &mut data);
        if w.synced_units().len() == 1 + usize::from(ally.is_some()) {
            break;
        }
        if path >= 7 {
            let arms = w.game_state.extras.weapons.get(&id);
            let target = arms.as_ref().and_then(|a| a.tracking.main).map(|l| {
                let crate::state::weapons::ProjectileHit::Unit(id) = l.hit else {
                    panic!("unexpected structure in flight")
                };
                id
            });
            data.write_i(target.unwrap_or(-1)).unwrap();
            data.write_i(arms.as_ref().and_then(|a| a.guidance.leader).unwrap_or(-1))
                .unwrap();
        }
        let active = w.unit_orders.get(&id);
        data.write_s(active.as_ref().map_or(0, |a| a.queue.len() as i16))
            .unwrap();
        data.write_i(
            active
                .as_ref()
                .filter(|a| a.target_kind == 2)
                .map_or(-1, |a| a.target_id),
        )
        .unwrap();
        t += 1;
        assert!(t < 120, "kind={kind} stuck in flight");
    }
    assert!(!w.unit_orders.contains_key(&id));
    assert!(!w.game_state.extras.weapons.contains_key(&id));
    (t, data)
}

#[test]
fn native_falls_resume_position_and_attack_orders_until_impact() {
    let dir = std::env::var_os("OXIDE_FALL_ORDER_FIXTURES").map(PathBuf::from);
    let mut ticks = 0;
    for kind in [15, 16, 18, 24, 52, 54] {
        for path in 0..7 {
            ticks += run(dir.as_deref(), kind, path);
        }
    }
    assert_eq!(ticks, 2058);
    let mut wave = 0;
    for kind in [
        15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 35, 36, 37, 50, 51, 52, 54, 58, 59, 60,
    ] {
        for path in 7..10 {
            wave += run(dir.as_deref(), kind, path);
        }
    }
    assert_eq!(wave, 2940);
    let mut builders = 0;
    for kind in [35, 36, 37, 58, 59, 60] {
        for path in 10..14 {
            builders += run(dir.as_deref(), kind, path);
        }
    }
    assert_eq!(builders, 1176);
}
