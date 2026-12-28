//! Seed both map registries as the MSAV loader does. Destroy the original,
//! then let a builder finish the resulting team plan. The transport and
//! drill traces use the replacement for their usual JAR comparisons.
use super::*;
use crate::network::{
    buildings::{
        construction::{block_footprint, work},
        placement,
    },
    outbound::NOOP,
    simulation::units::finish_ai_reconstruction,
    world::{stamp_new_building, BaseBuildingState, UnitBuildPlan},
};

pub(super) fn rebuild(w: &mut DynamicWorld, mut original: DynamicTile) {
    let pos = original.position;
    let block = original.block;
    let team = original.team;
    let cells = block_footprint(w, pos, block).unwrap();
    original.occupied = cells.clone();
    original.health = crate::game::content::block_health(block);
    stamp_new_building(w, &mut original);
    let template = BaseBuildingState {
        position: pos,
        block,
        team,
        health: original.health,
        occupied: cells.clone(),
        inventory: vec![],
    };
    for &cell in &cells {
        let index = (i32::from(cell as i16) * w.width + (cell >> 16)) as usize;
        w.base_blocks[index] = block;
        w.base_centers[index] = cell == pos;
    }
    w.base_building_templates.push(template.clone());
    w.base_buildings.insert(pos, template);
    w.tiles.insert(pos, original.clone());
    placement::after_placement(w, pos, &original.config);
    assert_eq!(
        damage_building(w, pos, original.health * 2.),
        Some((true, 0.))
    );
    assert!(!w.base_buildings.contains_key(&pos));
    let plan = w
        .team_build_plans
        .read()
        .teams
        .iter()
        .find(|slot| slot.team == i32::from(team))
        .unwrap()
        .plans[0]
        .clone();
    assert_eq!(plan.block, block);
    let task = UnitBuildPlan {
        position: pos,
        block,
        rotation: plan.rotation as u8,
        config: plan.config,
        breaking: false,
    };
    let worker = work::Worker {
        id: 46.into(),
        team,
        multiplier: 1.,
    };
    let old = w.wave_rules.read().infinite_resources;
    w.wave_rules.write().infinite_resources = true;
    let progress = work::contribute(w, &NOOP, worker, &task, 1.);
    w.wave_rules.write().infinite_resources = old;
    let work::Progress::Finished(site) = progress else {
        panic!("failed to reconstruct map block {block}")
    };
    assert!(finish_ai_reconstruction(w, &NOOP, worker.id, site));
    assert!(w
        .team_build_plans
        .read()
        .teams
        .iter()
        .all(|entry| entry.plans.is_empty()));
    let t = w.tiles.get(&pos).unwrap().clone();
    assert_eq!(
        (t.block, t.rotation, t.team, t.health),
        (block, original.rotation, team, original.health)
    );
    assert_ne!(t.generation, original.generation);
    assert_eq!(t.config, original.config);
    assert!(t.inventory.is_empty());
    for cell in cells {
        assert_eq!(dynamic_at(w, cell).unwrap().position, pos);
    }
    assert!(!w.base_buildings.contains_key(&pos));
}

#[test]
fn rebuilt_map_drills_and_factories_no_longer_use_the_legacy_core_fallback() {
    for block in [325, 326, 181] {
        let mut w = erekir_test_world();
        w.floors.fill(33);
        w.overlays.fill(167);
        let p = (16 << 16) | 16;
        let original = erekir_tile(p, block, 0);
        rebuild(&mut w, original);
        w.game_state.core_items.write().fill(200);
        let stock = w.game_state.core_items.read().clone();
        let generation = w.tiles.get(&p).unwrap().generation;
        crate::network::buildings::construction::replacement::reconcile_map_origins(&w, false);
        assert_eq!(w.tiles.get(&p).unwrap().generation, generation);
        let power = std::collections::HashMap::new();
        for _ in 0..1200 {
            simulate_logistics(&w, 1., &power);
            simulate_factories(&w, 1., &power);
        }
        assert_eq!(*w.game_state.core_items.read(), stock);
        if block == 181 {
            assert!(w.tiles.get(&p).unwrap().inventory.is_empty());
        } else {
            let drill = w.tiles.get(&p).unwrap();
            assert_eq!(drill.stored_item, 0);
            assert!(drill.stored_amount > 0);
        }
    }
}
