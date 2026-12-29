use super::*;
use crate::{
    network::{
        combat::{aim, spawn_continuous_projectile},
        outbound::NOOP,
        units::{controller::write_unit_payload, mining::active_mine_tile},
        wire::encode::write_unit_sync,
    },
    state::weapons::{Armament, Command},
};

fn case(data: &mut Vec<u8>, kind: i16, trial: i32) {
    let mut w = erekir_test_world();
    let naval = crate::game::content::unit_movement(kind).naval;
    w.floors.fill(if naval { 21 } else { 33 });
    w.overlays[26 * 40 + 26] = 168;
    let mut oct = passenger_body(&w, 24, 1, 821, 72.).unwrap();
    oct.x = 208.;
    oct.y = 208.;
    let mut unit = passenger_body(&w, kind, 1, 822, 14.).unwrap();
    unit.x = 208.;
    unit.y = 208.;
    let id = unit.id;
    let mut weapons = Armament::new(kind);
    for (i, m) in weapons.mounts.iter_mut().enumerate() {
        let n = i as f32;
        m.reload = 4.5 + n;
        m.command = Command {
            aim: (307. + n, 324. - n),
            shoot: trial == 1 || (trial == 2 && i % 2 == 0),
            rotate: trial == 1 || (trial == 2 && i % 2 != 0),
        };
    }
    // Vela can board while its beam is live. Retiring a mount can
    // shorten a fresh beam or extend a beam already about to expire.
    let beam = if kind == 8 {
        spawn_continuous_projectile(&w, &NOOP, 1, -1, 18, 208., 208., 311., 208., 3., 90., 5.);
        let mut b = w.projectiles.iter_mut().next().unwrap();
        let key = *b.key();
        b.shooter_id = if trial == 2 { 821 } else { id };
        b.source_position = None;
        b.remaining_ticks = if trial == 0 { 78. } else { 5. };
        weapons.mounts[0].continuous = Some(key);
        Some(key)
    } else {
        None
    };
    w.weapon_aims.insert((false, id), (322., 360.));
    w.game_state.extras.weapons.insert(id, weapons);
    if (6..=7).contains(&kind) && trial != 1 {
        w.game_state
            .extras
            .builders
            .entry(id)
            .or_default()
            .prebuild
            .beam = Some((26 << 16) | 26);
    }
    for p in [oct, unit.clone()] {
        w.register_unit_group(p.id);
        w.enemies.insert(p.id, p);
    }
    let shooting = aim::firing(&w, &unit, None);
    let mine = active_mine_tile(&w, &unit, None);
    let seed = 5851 + i64::from(kind) * 19 + i64::from(trial);
    w.game_state.extras.destruction.lock().rand.set_seed(seed);
    payload::pickup_nearest(&w, 821, 1.2).unwrap_or_else(|| panic!("pickup {kind}"));
    let carrier = w.enemies.get(&821).unwrap().clone();
    let CarriedPayload::Unit(held) = &carrier.payloads[0] else {
        panic!()
    };
    assert!(!w.game_state.extras.weapons.contains_key(&id));
    assert!(!w.weapon_aims.contains_key(&(false, id)));
    let mut raw = Vec::new();
    write_unit_payload(&mut raw, held).unwrap();
    data.write_s(kind).unwrap();
    data.write_i(trial).unwrap();
    data.write_l(seed).unwrap();
    data.write_bool(shooting).unwrap();
    data.write_i(mine.unwrap_or(-1)).unwrap();
    if let Some(key) = beam {
        let remaining = w.projectiles.get(&key).unwrap().remaining_ticks;
        assert_eq!(remaining, if trial == 2 { 5. } else { 10. });
        data.write_f(remaining).unwrap();
    }
    data.write_i(raw.len() as i32).unwrap();
    data.extend(raw);
    for step in 1..=4 {
        let mut moving = w.enemies.get_mut(&821).unwrap();
        moving.x = 208. + step as f32;
        moving.y = 208. - step as f32;
        moving.rotation = 72. + step as f32;
        drop(moving);
        assert!(payload::flight::tick(&w, 1.));
        let current = w.enemies.get(&821).unwrap();
        let CarriedPayload::Unit(held) = &current.payloads[0] else {
            panic!()
        };
        let mut raw = Vec::new();
        write_unit_payload(&mut raw, held).unwrap();
        data.write_i(raw.len() as i32).unwrap();
        data.extend(raw);
    }
    let mut carrier = w.enemies.get(&821).unwrap().clone();
    // Land on the original clear tile.
    carrier.x = 208.;
    carrier.y = 208.;
    payload::drop_last(&w, &carrier).expect("release");
    let id = w.active_unit_ids().into_iter().find(|&i| i != 821).unwrap();
    let released = w.enemies.get(&id).unwrap().clone();
    let (x, y) = aim::focus(&w, id, None);
    assert_eq!((x, y), (322., 360.));
    assert_eq!(aim::firing(&w, &released, None), shooting);
    assert_eq!(active_mine_tile(&w, &released, None), mine);
    let mine = active_mine_tile(&w, &released, None);
    let mut sync = Vec::new();
    write_unit_sync(&mut sync, Some(&w), &released, x, y, mine, None).unwrap();
    data.write_i(sync.len() as i32).unwrap();
    data.extend(sync);
    let mounts = w.game_state.extras.weapons.get(&id).unwrap();
    for (i, mount) in mounts.mounts.iter().enumerate() {
        assert_eq!(mount.reload, 4.5 + i as f32);
        assert_eq!(mount.continuous, None);
        data.write_f(mount.reload).unwrap();
    }
}

#[test]
fn oct_keeps_passenger_controls_across_pickup_and_drop() {
    let mut data = Vec::new();
    for kind in [
        0, 1, 2, 3, 5, 6, 7, 8, 10, 11, 12, 13, 25, 30, 31, 38, 39, 43, 44, 45, 49,
    ] {
        for trial in 0..3 {
            case(&mut data, kind, trial)
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_DUMP_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("carried-controls.bin"),
            data,
        )
        .unwrap();
    }
}
