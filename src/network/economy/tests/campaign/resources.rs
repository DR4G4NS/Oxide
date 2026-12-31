//! Item production, dumpLiquid, research objectives and world sync have
//! different inclusion rules. Probe each path before and after a restart.
use super::*;
use crate::{
    game::resources::{item_name_from_id, liquid_name_from_id},
    network::world::{register_team_core, TeamCore},
    state::campaign::Campaign,
};

#[test]
fn campaign_resource_events_cover_every_item_and_liquid_with_and_without_a_tech_node() {
    let mut data = vec![];
    let mut notices = 0;
    for (team, owner, sector) in [
        (1, 1, Some("serpulo-170")),
        (2, 1, Some("serpulo-170")),
        (3, 3, Some("erekir-10")),
        (1, 1, None),
    ] {
        for (kind, count) in [(0, 22), (4, 11)] {
            for id in 0..count {
                let name = if kind == 0 {
                    item_name_from_id(id)
                } else {
                    liquid_name_from_id(id)
                }
                .unwrap();
                let w = erekir_test_world();
                let events = Events::default();
                let rules = serde_json::json!({"defaultTeam":owner,
                    "researched":{"values":[name]},
                    "objectives":[{"class":"Research","content":name,"flagsAdded":["known"]},
                        {"class":"Produce","content":name,"flagsAdded":["seen"]}]});
                *w.wave_rules.write() = parse_wave_rules(&rules.to_string());
                w.game_state.core_items.write().fill(0);
                if let Some(key) = sector {
                    campaign::test_base(&w, key);
                }
                let progress = &w.game_state.extras.campaign;
                data.write_utf(name).unwrap();
                for step in 0..3 {
                    if step == 2 {
                        let encoded = serde_json::to_vec(&*progress.lock()).unwrap();
                        let restored: Campaign = serde_json::from_slice(&encoded).unwrap();
                        restored.validate().unwrap();
                        *progress.lock() = restored;
                    }
                    if kind == 0 {
                        if step != 0 {
                            campaign::produced(&w, team, kind, id, step * 7);
                        }
                    } else {
                        let pos = (16 << 16) | 16;
                        let mut router = erekir_tile(pos, 289, 0);
                        router.team = team;
                        router.occupied = vec![pos];
                        router.stored_liquid = id;
                        router.liquid_amount = [0.0001, 0.0001_f32.next_up(), 1.][step as usize];
                        w.tiles.insert(pos, router);
                        simulate_liquids(&w, &events, 1., &HashMap::new());
                    }
                    campaign::discoveries(&w, &events);
                    objectives::advance(&w, &events, 1.);
                    {
                        let r = w.wave_rules.read();
                        for key in ["known", "seen"] {
                            data.write_bool(r.objective_flags.contains(key)).unwrap();
                        }
                    }
                    let mut c = progress.lock();
                    if kind == 0 {
                        let delta = c.freight().map_or(0, |f| f.production_delta(id as usize));
                        data.write_i(delta).unwrap();
                    }
                    if step == 2 && sector.is_some() {
                        data.write_bool(c.visible_research().iter().any(|n| n == name))
                            .unwrap();
                    }
                    let frames = events.0.take();
                    notices += frames.len();
                    data.write_b(frames.len() as u8).unwrap();
                    for frame in frames {
                        data.extend_from_slice(&frame);
                    }
                }
            }
        }
    }
    assert_eq!(notices, 60);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("resources.bin"), data).unwrap();
    }
}

#[test]
fn campaign_core_discoveries_require_a_live_core_and_keep_non_tree_items_out_of_research() {
    let w = erekir_test_world();
    campaign::test_base(&w, "serpulo-170");
    w.game_state.core_items.write().fill(0);
    w.game_state.core_items.write()[20] = 2;
    let out = Events::default();
    campaign::discoveries(&w, &out);
    assert!(out.0.borrow().is_empty());
    register_team_core(
        &w,
        1,
        TeamCore {
            position: w.core_position,
            block: 339,
            health: 1100.,
            max_health: 1100.,
        },
    );
    campaign::discoveries(&w, &out);
    campaign::discoveries(&w, &out);
    assert_eq!(out.0.borrow().len(), 1);
    let mut saved = w.game_state.extras.campaign.lock();
    assert!(saved.has("fissile-matter"));
    assert!(!saved
        .visible_research()
        .iter()
        .any(|n| n == "fissile-matter"));
    saved.validate().unwrap();
    saved.unlocked.insert("invalid-item".into());
    assert!(saved.validate().is_err());
}
