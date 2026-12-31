//! Apply CampaignRules on world entry and when the operator changes a
//! planet option. A live change does not restart the running wave clock.
use crate::{
    network::{
        fog,
        outbound::FrameEmit,
        units::{clear_replaced_controller, reset_unit_authority, rules::WaveRules},
        wire::{bootstrap::client_visible_rules_json, encode::encode_set_rules_frame},
        world::{DynamicWorld, UnitAuthority},
    },
    state::campaign::{settings::Settings, Campaign},
};
use std::{io::Result, sync::atomic::Ordering};

pub(crate) fn apply(r: &mut WaveRules, planet: &str, options: Settings) -> bool {
    r.static_fog = options.fog;
    r.fog = options.fog;
    r.random_wave_ai = options.random_wave_ai;
    r.pause_disabled = options.pause_disabled;
    r.set_global_rule("hideSpawns", &serde_json::json!(options.hide_spawns))
        .unwrap();
    let (health, spawn, time) = options.difficulty.multipliers();
    r.objective_timer_multiplier = time;
    let enemy = r.team_rules.entry(r.wave_team).or_default();
    enemy.block_health_multiplier = health;
    enemy.unit_health_multiplier = health;
    enemy.unit_cost_multiplier = 1. / spawn;
    enemy.unit_build_speed_multiplier = spawn;
    if planet != "serpulo" {
        return false;
    }
    let old = enemy.rts_ai;
    enemy.rts_ai = options.rts_ai && r.attack_mode;
    enemy.rts_max_squad = 15;
    old != enemy.rts_ai
}

pub(crate) fn refresh_controllers(w: &DynamicWorld, team: u8) {
    let units: Vec<_> = w
        .enemies
        .iter()
        .filter(|u| u.team == team && !matches!(u.authority, UnitAuthority::Player { .. }))
        .map(|u| u.id)
        .collect();
    for id in units {
        clear_replaced_controller(w, id);
        reset_unit_authority(w, id);
    }
}

pub(super) fn change(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    campaign: &mut Campaign,
    planet: &str,
    key: &str,
    value: &str,
) -> Result<String> {
    let mut options = campaign.settings_for(planet);
    options.update(planet, key, value)?;
    let mut rules = w.wave_rules.read().clone();
    let swapped = apply(&mut rules, planet, options);
    let team = rules.wave_team;
    let frame = encode_set_rules_frame(&client_visible_rules_json(w, &rules)?)?;
    campaign.settings.insert(planet.to_owned(), options);
    *w.wave_rules.write() = rules;
    if swapped {
        refresh_controllers(w, team);
    }
    fog::update(w, 3.);
    w.persistence_dirty.store(true, Ordering::Release);
    out.broadcast(frame);
    Ok(format!("campaign rules {planet} {key}={value}"))
}

#[cfg(test)]
#[test]
fn planet_difficulties_and_rule_packets_match_official_campaign_options() {
    use crate::{
        network::{
            codec::Writes,
            units::{rules::parse_wave_rules, serialize_live_rules_json},
        },
        state::campaign::settings::Difficulty::*,
    };
    use std::{fs, path::Path};
    let mut count = 0;
    let mut trace = vec![];
    for (planet, sector, team) in [("serpulo", "serpulo-170", 2), ("erekir", "erekir-10", 3)] {
        for (level, difficulty) in [Casual, Easy, Normal, Hard, Eradication]
            .into_iter()
            .enumerate()
        {
            for flags in 0..64u8 {
                let options = Settings {
                    difficulty,
                    fog: flags & 1 != 0,
                    hide_spawns: flags & 2 != 0,
                    random_wave_ai: flags & 4 != 0,
                    pause_disabled: flags & 8 != 0,
                    rts_ai: flags & 16 != 0,
                    ..Settings::default()
                };
                let base = serde_json::json!({"planet":planet,"sector":sector,"waveTeam":team,
                    "attackMode":flags&32!=0,"waveSpacing":602.5,"initialWaveSpacing":456.25,
                    "teams":{team.to_string():{"rtsAi":flags&16==0,"rtsMaxSquad":37,"unitCostMultiplier":3.0}}}).to_string();
                let mut rules = parse_wave_rules(&base);
                let before = serialize_live_rules_json(&base, &rules);
                let swapped = apply(&mut rules, planet, options);
                let after = serialize_live_rules_json(&base, &rules);
                let loaded = parse_wave_rules(&after);
                assert_eq!(loaded.team_rule(team), rules.team_rule(team));
                assert_eq!(loaded.fog, options.fog);
                assert_eq!(
                    loaded.objective_timer_multiplier,
                    difficulty.multipliers().2
                );
                trace.write_b(level as u8).unwrap();
                trace.write_b(flags).unwrap();
                trace.write_utf(&before).unwrap();
                trace.write_bool(swapped).unwrap();
                trace.extend(encode_set_rules_frame(&after).unwrap());
                count += 1;
            }
        }
    }
    assert_eq!(count, 640);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        fs::write(Path::new(&dir).join("campaign-settings.bin"), trace).unwrap();
    }
}
