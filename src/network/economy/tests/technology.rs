use super::*;
use crate::game::unit_types::unit_name_from_id;
use crate::network::{
    buildings::{construction::replacement, snapshot::encode_unit_factory_sync},
    codec::Writes,
    outbound::NOOP,
    wire::tile_config::{apply_authorized_config, resolved_unit_factory_plan},
};

const POS: i32 = (12 << 16) | 12;

fn scenario(w: &DynamicWorld, mode: u8, available: &[i16], banned: &[i16]) -> u8 {
    let team = if mode < 2 { 1 } else { 2 };
    let sector = (mode != 0).then(|| "serpulo-170".to_owned());
    {
        let mut campaign = w.game_state.extras.campaign.lock();
        campaign.active = sector.clone();
        campaign.unlocked = available
            .iter()
            .map(|&id| unit_name_from_id(id).unwrap().to_owned())
            .collect();
    }
    let mut rules = w.wave_rules.write();
    rules.details.sector = sector;
    rules.banned_units = banned.to_vec();
    rules.pvp = mode == 3;
    rules.default_team = 1;
    team
}

fn factory(data: &mut Vec<u8>, w: &DynamicWorld, block: i16, mode: u8) -> usize {
    let plans: Vec<i16> = (0..)
        .map_while(|i| unit_factory_plan(block, &[1, 0, 0, 0, i]).map(|(_, kind)| kind))
        .collect();
    let mut total = 0;
    for mask in 0..(1u8 << plans.len()) {
        for ban in 0..3 {
            let available: Vec<_> = plans
                .iter()
                .enumerate()
                .filter_map(|(i, &kind)| (mask & (1 << i) != 0).then_some(kind))
                .collect();
            let banned = match ban {
                1 => &plans[..1],
                2 => plans.as_slice(),
                _ => &[],
            };
            let team = scenario(w, mode, &available, banned);
            data.write_s(block).unwrap();
            data.extend([mode, mask, ban]);
            replacement::set_block(w, POS, 0, 0, 0);
            replacement::set_block(w, POS, block, team, 0).unwrap();
            for step in 0..4 {
                if step == 2 {
                    scenario(w, mode, &plans, &[]);
                }
                if step == 3 {
                    let mut config = vec![5, 6];
                    config.write_s(*plans.last().unwrap()).unwrap();
                    let t = w.tiles.get(&POS).unwrap().clone();
                    apply_authorized_config(w, &t, &config);
                }
                if step != 0 {
                    simulate_unit_factories(w, &NOOP, 1., &HashMap::new());
                }
                let tile = w.tiles.get(&POS).unwrap().clone();
                let plan = resolved_unit_factory_plan(block, &tile.config).map_or(-1, |(i, _)| i);
                data.write_s(plan).unwrap();
                if step == 0 {
                    let expected = if mode == 0 {
                        0
                    } else {
                        plans
                            .iter()
                            .position(|u| available.contains(u))
                            .map_or(-1, |i| i as i16)
                    };
                    assert_eq!(
                        plan, expected,
                        "mode={mode} block={block} mask={mask} ban={ban}"
                    );
                }
                let mut bytes = Vec::new();
                encode_unit_factory_sync(&mut bytes, &tile, &HashMap::new()).unwrap();
                data.write_us(u16::try_from(bytes.len()).unwrap()).unwrap();
                data.extend(bytes);
            }
            total += 1;
        }
    }
    total
}

fn upgrade(data: &mut Vec<u8>, w: &DynamicWorld, block: i16, mode: u8) -> usize {
    let mut total = 0;
    for input in 0..crate::game::unit_types::UNIT_COUNT as i16 {
        let Some(output) = reconstructor_upgrade(block, input) else {
            continue;
        };
        for unlock in [false, true] {
            for bans in 0u8..4 {
                let banned = [input, output]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(bit, unit)| (bans & (1 << bit) != 0).then_some(unit))
                    .collect::<Vec<_>>();
                let available = unlock.then_some(output).into_iter().collect::<Vec<_>>();
                let team = scenario(w, mode, &available, &banned);
                w.wave_rules
                    .write()
                    .team_rules
                    .entry(team)
                    .or_default()
                    .cheat = true;
                let mut tile = erekir_tile(POS, block, 0);
                tile.team = team;
                let passenger =
                    CarriedPayload::Unit(create_unit_for_block(w, &tile, input).unwrap());
                let transported = front_accepts_payload(w, &tile, &tile, &passenger);
                let selected = accepts_upgrade(w, &tile, input, true);
                tile.payload = Some(Box::new(passenger));
                let consuming =
                    unit_block_consumption_ready(Some(w), &tile, &w.wave_rules.read(), 1e7);
                let tech = mode == 0 || mode == 2 || unlock;
                assert_eq!(transported, tech && bans & 2 == 0);
                assert_eq!(selected, tech && bans == 0);
                assert_eq!(consuming, tech && bans & 1 == 0);
                data.write_s(block).unwrap();
                data.extend([mode, input as u8, output as u8, u8::from(unlock), bans]);
                for value in [transported, selected, consuming] {
                    data.write_bool(value).unwrap();
                }
                total += 1;
            }
        }
    }
    total
}

#[test]
fn production_uses_host_technology_at_placement_and_at_each_upgrade_gate() {
    let w = erekir_test_world();
    let mut data = Vec::new();
    let (mut factories, mut upgrades) = (0, 0);
    for mode in 0..4 {
        for block in (377..=379).chain(386..=388) {
            factories += factory(&mut data, &w, block, mode);
        }
        for block in (380..=383).chain(389..=392) {
            upgrades += upgrade(&mut data, &w, block, mode);
        }
    }
    assert_eq!((factories, upgrades), (264, 1088));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("unit-tech.bin"), data).unwrap();
    }
}
