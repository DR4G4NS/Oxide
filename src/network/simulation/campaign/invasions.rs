//! Universe turns follow planet index order. Attacked sectors remain frozen
//! until the host returns to their world. No elapsed wall time is charged.
use super::{settings, Campaign, DynamicWorld, Ordering};
use crate::{
    engine::arc_rand::ArcRand,
    game::campaign::{grid, playable},
    state::campaign::shipping::TURN,
};

struct Risk {
    id: &'static str,
    nearby: usize,
    previous: i32,
}

fn age(c: &mut Campaign) -> Vec<Risk> {
    let Some(planet) = c.active.as_deref().and_then(playable).map(|t| t.0) else {
        return vec![];
    };
    let enabled = c.settings_for(planet).invasions;
    let mut risks = Vec::new();
    for site in grid::CELLS.iter().filter(|site| site.planet == planet) {
        let Some(base) = c.bases.get_mut(site.id).filter(|b| b.has_core) else {
            continue;
        };
        if base.attack || base.waves {
            base.minutes_captured = 0;
            continue;
        }
        base.minutes_captured = base.minutes_captured.saturating_add((TURN / 3600.) as u32);
        if !enabled || base.minutes_captured <= 20 || !base.has_spawns {
            continue;
        }
        let previous = base.win_wave.max(base.wave as i32);
        let nearby = c.enemy_neighbors(site.id);
        if nearby > 0 {
            risks.push(Risk {
                id: site.id,
                nearby,
                previous,
            });
        }
    }
    risks
}

fn sample(risks: Vec<Risk>, random: &mut ArcRand) -> Vec<(&'static str, i32)> {
    let mut selected = Vec::new();
    for risk in risks {
        let p = 0.01 * (0.8 + (risk.nearby - 1) as f32 * 0.3);
        if random.next_float() < p {
            let target = risk
                .previous
                .saturating_add((2 + random.below(3) as i32) * 5);
            selected.push((risk.id, target));
        }
    }
    selected
}

pub(super) fn turn(w: &DynamicWorld) {
    let state = &w.game_state;
    let storage = &state.extras.campaign;
    let (waves, attack, win) = {
        let r = w.wave_rules.read();
        (r.waves_enabled, r.attack_mode, r.win_wave)
    };
    let risks = {
        let mut c = storage.lock();
        let Some(id) = c.active.clone() else {
            return;
        };
        let live = c.bases.get_mut(&id).unwrap();
        live.wave = state.wave.load(Ordering::Relaxed);
        live.waves = waves;
        live.attack = attack;
        live.win_wave = win;
        age(&mut c)
    };
    if risks.is_empty() {
        return;
    }
    let selected = sample(risks, &mut state.extras.destruction.lock().rand);
    if selected.is_empty() {
        return;
    }
    let mut defending = None;
    {
        let mut c = storage.lock();
        for (id, target) in selected {
            let base = c.bases.get_mut(id).unwrap();
            base.win_wave = target;
            base.waves = true;
            base.attack = false;
            base.invaded = true;
            if c.active.as_deref() == Some(id) {
                defending = Some((target, c.settings_for("serpulo")));
            }
        }
    }
    if let Some((target, options)) = defending {
        let mut r = w.wave_rules.write();
        r.win_wave = target;
        r.waves_enabled = true;
        r.attack_mode = false;
        let swapped = settings::apply(&mut r, "serpulo", options);
        let enemy = r.wave_team;
        drop(r);
        if swapped {
            settings::refresh_controllers(w, enemy);
        }
        state.rules_dirty.store(true, Ordering::Release);
    }
    w.persistence_dirty.store(true, Ordering::Release);
}
