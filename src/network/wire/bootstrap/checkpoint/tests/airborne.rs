//! The native packet contains a factory's passenger. A JSON checkpoint
//! also records when that passenger already refers to a live output.
use super::*;
use crate::network::{
    buildings::payload_production::fresh_build,
    economy::{payload::flight, team_unit_count},
    units::spawn_unit_world,
    wire::{persistence::tile_tests::restarted, tile_config::factory_plan_config},
    world::{CarriedBuildPayload, CarriedPayload},
};

fn cargo(w: &DynamicWorld, id: i32) -> CarriedBuildPayload {
    let CarriedPayload::Build(p) = w.enemies.get(&id).unwrap().payloads[0].clone() else {
        panic!()
    };
    p
}

fn build(w: &DynamicWorld) -> i32 {
    {
        let mut r = w.wave_rules.write();
        r.unit_payload_update = true;
        r.unit_cap_variable = false;
        r.unit_cap = 1;
    }
    let mut machine = fresh_build(w, 1, 378).unwrap();
    let CarriedPayload::Build(b) = &mut machine else {
        panic!()
    };
    b.sync.clear();
    b.tile.production_progress = 896.;
    b.tile.config = factory_plan_config(0);
    b.tile.inventory = vec![(9, 15)];
    let id = spawn_unit_world(w, 24, 1, 128., 128., 0.).unwrap();
    let battery = fresh_build(w, 1, 410).unwrap();
    w.enemies.get_mut(&id).unwrap().payloads = vec![machine, battery];
    id
}

fn product(w: &DynamicWorld, id: i32) -> i32 {
    let p = cargo(w, id);
    let CarriedPayload::Unit(ref u) = *p.tile.payload.unwrap() else {
        panic!()
    };
    assert_eq!(u.unit_type, 15);
    u.id
}

#[test]
fn airborne_factory_keeps_one_output_across_checkpoints_cap_changes_and_placement() {
    let empty =
        std::path::PathBuf::from(format!("target/blank-factory-{}.json", std::process::id()));
    let map = source("[]");
    let w = boot(&empty, &map);
    let id = build(&w);
    for _ in 0..10 {
        flight::tick(&w, 1.);
    }
    assert_eq!(w.enemies.len(), 1);
    let original = product(&w, id);
    let native = msav_roundtrip::save_msav_world(&w).unwrap();
    let saved = boot(&empty, &native);
    let json = restarted(&w, "flying factory", &map);
    assert_eq!(product(&json, id), original);
    let before = cargo(&w, id).tile.payload_accum;
    for (world, source) in [(&w, &map), (&saved, &native), (&json, &map)] {
        assert_eq!(world.enemies.len(), 1);
        let progress = cargo(world, id).tile.payload_accum;
        assert_eq!(progress, before);
        let other = spawn_unit_world(world, 0, 1, 160., 160., 0.).unwrap();
        for _ in 0..20 {
            flight::tick(world, 1.);
        }
        let released = product(world, id);
        assert_ne!(released, other);
        assert_eq!(world.enemies.get(&other).unwrap().unit_type, 0);
        assert_eq!(world.enemies.get(&released).unwrap().unit_type, 15);
        assert_eq!(team_unit_count(world, 1, 15), 1);
        let copy = msav_roundtrip::save_msav_world(world).unwrap();
        let cold = boot(&empty, &copy);
        assert_eq!(team_unit_count(&cold, 1, 15), 1);
        assert_ne!(product(&cold, id), released);
        for _ in 0..3 {
            flight::tick(&cold, 1.);
        }
        assert_eq!(team_unit_count(&cold, 1, 15), 1);
        let restart = restarted(world, "live output", source);
        restart.wave_rules.write().unit_cap = 10;
        restart.enemies.get_mut(&id).unwrap().x = 156.;
        for _ in 0..15 {
            flight::tick(&restart, 1.);
        }
        assert_eq!(product(&restart, id), released);
        assert_eq!(team_unit_count(&restart, 1, 15), 1);
        assert_eq!(restart.enemies.get(&released).unwrap().x, 168.);
        let placed = cargo(&restart, id).tile.into_world_tile();
        assert!(
            matches!(placed.payload.as_deref(), Some(CarriedPayload::Unit(u)) if u.id == released && u.live_output())
        );
        restart.enemies.remove(&released);
        restart.unregister_unit_group(released);
        for _ in 0..40 {
            flight::tick(&restart, 1.);
        }
        assert_eq!(team_unit_count(&restart, 1, 15), 0);
        assert!(cargo(&restart, id).tile.payload.is_none());
    }
}
mod landing;
