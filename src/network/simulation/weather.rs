//! Weather rules run before buildings sample the environment. Each live
//! entity changes its opacity and affects units during the entity pass.
use crate::{
    game::weather::{get, Weather, FADE, LIMIT},
    network::{
        combat::{avatar, unit_hit_size},
        units::apply_status_in_world,
        wire::calls::encode_create_weather_frame,
        world::DynamicWorld,
    },
    state::strategy::sync::Member,
    state::weather::{WeatherEntry, WeatherState},
};

/// PlayEvent shuffles a copy. Preserve the rule order for subsequent ticks.
pub(crate) fn play(w: &DynamicWorld) {
    let mut rules = w.wave_rules.write();
    let mut state = w.game_state.extras.weather.write();
    *state = WeatherState::default();
    let mut events = w.game_state.extras.destruction.lock();
    #[cfg(test)]
    {
        events.weather_start = Some(events.rand.state());
    }
    let random = &mut events.rand;
    let mut order: Vec<_> = (0..rules.weather.len()).collect();
    for i in (0..order.len()).rev() {
        order.swap(i, random.below(i as u32 + 1) as usize);
    }
    let mut elapsed = 0f32;
    for i in order {
        let event = &mut rules.weather[i];
        event.cooldown = elapsed + random.next_float() * event.max_frequency;
        elapsed += event.cooldown;
    }
    state.random = random.state();
}

fn spawn(w: &DynamicWorld, state: &mut WeatherState, id: i16, intensity: f32, life: f32) {
    if state.entries.len() >= LIMIT {
        return;
    }
    let wind = {
        let mut events = w.game_state.extras.destruction.lock();
        let wind = state.direction(&mut events.rand);
        if state.free == 0 {
            state.sample(&mut events.rand);
        } else {
            state.free -= 1
        }
        wind
    };
    let Ok(frame) = encode_create_weather_frame(id, intensity, life, wind.0, wind.1) else {
        return;
    };
    let entity_id = w.next_entity_id();
    w.strategy.synced.add(Member::Weather(entity_id));
    state.entries.push(WeatherEntry {
        entity_id,
        weather_id: id,
        intensity: intensity.clamp(0., 1.),
        remaining: life,
        opacity: 0.,
        effect_time: 0.,
        wind,
        position: (0., 0.),
    });
    w.game_state.extras.queue_call(frame);
}

/// A continuous weatherset instruction keeps the state at the fade
/// boundary. Turning it off caps a longer event and allows shorter ones
/// to finish. Repeating true preserves the original intensity and wind.
pub(crate) fn set(w: &DynamicWorld, id: i16, enabled: bool) {
    if get(id).is_none() {
        return;
    }
    let mut state = w.game_state.extras.weather.write();
    if let Some(entry) = state.entries.iter_mut().find(|x| x.weather_id == id) {
        if enabled || entry.remaining > FADE {
            entry.remaining = FADE;
        }
    } else if enabled {
        spawn(w, &mut state, id, 1., FADE);
    }
}

pub(crate) fn schedule(w: &DynamicWorld, delta: f32) -> bool {
    {
        let rules = w.wave_rules.read();
        if rules.editor || rules.weather.is_empty() {
            return false;
        }
    }
    let mut rules = w.wave_rules.write();
    let mut state = w.game_state.extras.weather.write();
    rules.weather.retain(|event| get(event.id).is_some());
    for event in &mut rules.weather {
        event.cooldown -= delta;
        if (event.cooldown < 0. || event.always) && !state.active(event.id) {
            // Weather consumes the same random stream as the unit
            // controllers created later in this turn. A permanent
            // event still draws its frequency, but skips duration.
            let mut events = w.game_state.extras.destruction.lock();
            let duration = if event.always {
                f32::INFINITY
            } else {
                event.min_duration
                    + state.sample(&mut events.rand) * (event.max_duration - event.min_duration)
            };
            event.cooldown = duration
                + (event.min_frequency
                    + state.sample(&mut events.rand) * (event.max_frequency - event.min_frequency));
            drop(events);
            spawn(w, &mut state, event.id, event.intensity, duration);
        }
    }
    true
}

