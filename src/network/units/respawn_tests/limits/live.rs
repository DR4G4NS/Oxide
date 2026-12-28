//! Compare additions before and after Core.app runs all posted removals.
//! IDs in a freshly spawned group differ across processes, so send their
//! insertion slots and check the order of both notifications and survivors.
use super::*;
use crate::network::{
    combat::enemy::spawn_wave_at,
    economy::team_unit_count,
    protocol::SPAWN_EFFECT_PACKET_ID,
    units::{reinforce, MapSpawnGroup},
};

#[derive(Default)]
struct Notices(RefCell<Vec<(u8, i32)>>);
impl FrameEmit for Notices {
    fn broadcast(&self, frame: Vec<u8>) {
        let packet = read_packet(&frame[2..]).unwrap();
        let id = match packet[0] {
            UNIT_CAP_DEATH_PACKET_ID => {
                assert_eq!(packet[1], 2);
                i32::from_be_bytes(packet[2..6].try_into().unwrap())
            }
            UNIT_DESTROY_PACKET_ID => i32::from_be_bytes(packet[1..5].try_into().unwrap()),
            SPAWN_EFFECT_PACKET_ID => 0,
            _ => return,
        };
        self.0.borrow_mut().push((packet[0], id));
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn scenario(data: &mut Vec<u8>, mode: u8, team: u8, path: u8, kind: i16) -> usize {
    let mut w = authority_world();
    w.floors.fill(33);
    let out = Notices::default();
    let cap = [0, 2, 7, 0, 1, 0, 0, 2][mode as usize];
    {
        let mut r = w.wave_rules.write();
        r.unit_cap = cap;
        r.unit_cap_variable = false;
        r.wave_team = 2;
        r.pvp = matches!(mode, 3 | 4);
        r.editor = mode == 5;
        r.disable_unit_cap = mode == 6;
        if mode == 7 {
            r.banned_units.push(kind);
        }
        r.damage_explosions = false;
        r.unit_crash_damage_multiplier = 0.;
        r.spawn_groups = vec![MapSpawnGroup {
            unit_type: kind,
            begin: 0,
            end: i32::MAX,
            spacing: 1,
            max: 40,
            scaling: 1000.,
            shields: 0.,
            shield_scaling: 0.,
            unit_amount: 5,
            spawn: -1,
            effect: -1,
            team: Some(team),
            items: vec![],
            payloads: vec![],
        }];
    }
    match path {
        0 => spawn_wave_at(&w, &out, 20., 20.),
        1 => {
            let id = spawn_unit_world(&w, 57, team, 160., 160., 113.).unwrap();
            kill_enemy(&w, &out, id);
        }
        2 => {
            core(&w, team, MAIN, 339);
            assert!(reinforce(&w, &out, team, 1));
        }
        _ => unreachable!(),
    }
    let before = w.active_unit_ids();
    assert_eq!(before.len(), if path == 2 { 1 } else { 5 });
    assert!(before
        .iter()
        .all(|id| w.enemies.get(id).unwrap().unit_type == kind));
    let slot = |id| before.iter().position(|&found| found == id).unwrap() as u8;
    data.write_b(mode).unwrap();
    data.write_b(team).unwrap();
    data.write_b(path).unwrap();
    data.write_s(kind).unwrap();
    data.write_i(cap).unwrap();
    data.write_b(before.len() as u8).unwrap();
    let admitted = team_unit_count(&w, team, kind);
    data.write_b(admitted as u8).unwrap();
    let n = w.game_state.extras.pending_cap_deaths.lock().len();
    assert_eq!(admitted + n, before.len());
    assert_eq!(limits::drain_cap_deaths(&w, &out), n > 0);
    assert!(!limits::drain_cap_deaths(&w, &out));
    let after = w.active_unit_ids();
    assert_eq!(after.len(), admitted);
    data.write_b(after.len() as u8).unwrap();
    for id in after {
        data.write_b(slot(id)).unwrap();
    }
    let calls = out.0.into_inner();
    assert_eq!(calls.len(), 2 * n + if path == 0 { 5 } else { 0 });
    data.write_b(calls.len() as u8).unwrap();
    for (packet, id) in calls {
        data.write_b(packet).unwrap();
        data.write_b(if packet == SPAWN_EFFECT_PACKET_ID {
            255
        } else {
            slot(id)
        })
        .unwrap();
    }
    data.write_i(w.game_state.game_stats.read().enemy_units_destroyed as i32)
        .unwrap();
    n
}

#[test]
fn live_additions_post_rejections_for_waves_children_and_reinforcements() {
    let mut data = Vec::new();
    let mut removed = 0;
    for mode in 0..8 {
        for team in [1, 2, 5, 6, 255] {
            for kind in [0, 15, 24, 56, 63] {
                removed += scenario(&mut data, mode, team, 0, kind);
            }
            removed += scenario(&mut data, mode, team, 1, 56);
            removed += scenario(&mut data, mode, team, 2, 35);
        }
    }
    assert_eq!(removed, 352);
    if let Some(dir) = std::env::var_os("OXIDE_LIVE_CAP_FIXTURES") {
        fs::write(PathBuf::from(dir).join("additions.bin"), data).unwrap();
    }
}
