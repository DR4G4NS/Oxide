//! Exercise specialized CommandAI controllers during a native fall. Follow
//! the materials, mining timer and authoritative movement until landing.
use super::*;
use crate::{
    engine::typeio::TeamBlockPlan,
    game::{
        content::block_health,
        unit_types::{unit_stats, unit_type_allows_command},
    },
    network::{
        buildings::construction::{add_team_plan, replacement::set_block},
        economy::items_for_team,
        units::{fresh_command_order, mining},
        world::UnitBuildPlan,
    },
};

const CORE: i32 = (20 << 16) | 20;
const SITE: i32 = (16 << 16) | 20;
const FAR: i32 = (34 << 16) | 28;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    Descent,
    Flight,
    SwitchFlight,
    SwitchDescent,
}

impl Route {
    fn falling(self) -> bool {
        matches!(self, Self::Descent | Self::SwitchDescent)
    }
    fn switching(self) -> bool {
        matches!(self, Self::SwitchDescent | Self::SwitchFlight)
    }
}

struct Job {
    route: Route,
    id: i32,
    command: u8,
    mode: u8,
    name: String,
    seed: i64,
}

fn trace(native: &[u8], job: &Job, resume: bool) -> (Vec<u8>, usize) {
    let mut pending = 0;
    let mut w = load_msav_world(native, "work orders").unwrap();
    let id = job.id;
    assert_eq!(w.descending_controller(id).is_some(), job.route.falling());
    assert_ne!(w.enemies.contains_key(&id), job.route.falling());
    assert_eq!(w.unit_orders.get(&id).unwrap().command, job.command);
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(job.seed);
    let mut out = Vec::new();
    for t in 0..=49 {
        if resume && matches!(t, 9 | 28 | 42) {
            let transfers = |world: &DynamicWorld| {
                world
                    .game_state
                    .extras
                    .pending_mined_items
                    .lock()
                    .iter()
                    .map(|d| (d.unit_id, d.item, d.remaining, d.avatar))
                    .collect::<Vec<_>>()
            };
            let before = transfers(&w);
            pending += usize::from(!before.is_empty());
            w = std::sync::Arc::new(restarted(&w, &job.name, native));
            assert_eq!(transfers(&w), before, "{} t={t}", job.name);
        }
        *w.game_state.simulation_time.write() = 1000. + t as f32;
        if job.command == 1 && job.mode == 3 && matches!(t, 17 | 29) {
            w.tiles.get_mut(&SITE).unwrap().health = if t == 17 { 25. } else { block_health(216) };
        }
        if t > 0 {
            mining::advance_mining_transfers(&w, 1.);
            if job.route.switching() && matches!(t, 3 | 11 | 12 | 21 | 31 | 34) {
                let next = if matches!(t, 11 | 31) { 0 } else { job.command };
                assert!(
                    crate::network::decoders::apply_set_unit_command_for_team(&w, 1, &[id], next),
                    "{} t={t}",
                    job.name
                );
            }
            if job.route.falling() {
                advance_destruction(&w, &NOOP, 1.);
            } else {
                crate::network::simulation::simulate_allied_units(&w, &NOOP, 1.);
            }
        }
        let u = if job.route.falling() {
            w.descending_controller(id)
        } else {
            w.enemies.get(&id).map(|u| u.clone())
        };
        assert_eq!(
            u.is_some(),
            t < 49 || !job.route.falling(),
            "{} t={t}",
            job.name
        );
        if let Some(u) = u {
            let tile = w.mono_mining_targets.get(&id).and_then(|m| m.mine_tile);
            let (item, amount) = stack_record(&u);
            let plan = u.build_plans.first().map(|p| p.position);
            let arms = w.game_state.extras.weapons.get(&id);
            let shoot = arms
                .as_ref()
                .is_some_and(|a| a.mounts.iter().any(|m| m.command.shoot));
            for value in [
                u.x,
                u.y,
                u.velocity_x,
                u.velocity_y,
                u.rotation,
                u.elevation,
                u.mine_progress,
                w.game_state
                    .extras
                    .builders
                    .get(&id)
                    .map_or(0., |b| b.credit),
            ] {
                out.write_f(value).unwrap();
            }
            out.write_i(tile.unwrap_or(-1)).unwrap();
            out.write_s(item).unwrap();
            out.write_i(amount).unwrap();
            out.write_i(plan.unwrap_or(-1)).unwrap();
            out.write_bool(shoot).unwrap();
            let (ax, ay) = if shoot {
                *w.weapon_aims.get(&(false, id)).unwrap()
            } else {
                (0., 0.)
            };
            out.write_f(ax).unwrap();
            out.write_f(ay).unwrap();
        }
        let mut rng = w.game_state.extras.destruction.lock().rand.clone();
        out.write_l(rng.next_long()).unwrap();
        let items = items_for_team(&w, 1);
        out.write_i(items[0]).unwrap();
        out.write_i(items[1]).unwrap();
        let site = match (job.command, job.mode) {
            (1, 1) | (2 | 3, 3) => FAR,
            _ => SITE,
        };
        let (block, progress) = w
            .tiles
            .get(&site)
            .map(|b| (b.block, b.production_progress))
            .unwrap_or_default();
        out.write_s(block).unwrap();
        out.write_f(progress).unwrap();
        let stats = w.game_state.game_stats.read();
        out.write_i(stats.buildings_built as i32).unwrap();
        let copper_walls = stats
            .placed_block_count
            .iter()
            .find(|(block, _)| *block == 216)
            .map_or(0, |(_, count)| *count);
        out.write_i(copper_walls as i32).unwrap();
    }
    if job.route.falling() {
        assert!(w.active_unit_ids().is_empty());
        assert!(!w.mono_mining_targets.contains_key(&id));
        assert!(!w.game_state.extras.builders.contains_key(&id));
    } else {
        assert_eq!(w.active_unit_ids(), [id]);
    }
    (out, pending)
}

