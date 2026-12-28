//! Possession is allowed during the respawn delay. It is still subject
//! to the team, authority, privilege, action-filter and rules checks.
use super::*;
use crate::{
    network::{
        buildings::construction::block_footprint,
        simulation::simulate_all_unit_statuses,
        wire::{unit_control::is_controllable_block, unit_control::possession},
        world::{SessionPlayer, UnitAuthority},
    },
    state::administration::{ActionType, Administration},
};
use std::sync::{atomic::AtomicUsize, Arc};

#[derive(Default)]
struct Deferred(RefCell<Vec<u8>>);
impl FrameEmit for Deferred {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().extend_from_slice(&frame[2..]);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn possession_resolves_null_occupied_and_privileged_references_before_forwarding() {
    let mut data = Vec::new();
    for block in 0..447 {
        data.write_b(is_controllable_block(block) as u8).unwrap();
    }
    let admin = Administration::with_file("target/test-pilot/missing.json".into());
    let visits = Arc::new(AtomicUsize::new(0));
    let counter = visits.clone();
    admin.add_action_filter(Arc::new(move |action| {
        assert_eq!(action.action_type, ActionType::Control);
        counter.fetch_add(1, Ordering::Relaxed);
        !action.player_uuid.starts_with("denied-")
    }));
    let mut rows = 0;
    for kind in (0..70).filter(|&k| !matches!(k, 61 | 64 | 69)) {
        for mode in 0..9 {
            trace(&mut data, &admin, &visits, kind, mode);
            rows += 1;
        }
    }
    for block in (0..447).filter(|&b| is_controllable_block(b)) {
        for mode in 0..8 {
            trace(&mut data, &admin, &visits, block, mode);
            rows += 1;
        }
    }
    // Explicit null, a stale unit, a missing building, a block without
    // a proxy unit, and the actor's own live core ship.
    for kind in -5..0 {
        for mode in [0, 1, 3, 4, 7] {
            trace(&mut data, &admin, &visits, kind, mode);
            rows += 1;
        }
    }
    assert_eq!(rows, 860);
    if let Some(dir) = std::env::var_os("OXIDE_POSSESSION_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("possession.bin"), data).unwrap();
    }
}

fn trace(data: &mut Vec<u8>, admin: &Administration, visits: &AtomicUsize, kind: i16, mode: u8) {
    let mut w = authority_world();
    w.floors.fill(33);
    w.wave_rules.write().possession_allowed = mode != 3;
    core(&w, 1, MAIN, 341);
    let mut p = session(1);
    p.uuid = if mode == 4 {
        format!("denied-{kind}")
    } else {
        format!("pilot-{kind}-{mode}")
    };
    p.x = 80.;
    p.y = 80.;
    let avatar = p.unit_id;
    register_pilot(&w, &p, 1, 35);
    {
        let mut s = w.players.get_mut(&avatar).unwrap();
        s.x = p.x;
        s.y = p.y;
        if mode == 1 {
            s.dead = true;
            s.health = 0.;
            s.respawn_timer = 22.;
        }
    }
    w.player_sessions.insert(avatar, p.clone());
    let source = if mode == 7 && !(0..70).contains(&kind) {
        let id = spawn_unit_world(&w, 15, 1, 80., 80., 0.).unwrap();
        apply_unit_control(&w, &mut p, 2, id).unwrap();
        id
    } else {
        0
    };
    let (tag, id) = reference(&w, &p, kind, mode);
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    data.write_i(avatar).unwrap();
    data.write_i(source).unwrap();
    data.write_b(tag).unwrap();
    data.write_i(id).unwrap();
    visits.store(0, Ordering::Relaxed);
    let transfer = possession::request(&w, admin, &mut p, tag, id).unwrap();
    data.write_b(visits.load(Ordering::Relaxed) as u8).unwrap();
    let mut out = Vec::new();
    if let Some(transfer) = transfer {
        if let Some(frame) = transfer.retire {
            out.extend_from_slice(&frame[2..]);
        }
        out.extend_from_slice(&transfer.forward[2..]);
    }
    data.write_s(out.len() as i16).unwrap();
    data.extend(out);
    let combat = w.players.get(&avatar).unwrap().clone();
    let current = if combat.dead {
        -1
    } else {
        match p.controlled_unit {
            ControlledUnit::Core => avatar,
            ControlledUnit::Building(pos) => pos,
            ControlledUnit::Standard(id) => id,
        }
    };
    data.write_i(current).unwrap();
    data.write_s(p.docked_type.unwrap_or(-1)).unwrap();
    let orphan = w.enemies.contains_key(&avatar);
    data.write_b((orphan || current == avatar) as u8).unwrap();
    let pending = Deferred::default();
    if orphan {
        assert!(simulate_all_unit_statuses(&w, &pending, 1.));
        assert!(!w.enemies.contains_key(&avatar));
    }
    let tail = pending.0.into_inner();
    data.write_s(tail.len() as i16).unwrap();
    data.extend(tail);
    if current > 0 && current != avatar {
        assert!(!combat.dead && combat.health > 0.);
        assert!(crate::network::combat::avatar::body(&w, avatar).is_none());
        let spawns = Spawns::default();
        simulate_player_combat(&w, &spawns, 120.);
        assert!(spawns.0.into_inner().is_empty());
        assert_eq!(
            p.controlled_unit,
            w.player_sessions.get(&avatar).unwrap().controlled_unit
        );
    }
}

fn reference(w: &DynamicWorld, p: &SessionPlayer, kind: i16, mode: u8) -> (u8, i32) {
    let team = if mode == 2 { 2 } else { 1 };
    match kind {
        -1 => (0, 42),
        -2 => (2, 123456),
        -3 => (1, SITE),
        -5 => (2, p.unit_id),
        -4 | 252.. => {
            let block = if kind == -4 { 270 } else { kind };
            let occupied = block_footprint(w, SITE, block).unwrap();
            let pos = if mode == 6 { occupied[0] } else { SITE };
            for &cell in &occupied {
                w.tile_footprint.insert(cell, SITE);
            }
            w.tiles.insert(
                SITE,
                DynamicTile {
                    position: SITE,
                    block,
                    team,
                    health: 100.,
                    occupied,
                    ..Default::default()
                },
            );
            if mode == 5 {
                let mut another = session(2);
                another.controlled_unit = ControlledUnit::Building(SITE);
                w.player_sessions.insert(another.unit_id, another);
            }
            (1, pos)
        }
        _ => {
            let id = spawn_unit_world(w, kind, team, 160., 168., 0.).unwrap();
            if mode >= 7 {
                w.tiles.insert(
                    SECOND,
                    DynamicTile {
                        position: SECOND,
                        block: if mode == 7 { 432 } else { 443 },
                        team: 1,
                        generation: 10,
                        health: 100.,
                        ..Default::default()
                    },
                );
            }
            let mut unit = w.enemies.get_mut(&id).unwrap();
            match mode {
                5 => unit.authority = UnitAuthority::Player { player_id: 2 },
                6 => unit.health = 0.,
                7 | 8 => {
                    unit.authority = UnitAuthority::Logic {
                        processor_pos: SECOND,
                        processor_generation: 10,
                        remaining_ticks: 80.,
                    }
                }
                _ => {}
            }
            (2, id)
        }
    }
}
