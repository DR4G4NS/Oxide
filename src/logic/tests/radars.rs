use super::*;
use crate::{
    game::{
        content::block_health,
        status::{STATUS_BOSS, STATUS_DISARMED},
        unit_types::unit_stats,
    },
    network::{
        buildings::turret,
        codec::Writes,
        outbound::NOOP,
        simulation::simulate_logic_control_leases,
        units::StatusContainer,
        world::{DynamicTile, DynamicWorld, UnitAuthority},
    },
};

const LAYOUT: [(i32, i16, u8); 7] = [
    ((10 << 16) | 10, 432, 2),
    ((16 << 16) | 16, 349, 2),
    ((21 << 16) | 12, 432, 2),
    ((12 << 16) | 20, 216, 2),
    ((5 << 16) | 5, 432, 1),
    ((7 << 16) | 11, 443, 2),
    ((25 << 16) | 25, 249, 2),
];
const FILTERS: [&str; 14] = [
    "enemy any any distance",
    "ally any any distance",
    "any any any health",
    "enemy any any maxHealth",
    "enemy attacker any shield",
    "any boss any armor",
    "flying any any health",
    "ground any any distance",
    "player any any armor",
    "player enemy any distance",
    "any any any distance",
    "ally ground attacker health",
    "enemy ally any distance",
    "enemy ground any armor",
];
const KINDS: [i16; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 11, 12, 15, 16, 17, 18, 20, 25];

fn layout(w: &DynamicWorld, i: usize, generation: u64) {
    let (position, block, team) = LAYOUT[i];
    let mut t = DynamicTile {
        position,
        team,
        block,
        generation,
        enabled: true,
        health: block_health(block),
        ..Default::default()
    };
    if block == 349 {
        assert!(turret::insert(&mut t, 3));
    }
    w.tiles.insert(position, t);
}

fn spawn(w: &DynamicWorld, data: &mut Vec<u8>) {
    for (i, (p, block, team)) in LAYOUT.into_iter().enumerate() {
        layout(w, i, i as u64 + 1);
        data.write_i(p).unwrap();
        data.write_s(block).unwrap();
        data.write_b(team).unwrap();
    }
    for i in 0..36usize {
        let kind = KINDS[i % KINDS.len()];
        let id = 700 + i as i32;
        let team = match i % 9 {
            0 | 1 | 7 => 2,
            2 | 4 | 5 | 8 => 1,
            3 => 3,
            _ => 0,
        };
        ubind_insert_unit(w, id, team, kind, 0.);
        let status = match i {
            3 | 4 | 18 => STATUS_BOSS,
            7 | 10 | 23 => STATUS_DISARMED,
            _ => -1,
        };
        let player = matches!(i, 5 | 16 | 21);
        {
            let mut u = w.enemies.get_mut(&id).unwrap();
            u.entity_class = unit_stats(kind).unwrap().entity_class;
            if status >= 0 {
                u.apply_status(status, 10000.);
                u.refresh_status_aggregate();
            }
            if player {
                u.authority = UnitAuthority::Player { player_id: id };
            }
        }
        w.register_unit_group(id);
        data.write_s(kind).unwrap();
        data.write_b(team).unwrap();
        data.write_s(status).unwrap();
        data.write_bool(player).unwrap();
    }
}

fn move_units(w: &DynamicWorld, tick: usize, data: &mut Vec<u8>) {
    for i in 0..36 {
        let mut u = w.enemies.get_mut(&(700 + i as i32)).unwrap();
        let edge = |step: usize| (step % 480).abs_diff(240) as f32 + 8.;
        u.x = edge(tick * (1 + i % 4) + i * 43);
        u.y = edge(tick * (1 + i % 3) + i * 79);
        // Exact score ties and the two effective ranges of a Duo.
        if i == 3 || i == 4 {
            u.x = 120.;
            u.y = 113.;
        }
        if i == 5 {
            u.x = 0.;
            u.y = [0., 16., 32., 72.][tick / 50 % 4];
        }
        u.elevation = [0., 0.0009, 0.001, 0.05, 0.09, 1.][(tick / 13 + i) % 6];
        u.health = (1 + ((tick / 9 + i * 7) % 71)) as f32;
        u.shield = ((tick + i * 3) % 10) as f32;
        for f in [u.x, u.y, u.elevation, u.health, u.shield] {
            data.write_f(f).unwrap();
        }
    }
}

