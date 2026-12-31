//! Lose a possessed building or unit in PvP. Compare the empty player,
//! changes to the team core list, spawn RPC and the replacement's guns.
use super::{
    authority_tests::{authority_world, session},
    spawn_unit_world,
};
use crate::network::{
    buildings::placement::remove_building_from_world,
    codec::{read_packet, Writes},
    combat::{kill_enemy, simulate_player_combat},
    outbound::{FrameEmit, NOOP},
    protocol::PLAYER_SPAWN_PACKET_ID,
    wire::{
        encode::write_player_body,
        unit_control::{apply_unit_control, best_core_position_for_team},
    },
    world::{
        register_team_core, unregister_team_core, ControlledUnit, DynamicTile, DynamicWorld,
        PlayerCombatState, TeamCore,
    },
};
use std::{cell::RefCell, sync::atomic::Ordering};

const MAIN: i32 = (8 << 16) | 8;
const SECOND: i32 = (29 << 16) | 28;
const SITE: i32 = (20 << 16) | 21;
const STEPS: i32 = 420;

#[derive(Default)]
struct Spawns(RefCell<Vec<(i32, i32)>>);
impl FrameEmit for Spawns {
    fn broadcast(&self, frame: Vec<u8>) {
        let packet = read_packet(&frame[2..]).unwrap();
        if packet[0] == PLAYER_SPAWN_PACKET_ID {
            assert_eq!(packet.len(), 9);
            self.0.borrow_mut().push((
                i32::from_be_bytes(packet[1..5].try_into().unwrap()),
                i32::from_be_bytes(packet[5..9].try_into().unwrap()),
            ));
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}
fn core(world: &DynamicWorld, team: u8, position: i32, block: i16) {
    register_team_core(
        world,
        team,
        TeamCore {
            position,
            block,
            health: 6000.,
            max_health: 6000.,
        },
    );
}

#[test]
fn respawn_waits_for_the_pilots_own_core_and_releases_replaced_blocks() {
    let mut trace = Vec::new();
    let mut counts = [0usize; 6];
    for team in [1, 5] {
        for block in 339..=344 {
            for mode in 0..10 {
                run(&mut trace, &mut counts, team, block, mode);
            }
        }
    }
    assert_eq!(counts, [50400, 72, 120, 13948, 24, 8592]);
    if let Some(dir) = std::env::var_os("OXIDE_RESPAWN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("respawn.bin"), trace).unwrap();
    }
}

mod docking;
mod possession;
mod selection;
mod teams;

fn register_pilot(
    world: &DynamicWorld,
    actor: &crate::network::world::SessionPlayer,
    team: u8,
    kind: i16,
) {
    let old = actor.unit_id;
    world.players.insert(
        old,
        PlayerCombatState {
            core_kind: Some(kind),
            flag: 3.,
            payloads: vec![],
            uuid: actor.uuid.clone(),
            player_id: actor.id,
            unit_id: old,
            x: 0.,
            y: 0.,
            health: 150.,
            shield: 2.,
            status_effect: -1,
            status_duration: 0.,
            statuses: vec![],
            dead: false,
            respawn_timer: 0.,
            team,
        },
    );
}

fn run(data: &mut Vec<u8>, counts: &mut [usize; 6], team: u8, block: i16, mode: usize) {
    let mut world = authority_world();
    world.floors.fill(33);
    let fixture = [349, 266, 350, 355, -1, 252, -1, 358, 349, 355][mode];
    let extra = match mode {
        3 => 339,
        4 => block,
        6 => 344,
        7 => 341,
        _ => 0,
    };
    let delta = [1., 0.5, 1.5][(block as usize + mode) % 3];
    let env = match mode {
        2 => 0,
        6 => 17,
        _ => 1,
    };
    {
        let mut r = world.wave_rules.write();
        r.waves_enabled = false;
        r.pvp = true;
        r.env = env;
    }
    data.write_b(team).unwrap();
    data.write_s(block).unwrap();
    data.write_b(mode as u8).unwrap();
    data.write_s(fixture).unwrap();
    data.write_s(extra).unwrap();
    data.write_i(env).unwrap();
    data.write_f(delta).unwrap();
    // A surviving enemy core never supplies the replacement.
    core(&world, 2, (33 << 16) | 6, 341);
    if mode != 1 {
        core(&world, team, MAIN, block);
    }
    if extra != 0 {
        core(&world, team, SECOND, extra);
    }
    let mut actor = session(1);
    actor.color = -1;
    actor.name = "pilot".into();
    let mut old = actor.unit_id;
    world.next_player_unit_id.store(old, Ordering::Relaxed);
    register_pilot(&world, &actor, team, 35);
    let tower = DynamicTile {
        position: SITE,
        team,
        health: 300.,
        block: fixture,
        occupied: vec![SITE],
        ..Default::default()
    };
    let controlled = if fixture < 0 {
        let id = spawn_unit_world(&world, 0, team, 160., 168., 0.).unwrap();
        apply_unit_control(&world, &mut actor, 2, id).unwrap();
        ControlledUnit::Standard(id)
    } else {
        if matches!(mode, 1 | 3) {
            world.base_buildings.insert(
                SITE,
                crate::network::world::BaseBuildingState {
                    position: SITE,
                    team,
                    health: 300.,
                    block: fixture,
                    occupied: vec![SITE],
                    inventory: vec![],
                },
            );
        } else {
            world.tiles.insert(SITE, tower.clone());
        }
        apply_unit_control(&world, &mut actor, 1, SITE).unwrap();
        ControlledUnit::Building(SITE)
    };
    assert_eq!(actor.controlled_unit, controlled);
    actor.shooting = true;
    actor.weapon_aim = Some((190., 150.));
    actor.carried_item = 0;
    actor.carried_amount = 2;
    world.player_sessions.insert(old, actor.clone());
    if mode >= 8 {
        use crate::network::wire::encode::encode_player_disconnect_frames;
        unregister_team_core(&world, team, MAIN).unwrap();
        // Losing the core leaves the controller intact until the pilot exits.
        assert_eq!(
            super::controller::controlling_player_for_building(&world, SITE),
            Some(actor.id)
        );
        let mut bytes = Vec::new();
        write_player_body(&mut bytes, &actor, team, 150., (actor.x, actor.y), false).unwrap();
        data.write_s(bytes.len() as i16).unwrap();
        data.extend(bytes);
        let frames = encode_player_disconnect_frames(&actor, &world).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(
            read_packet(&frames[0][2..]).unwrap()[0],
            crate::network::protocol::PLAYER_DISCONNECT_PACKET_ID
        );
        world.player_sessions.remove(&old);
        assert!(super::controller::controlling_player_for_building(&world, SITE).is_none());
        let (_, mut profile) = world.players.remove(&old).unwrap();
        actor = session(2);
        actor.uuid = profile.uuid.clone();
        actor.name = "pilot".into();
        actor.color = -1;
        actor.building = false;
        old = actor.unit_id;
        profile.unit_id = old;
        profile.player_id = actor.id;
        world.next_player_unit_id.store(old + 1, Ordering::Relaxed);
        if mode == 8 {
            super::respawn::join_without_core(&mut profile);
        }
        world
            .player_profiles
            .insert(profile.uuid.clone(), profile.clone());
        world.players.insert(old, profile);
        // Also cover a core disappearing while NetworkIO is still loading.
        super::respawn::confirm_join(&world, &actor);
        let profile = world.players.get(&old).unwrap().clone();
        assert!(profile.dead);
        assert_eq!((profile.shield, profile.health, profile.flag), (0., 0., 0.));
        assert_eq!(
            encode_player_disconnect_frames(&actor, &world)
                .unwrap()
                .len(),
            1
        );
        world.player_sessions.insert(old, actor.clone());
    } else if let ControlledUnit::Standard(id) = controlled {
        kill_enemy(&world, &NOOP, id);
    } else {
        if matches!(mode, 0 | 7) {
            remove_building_from_world(&world, SITE).unwrap();
        } else {
            use crate::network::combat::damage_building;
            assert_eq!(damage_building(&world, SITE, 10.), Some((false, 290.)));
            assert_eq!(
                super::controller::controlling_player_for_building(&world, SITE),
                Some(actor.id)
            );
            assert_eq!(damage_building(&world, SITE, 10_000.), Some((true, 0.)));
        }
        world.tiles.insert(SITE, tower);
        assert!(super::controller::controlling_player_for_building(&world, SITE).is_none());
        counts[1] += 1;
    }
    let out = Spawns::default();
    let mut replaced = false;
    let mut id = old;
    for step in 1..=STEPS {
        match (mode, step) {
            (1 | 8 | 9, 76) | (5, 111) => core(&world, team, MAIN, block),
            (2, 146) => world.wave_rules.write().env = 1,
            (4, 10) => {
                unregister_team_core(&world, team, SECOND);
            }
            (5, 17) => {
                unregister_team_core(&world, team, MAIN);
            }
            _ => {}
        }
        let current = world.players.get(&id).unwrap().clone();
        let best = best_core_position_for_team(&world, team, current.x, current.y);
        data.write_i(best.unwrap_or(-1)).unwrap();
        simulate_player_combat(&world, &out, delta);
        let new = world.player_profiles.get(&actor.uuid).unwrap().clone();
        let spawned = id != new.unit_id;
        if spawned {
            assert!(!replaced);
            assert!(!world.players.contains_key(&old));
            assert!(!world.player_sessions.contains_key(&old));
            assert_eq!(out.0.borrow().as_slice(), &[(best.unwrap(), actor.id)]);
            replaced = true;
            id = new.unit_id;
            counts[2] += 1;
            if best == Some(SECOND) {
                counts[4] += 1;
            }
        }
        let pilot = world.player_sessions.get(&id).unwrap().clone();
        assert_eq!(pilot.controlled_unit, ControlledUnit::Core);
        assert_eq!((pilot.carried_item, pilot.carried_amount), (-1, 0));
        assert!(!pilot.shooting && pilot.weapon_aim.is_none());
        assert_eq!(pilot.building, !new.dead);
        assert_eq!(new.dead, !replaced);
        assert_eq!(new.team, team);
        data.write_bool(spawned).unwrap();
        data.write_bool(new.dead).unwrap();
        data.write_f(if new.dead {
            60. - new.respawn_timer
        } else {
            0.
        })
        .unwrap();
        if new.dead {
            counts[3] += 1;
        }
        if spawned {
            data.write_i(id).unwrap();
            data.write_bool(pilot.building).unwrap();
            data.write_s(new.core_kind.unwrap()).unwrap();
            for value in [
                new.x,
                new.y,
                new.health,
                pilot.rotation,
                pilot.velocity_x,
                pilot.velocity_y,
            ] {
                data.write_f(value).unwrap();
            }
            if mode >= 8 {
                assert_eq!(world.players.len(), 1);
                assert_eq!(world.player_sessions.len(), 1);
                assert_eq!(
                    crate::network::wire::encode::encode_player_disconnect_frames(&pilot, &world)
                        .unwrap()
                        .len(),
                    2
                );
            }
            let guns = world.game_state.extras.weapons.get(&id).unwrap();
            data.write_b(guns.mounts.len() as u8).unwrap();
            for m in &guns.mounts {
                data.write_f(m.reload).unwrap();
            }
        }
        if step % 6 == 0 || spawned || step == 1 {
            let mut bytes = Vec::new();
            write_player_body(&mut bytes, &pilot, team, new.health, (new.x, new.y), false).unwrap();
            data.write_s(bytes.len() as i16).unwrap();
            data.extend(bytes);
            counts[5] += 1;
        }
        counts[0] += 1;
    }
    assert!(replaced);
}
mod joining;
mod limits;
mod origins;
mod reload;