struct Exposure {
    spec: &'static Weather,
    apply: bool,
    impulse: (f32, f32),
}
impl Exposure {
    fn velocity(&self, kind: i16) -> (f32, f32) {
        let size = unit_hit_size(kind);
        let mass = size * size * std::f32::consts::PI;
        if mass > 0. {
            (self.impulse.0 / mass, self.impulse.1 / mass)
        } else {
            (0., 0.)
        }
    }
    fn affects(&self, elevation: f32) -> bool {
        self.apply
            && ((elevation < 0.001 && self.spec.ground) || (elevation >= 0.09 && self.spec.air))
    }
    fn apply(&self, w: &DynamicWorld) {
        for mut unit in w.enemies.iter_mut() {
            let (dx, dy) = self.velocity(unit.unit_type);
            unit.velocity_x += dx;
            unit.velocity_y += dy;
            if self.affects(unit.elevation) {
                apply_status_in_world(&mut *unit, w, self.spec.status, self.spec.status_duration);
            }
        }
        // Controlled units already have a body above. Core avatars are
        // separate and split their velocity and status across two stores.
        let players: Vec<_> = w.player_sessions.iter().map(|s| *s.key()).collect();
        for id in players {
            let Some(u) = avatar::body(w, id) else {
                continue;
            };
            let (dx, dy) = self.velocity(u.unit_type);
            if let Some(mut session) = w.player_sessions.get_mut(&id) {
                session.velocity_x += dx;
                session.velocity_y += dy;
            }
            if self.affects(u.elevation) {
                if let Some(mut p) = w.players.get_mut(&id) {
                    apply_status_in_world(&mut *p, w, self.spec.status, self.spec.status_duration);
                }
            }
        }
    }
}

pub(super) fn recycle(w: &DynamicWorld) {
    let mut state = w.game_state.extras.weather.write();
    state.free = (state.free + state.queued).min(LIMIT);
    state.queued = 0;
}

pub(super) fn update(w: &DynamicWorld, id: i32, delta: f32) {
    let mut state = w.game_state.extras.weather.write();
    let Some(index) = state.entries.iter().position(|entry| entry.entity_id == id) else {
        return;
    };
    let entry = &mut state.entries[index];
    let Some(spec) = get(entry.weather_id) else {
        return;
    };
    if entry.remaining < FADE {
        entry.opacity = entry.opacity.min(entry.remaining / FADE);
    } else {
        entry.opacity += (1. - entry.opacity) * (0.004 * delta).clamp(0., 1.);
    }
    entry.remaining -= delta;
    let speed = spec.force * entry.intensity * delta;
    let apply = spec.status != 0 && entry.effect_time <= 0.;
    if apply {
        entry.effect_time = spec.status_duration - 5.;
    } else if spec.status != 0 {
        entry.effect_time -= delta;
    }
    let effect = if apply || speed > 0.001 {
        let impulse = if speed > 0.001 {
            (entry.wind.0 * speed, entry.wind.1 * speed)
        } else {
            (0., 0.)
        };
        Some(Exposure {
            spec,
            apply,
            impulse,
        })
    } else {
        None
    };
    if entry.remaining < 0. {
        state.entries.swap_remove(index);
        state.queued += 1;
        w.strategy.synced.remove(Member::Weather(id));
    }
    drop(state);
    if let Some(effect) = effect {
        effect.apply(w);
    }
}

#[cfg(test)]
pub(crate) fn advance(w: &DynamicWorld, delta: f32) -> bool {
    recycle(w);
    let mut changed = false;
    w.strategy.synced.update_world(|member, _| {
        if let Member::Weather(id) = member {
            update(w, id, delta);
            changed = true;
        }
    });
    changed
}
