use super::*;
use crate::{
    game::{content::block_health, unit_types::unit_stats},
    network::{
        buildings::construction::block_footprint,
        codec::{read_tcp_packet, Writes},
        combat::advance_destruction,
        outbound::NOOP,
        protocol::LOGIC_EXPLOSION_PACKET_ID,
        units::StatusContainer,
        world::{DynamicTile, DynamicWorld},
    },
};

const WALLS: [(i32, i16, u8); 11] = [
    ((13 << 16) | 16, 217, 1),
    ((15 << 16) | 13, 216, 1),
    ((18 << 16) | 17, 217, 2),
    ((19 << 16) | 13, 216, 3),
    ((16 << 16) | 19, 217, 1),
    ((22 << 16) | 16, 217, 1),
    ((7 << 16) | 16, 216, 2),
    ((27 << 16) | 24, 217, 3),
    ((25 << 16) | 6, 216, 0),
    ((6 << 16) | 17, 216, 1),
    ((12 << 16) | 16, 216, 2),
];
const BODIES: [i16; 16] = [0, 3, 4, 1, 2, 11, 0, 6, 15, 7, 16, 9, 0, 13, 25, 1];

fn setup(w: &DynamicWorld, data: &mut Vec<u8>) {
    for (pos, block, team) in WALLS {
        w.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block,
                team,
                enabled: true,
                health: block_health(block),
                occupied: block_footprint(w, pos, block).unwrap(),
                ..Default::default()
            },
        );
        data.write_i(pos).unwrap();
        data.write_s(block).unwrap();
        data.write_b(team).unwrap();
    }
    for (i, kind) in BODIES.into_iter().enumerate() {
        let team = [1, 2, 3, 0][i % 4];
        let id = 711 + i as i32;
        ubind_insert_unit(w, id, team, kind, 0.);
        w.register_unit_group(id);
        let mut u = w.enemies.get_mut(&id).unwrap();
        u.entity_class = unit_stats(kind).unwrap().entity_class;
        u.refresh_status_aggregate();
        data.write_s(kind).unwrap();
        data.write_b(team).unwrap();
    }
}

fn reset(w: &DynamicWorld, case: usize, x: f32, y: f32, data: &mut Vec<u8>) {
    for (p, block, _) in WALLS {
        w.tiles.get_mut(&p).unwrap().health = block_health(block);
    }
    for (i, kind) in BODIES.into_iter().enumerate() {
        let mut u = w.enemies.get_mut(&(711 + i as i32)).unwrap();
        u.x = x + [
            0., 12., 18.125, -7., -13., 44., 0.5, 8., -13.75, 31., 12., 18., 53., -34., 0., 96.,
        ][i];
        u.y = y + [
            0., 0., -15., 16., 0., 9., -5., 18., -26., 0., 28., 14., 0., 31., -60., 0.,
        ][i];
        u.health = unit_stats(kind).unwrap().health;
        u.elevation = [0., 0., 0.001, 0.0009, 0.05, 1., 0.09, 1.][(i + case / 3) % 8];
        u.shield = [0., 3., 0., 40., 7.][(case + i) % 5];
        u.velocity_x = (i % 4) as f32 * 0.03125;
        u.velocity_y = -((i % 3) as f32) * 0.25;
        for f in [u.x, u.y, u.elevation, u.shield, u.velocity_x, u.velocity_y] {
            data.write_f(f).unwrap();
        }
    }
}

fn record_tiles(w: &DynamicWorld, data: &mut Vec<u8>) -> usize {
    let mut count = 0;
    for (key, block, _) in WALLS {
        let health = w.tiles.get(&key).unwrap().health;
        count += usize::from(health < block_health(block));
        data.write_f(health).unwrap();
    }
    count
}

#[test]
fn logic_explosions_keep_team_masks_scaled_armor_impulses_tile_delay_and_effect_calls() {
    let w = logic_test_world("detonations");
    let view = WorldView {
        world: &w,
        processor_pos: 0,
        out: &NOOP,
    };
    let code = "explosion side px py dist amount sky land full fx";
    let mut s = ExecutorState::new(compile(code).unwrap(), vec![]);
    assert!(matches!(s.program.instructions[0], Instr::Explosion(_)));
    s.privileged = true;
    let mut counts = [0usize; 5];
    let mut data = Vec::new();
    data.write_utf(code).unwrap();
    setup(&w, &mut data);
    for case in 0..384usize {
        let (x, y) = [(16., 16.), (13.375, 16.5), (15.5, 13.), (19., 16.875)][case / 24 % 4];
        let radius = [0., 1., 2.25, 4., 5.875, 9., 24., 130.][case / 3 % 8];
        let team = [1, 2, 3, -1][case / 96];
        let amount = [7.5, 16., 27.75][case % 3];
        let flags = [
            case % 3 != 1,
            case % 3 != 0,
            (case / 2) % 2 == 0,
            case % 5 == 0,
        ];
        reset(&w, case, x * 8., y * 8., &mut data);
        let idx = s.program.var_index("side").unwrap();
        s.vars[idx] = if team < 0 {
            LVar::new_obj("side", LObject::Null)
        } else {
            LVar::new_obj("side", LObject::Team(team as u8))
        };
        data.write_s(team).unwrap();
        for (name, f) in [("px", x), ("py", y), ("dist", radius), ("amount", amount)] {
            s.vars[s.program.var_index(name).unwrap()] = LVar::new_num(name, f64::from(f));
            data.write_f(f).unwrap();
        }
        for (name, flag) in ["sky", "land", "full", "fx"].into_iter().zip(flags) {
            s.vars[s.program.var_index(name).unwrap()] = LVar::new_num(name, f64::from(flag));
            data.write_bool(flag).unwrap();
        }
        s.run_tick(Some(&view), 1);
        let calls = w.game_state.extras.take_calls();
        assert_eq!(calls.len(), 1);
        let body = read_tcp_packet(calls[0].as_slice()).unwrap();
        assert_eq!(body[0], LOGIC_EXPLOSION_PACKET_ID);
        assert_eq!(body.len(), 22);
        data.extend_from_slice(&body[1..]);
        for (i, kind) in BODIES.into_iter().enumerate() {
            let u = w.enemies.get(&(711 + i as i32)).unwrap();
            counts[0] += 1;
            counts[1] += usize::from(u.health < unit_stats(kind).unwrap().health);
            for f in [u.health, u.shield, u.velocity_x, u.velocity_y] {
                data.write_f(f).unwrap();
            }
        }
        let before = record_tiles(&w, &mut data);
        advance_destruction(&w, &NOOP, 1.);
        let after = record_tiles(&w, &mut data);
        if !flags[1] {
            assert_eq!((before, after), (0, 0));
        }
        if !flags[2] {
            assert_eq!(before, 0);
        }
        counts[2] += before;
        counts[3] += after - before;
        counts[4] += usize::from(flags[3]);
    }
    assert_eq!(counts, [6144, 1099, 424, 290, 77]);
    if let Some(dir) = std::env::var_os("OXIDE_DETONATION_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("detonations.bin"), data).unwrap();
    }
}
