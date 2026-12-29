//! Exercise the periodic encoder via the same spawn path used by the game.
//! Compare fresh records and the state subsequently exposed to MLog.
use super::*;
use crate::network::wire::encode::encode_enemy_entity_snapshots;

#[test]
fn first_periodic_pose_uses_only_the_new_controllers_actual_aim() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut records = 0;
        for (mode, team) in [(0, 1), (1, 2), (2, 2), (3, 2)] {
            for kind in 0..UNIT_COUNT as i16 {
                let mut world = authority_world();
                world.game_state.simulation_version = version;
                {
                    let mut rules = world.wave_rules.write();
                    rules.pvp = mode == 2;
                    rules.team_rules.entry(team).or_default().rts_ai = mode == 3;
                }
                let id = spawn_unit_world(&world, kind, team, 96., 207., 137.).unwrap();
                data.write_b(mode).unwrap();
                data.write_s(kind).unwrap();
                data.write_b(team).unwrap();
                records += 1;
                let packets = encode_enemy_entity_snapshots(&world).unwrap();
                let unit = world.enemies.get(&id).unwrap().clone();
                if unit.block_unit() {
                    assert!(matches!(kind, 61 | 69));
                    assert!(packets.is_empty());
                    data.write_s(0).unwrap();
                    continue;
                }
                assert_eq!(packets.len(), 1, "missing snapshot for {kind}");
                let packet = &packets[0];
                let at = 4 + 5 + 1 + 4 * usize::from(unit_stats(kind).unwrap().abilities);
                assert_eq!(
                    packet[at..at + 8],
                    [0; 8],
                    "premature aim for {kind} mode {mode}"
                );
                assert_eq!(packet[..2], 1i16.to_be_bytes());
                assert_eq!(packet[4..8], id.to_be_bytes());
                data.extend_from_slice(&packet[2..]);
            }
        }
        assert_eq!(records, 280);
        if let Some(dir) = std::env::var_os("OXIDE_CLIENT_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("first-sync-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

pub(super) fn check_sensors(world: &DynamicWorld, id: i32, firing: bool, point: (f32, f32)) {
    use crate::logic::{LAccess, SensorValue, WorldView};
    let view = WorldView {
        world,
        processor_pos: 0,
        out: &NOOP,
    };
    for (field, expected) in [
        (LAccess::Shooting, f64::from(firing)),
        (LAccess::ShootX, f64::from(point.0 / 8.)),
        (LAccess::ShootY, f64::from(point.1 / 8.)),
    ] {
        assert_eq!(
            view.unit_sensor(id, field),
            SensorValue::Num(expected),
            "unit {id}, {field:?}"
        );
    }
}

/// Sample the first two unit updates and a pair of frames each second.
pub(in crate::network::units) fn write_pose(
    data: &mut Vec<u8>,
    world: &DynamicWorld,
    u: &EnemyUnit,
    tick: i32,
) {
    if tick > 2 && tick % 30 != 0 {
        return;
    }
    let mut bytes = Vec::new();
    let mine = crate::network::units::mining::active_mine_tile(world, u, None);
    crate::network::wire::encode::write_unit_sync(&mut bytes, Some(world), u, 0., 0., mine, None)
        .unwrap();
    data.write_s(i16::try_from(bytes.len()).unwrap()).unwrap();
    data.extend_from_slice(&bytes);
}

/// The isolated controller traces have no general projectile or support
/// pass. Complete the timed shields and the autonomous plasma weapons at
/// their normal boundaries, independently of the main target.
pub(in crate::network::units) fn finish(world: &DynamicWorld, id: i32, kind: i16) {
    if crate::game::abilities::field(kind, crate::game::abilities::SHIELD).is_some() {
        crate::network::combat::abilities::finish_turn(world, &NOOP, id, 1.);
    }
    if kind == 34 {
        mounts::plasma::update(world, &NOOP, 1.);
    }
}
