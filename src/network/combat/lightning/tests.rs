//! The line can turn at a unit that is ineligible for the damage pulse.
//! Equal distances exercise team order, group order and leaf splits.
use super::{bullet_collision, bullet_stats, target, Chain, Owner};
use crate::{
    compat_target::SimulationVersion,
    network::{
        codec::Writes,
        combat::{destruction, simulate_projectiles, tests},
        outbound::NOOP,
        units::StatusContainer,
    },
};

#[test]
fn lightning_ties_follow_team_trees_and_deal_damage_at_each_turn() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut damaged = 0;
        for kind in [0i16, 10, 26, 181] {
            for layout in 0..6 {
                for shift in 0..8 {
                    let (mut w, _) = tests::test_world();
                    w.game_state.simulation_version = version;
                    *w.game_state.core_health.write() = 0.;
                    *w.game_state.simulation_time.write() = 240.;
                    w.game_state.extras.destruction.lock().rand.set_seed(317);
                    let n = if layout == 0 { 4 } else { 16 };
                    let origin = if layout == 2 { 118. } else { 160. };
                    data.write_s(kind).unwrap();
                    data.write_f(origin).unwrap();
                    data.write_b(n).unwrap();
                    for j in 0..n {
                        let i = (j * 5 + shift) % n;
                        // Fixed spatial arrangement, with ascending and reversed IDs.
                        let mut u = tests::enemy_unit(
                            100 + i32::from(if shift % 2 == 0 { i } else { n - 1 - i }),
                        );
                        let pos = |side: u8| {
                            if n == 4 {
                                (f32::from(side) - 0.5) * 20.
                            } else {
                                (f32::from(side) - 1.5) * 10.
                            }
                        };
                        let width = if n == 4 { 2 } else { 4 };
                        u.x = origin + pos(i % width);
                        u.y = origin + pos(i / width);
                        if layout == 3 {
                            u.team = [3, 2, 5, 1][usize::from(i % 4)];
                        }
                        if layout >= 4 && i % 3 != 0 {
                            u.unit_type = 15;
                            u.elevation = if i % 3 == 1 { 1. } else { 0.05 };
                        }
                        StatusContainer::refresh_status_aggregate(&mut u);
                        u.shield = 5.;
                        u.health = 1000.;
                        data.write_i(u.id).unwrap();
                        data.write_s(u.unit_type).unwrap();
                        data.write_b(u.team).unwrap();
                        for value in [u.x, u.y, u.elevation] {
                            data.write_f(value).unwrap();
                        }
                        w.register_unit_group(u.id);
                        w.enemies.insert(u.id, u);
                    }
                    crate::network::units::collision::sample_motion(&w, 1.);
                    let ids = w.active_unit_ids();
                    // Move the bodies after team indexing to change current
                    // hitboxes without changing their parent quadrants.
                    for &id in &ids {
                        let mut u = w.enemies.get_mut(&id).unwrap();
                        if layout == 5 {
                            u.x = 320. - u.x;
                        }
                        data.write_f(u.x).unwrap();
                    }
                    let mut arc = Chain::neutral(1, 16., 24);
                    if kind != 0 {
                        let c = bullet_collision(kind);
                        let b = bullet_stats(kind).unwrap();
                        arc = Chain {
                            owner: Owner::team(1),
                            bullet: b.lightning_type,
                            target: target(c.air, c.ground),
                            pierce_cap: b.pierce_cap,
                            ..arc
                        };
                    }
                    arc.create(&w, &NOOP, (origin, origin), 43.);
                    let mut shots: Vec<_> = w
                        .projectiles
                        .iter()
                        .map(|p| (*p.key(), p.bullet_id, p.source_x, p.source_y, p.damage))
                        .collect();
                    shots.sort_by_key(|p| p.0);
                    assert_eq!(shots.len(), 12);
                    if layout == 0 && kind == 0 {
                        let first = w.enemies.get(&ids[0]).unwrap();
                        assert_eq!((shots[1].2, shots[1].3), (first.x, first.y));
                    }
                    for (_, bullet, x, y, damage) in shots {
                        data.write_s(bullet).unwrap();
                        for value in [x, y, damage] {
                            data.write_f(value).unwrap();
                        }
                    }
                    for t in 1..=5 {
                        *w.game_state.simulation_time.write() = (240 + t) as f32;
                        if t > 1 {
                            crate::network::units::collision::sample_motion(&w, 1.);
                        }
                        destruction::begin_unit_frame(&w, &NOOP, 1.);
                        simulate_projectiles(&w, &NOOP, 1.);
                        for &id in &ids {
                            let u = w.enemies.get(&id).unwrap();
                            data.write_f(u.shield).unwrap();
                            data.write_f(u.health).unwrap();
                            damaged += usize::from(t == 5 && u.health < 1000.);
                        }
                        data.write_i(w.projectiles.len() as i32).unwrap();
                    }
                }
            }
        }
        assert_eq!(damaged, 957, "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("lightning-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