fn scenario(
    route: Route,
    kind: i16,
    command: u8,
    mode: u8,
    dir: Option<&std::path::Path>,
    data: &mut Vec<u8>,
) -> usize {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    {
        let mut r = w.wave_rules.write();
        r.unit_cap = 100;
        r.unit_cap_variable = false;
        r.unit_crash_damage_multiplier = 0.;
        r.damage_explosions = false;
        r.env = 1;
    }
    set_block(&w, CORE, 339, 1, 0).unwrap();
    *w.game_state.core_items.write() = vec![if mode == 2 { 3 } else { 120 }; 22];
    let id = spawn_unit_world(&w, kind, 1, 80., 160., 90.).unwrap();
    let mut order = fresh_command_order(id, command);
    if mode == 2 && command == 1 {
        order.stances = 1 << 6;
    }
    w.unit_orders.insert(id, order);
    match command {
        1 => {
            let site = if mode == 1 { FAR } else { SITE };
            set_block(&w, site, 216, 1, 0).unwrap();
            if mode != 3 {
                w.tiles.get_mut(&site).unwrap().health = 25.;
            }
        }
        2 | 3 => {
            let block = if mode == 2 { 217 } else { 216 };
            if mode == 1 {
                add_team_plan(
                    &w,
                    1,
                    TeamBlockPlan {
                        x: 16,
                        y: 20,
                        block,
                        rotation: 0,
                        config: vec![0],
                    },
                );
            } else {
                w.enemies
                    .get_mut(&id)
                    .unwrap()
                    .build_plans
                    .push(UnitBuildPlan {
                        position: if mode == 3 { FAR } else { SITE },
                        block,
                        config: vec![0],
                        ..Default::default()
                    });
            }
        }
        4 => {
            let (x, y) = if mode == 1 { (30, 18) } else { (12, 20) };
            w.overlays[y * 40 + x] = 168;
            let cap = unit_stats(kind).unwrap().item_capacity;
            if mode >= 2 {
                w.enemies.get_mut(&id).unwrap().items =
                    vec![(1, if mode == 2 { cap } else { cap - 1 })];
            }
        }
        _ => unreachable!(),
    }
    {
        let mut u = w.enemies.get_mut(&id).unwrap();
        if route.falling() {
            u.health = -11.5;
            u.elevation = 0.875;
        }
        u.velocity_x = 0.53125;
        u.velocity_y = -0.125;
    }
    let job = Job {
        route,
        id,
        command,
        mode,
        name: format!("work-{}-{kind}-{command}-{mode}", route as u8),
        seed: 1024 + i64::from(mode) * 38 + i64::from(kind) + (route as i64) * 4029,
    };
    let native = save_msav_world(&w).unwrap();
    let (initial, _) = trace(&native, &job, false);
    let mut pending = 0;
    if route == Route::Descent || mode == 0 {
        let (resumed, n) = trace(&native, &job, true);
        if route == Route::Descent {
            pending = n;
        }
        assert_eq!(initial.len(), resumed.len(), "{}", job.name);
        if let Some(i) = initial.iter().zip(&resumed).position(|(a, b)| a != b) {
            panic!(
                "{} step {} byte {}: {} vs {}",
                job.name,
                i / 85,
                i % 85,
                initial[i],
                resumed[i]
            );
        }
    }
    data.write_b(route as u8).unwrap();
    data.write_s(kind).unwrap();
    data.write_b(command).unwrap();
    data.write_b(mode).unwrap();
    data.write_i(id).unwrap();
    data.write_l(job.seed).unwrap();
    data.extend_from_slice(&initial);
    if let Some(dir) = dir {
        fs::write(dir.join(format!("{}.msav", job.name)), native).unwrap();
    }
    pending
}

#[test]
fn descending_workers_keep_actual_ore_plans_and_repair_targets() {
    let mut pending = 0;
    let mut data = Vec::new();
    let dir = std::env::var_os("OXIDE_FALL_ORDER_FIXTURES").map(PathBuf::from);
    for kind in targets::TYPES {
        for command in 1..=4 {
            if unit_type_allows_command(kind, command) {
                for mode in 0..4 {
                    for route in [
                        Route::Descent,
                        Route::Flight,
                        Route::SwitchFlight,
                        Route::SwitchDescent,
                    ] {
                        if route.switching() && mode >= 2 {
                            continue;
                        }
                        pending += scenario(route, kind, command, mode, dir.as_deref(), &mut data);
                    }
                }
            }
        }
    }
    assert_eq!(pending, 33);
    if let Some(dir) = dir {
        fs::write(dir.join("work.bin"), data).unwrap();
    }
}