fn program() -> String {
    let mut code = String::new();
    for (i, query) in FILTERS.iter().enumerate() {
        code += &format!("radar {query} source direction out{}\n", i * 2);
        code += &format!("uradar {query} 0 direction out{}\n", i * 2 + 1);
    }
    code
}

#[test]
fn radar_and_uradar_use_ranged_sources_teams_order_and_controller_clocks() {
    let source = program();
    let mut data = Vec::new();
    data.write_utf(&source).unwrap();
    let mut counts = [0usize; 4];
    for privileged in [false, true] {
        let (w, pos) = ubind_world(2);
        let view = WorldView {
            world: &w,
            processor_pos: pos,
            out: &NOOP,
        };
        let mut s = ExecutorState::new(compile(&source).unwrap(), vec![]);
        assert_eq!(s.program.instructions.len(), 28);
        assert!(s
            .program
            .instructions
            .iter()
            .all(|op| matches!(op, Instr::Radar(_))));
        s.privileged = privileged;
        let input = s.program.var_index("source").unwrap();
        let dir = s.program.var_index("direction").unwrap();
        let outputs: Vec<_> = (0..28)
            .map(|i| s.program.var_index(&format!("out{i}")).unwrap())
            .collect();
        data.write_bool(privileged).unwrap();
        spawn(&w, &mut data);
        for tick in 1..=780 {
            *w.game_state.simulation_time.write() = tick as f32;
            simulate_logic_control_leases(&w, 1.);
            let change = matches!(tick, 13 | 294 | 682);
            if change {
                layout(&w, 1, 1000 + tick as u64);
            }
            let index = [1, 2, 3, 4, 5, 6, 0, 1][tick / 46 % 8];
            let id = 700 + ((tick / 67) % 2) as i32;
            let order = [1., 0., -1.][tick / 17 % 3];
            let warmup = ((tick % 92).abs_diff(46) as f32) / 46.;
            let phase = (tick % 40) as f32 / 40.;
            {
                let mut t = w.tiles.get_mut(&LAYOUT[6].0).unwrap();
                t.transport_progress = warmup;
                t.output_liquid_amount = phase;
            }
            data.write_bool(change).unwrap();
            data.write_b(index as u8).unwrap();
            data.write_i(id).unwrap();
            for f in [order, warmup, phase] {
                data.write_f(f).unwrap();
            }
            move_units(&w, tick, &mut data);
            s.bound_unit = Some(id);
            s.vars[input] = LVar::new_obj("source", LObject::Building(LAYOUT[index].0));
            s.vars[dir] = LVar::new_num("direction", f64::from(order));
            s.run_tick(Some(&view), 28);
            for (i, &j) in outputs.iter().enumerate() {
                let v = &s.vars[j];
                assert!(v.isobj, "tick {tick} output {i}");
                let result = match v.objval {
                    LObject::Unit(id) => id,
                    LObject::Null => -1,
                    _ => panic!("unexpected radar output"),
                };
                data.write_i(result).unwrap();
                counts[0] += 1;
                counts[1 + i % 2] += usize::from(result >= 0);
            }
            for id in [700, 701] {
                let ttl = match w.enemies.get(&id).unwrap().authority {
                    UnitAuthority::Logic {
                        remaining_ticks, ..
                    } => remaining_ticks,
                    _ => -1.,
                };
                data.write_f(ttl).unwrap();
                counts[3] += usize::from(ttl == 600.);
            }
        }
    }
    assert_eq!(counts, [43680, 13074, 16388, 8]);
    if let Some(dir) = std::env::var_os("OXIDE_RADAR_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("radars.bin"), data).unwrap();
    }
}
