//! NetServer's default team selection, shared by ConnectPacket, world reloads
//! and the console's in-place mode switch. Only confirmed players participate.
use crate::network::{
    units::WaveRules,
    wire::auth::player_team,
    world::{registered_core_teams, team_core_snapshot, DynamicWorld, SessionPlayer},
};

pub(crate) fn confirmed(world: &DynamicWorld, player: i32) {
    world
        .strategy
        .synced
        .add(crate::state::strategy::sync::Member::Player(player));
    let mut ids = world.strategy.player_order.lock();
    if !ids.contains(&player) {
        ids.push(player);
    }
}

pub(crate) fn disconnected(world: &DynamicWorld, player: i32) {
    world
        .strategy
        .synced
        .remove(crate::state::strategy::sync::Member::Player(player));
    world.strategy.motion.remove(&player);
    world.strategy.previews.remove(&player);
    crate::network::wire::snapshots::suspend_blocks(world, player);
    let mut ids = world.strategy.player_order.lock();
    if let Some(index) = ids.iter().position(|&id| id == player) {
        ids.swap_remove(index);
    }
}

/// WorldReloader iterates Groups.player in entity order. A respawn changes
/// the unit ID, whereas the player's slot in the group is unchanged.
pub(crate) fn ordered_sessions(world: &DynamicWorld) -> Vec<SessionPlayer> {
    let mut sessions: Vec<_> = world.player_sessions.iter().map(|p| p.clone()).collect();
    sort_players(world, &mut sessions, |p| p.id);
    sessions
}

/// A compact per-frame projection can use the same player order as a
/// reload without cloning every session, input queue and display name.
pub(crate) fn sort_players<T>(world: &DynamicWorld, players: &mut [T], id: impl Fn(&T) -> i32) {
    if players.len() < 2 {
        return;
    }
    let order: std::collections::HashMap<_, _> = world
        .strategy
        .player_order
        .lock()
        .iter()
        .enumerate()
        .map(|(index, &id)| (id, index))
        .collect();
    players.sort_by_key(|p| {
        let id = id(p);
        (order.get(&id).copied().unwrap_or(usize::MAX), id)
    });
}

struct Pool {
    eligible: Vec<u8>,
    fallback: Option<u8>,
    counts: [usize; 256],
}

impl Pool {
    fn new(world: &DynamicWorld, rules: &WaveRules) -> Self {
        let mut active = registered_core_teams(world);
        active.retain(|&team| {
            team_core_snapshot(world, team)
                .iter()
                .any(|core| core.health > 0.)
        });
        world.strategy.core_order.sort(&mut active);
        let eligible: Vec<_> = active
            .iter()
            .copied()
            .filter(|&team| {
                team != 0
                    && !(rules.waves_enabled && rules.wave_team == team)
                    && rules.team_rule(team).protect_cores
            })
            .collect();
        // Seq.min returns the last equal element. When all active teams
        // receive the exclusion score this still selects an active team.
        let fallback = if eligible.is_empty() {
            if rules.waves_enabled {
                active.push(rules.wave_team);
            }
            for tile in world.tiles.iter() {
                if tile.block > 0 {
                    active.push(tile.team);
                }
            }
            for tile in world.base_buildings.iter() {
                if tile.block > 0 {
                    active.push(tile.team);
                }
            }
            if world.enemies.iter().any(|u| u.team == 6) {
                active.push(6);
            }
            active.sort_unstable();
            active.dedup();
            world.strategy.core_order.sort(&mut active);
            active.last().copied()
        } else {
            None
        };
        Self {
            eligible,
            fallback,
            counts: [0; 256],
        }
    }

    fn choose(&self, world: &DynamicWorld, current: u8) -> u8 {
        let mut chosen = self.fallback.unwrap_or(current);
        let mut minimum = f32::MAX;
        let mut effects = world.game_state.extras.destruction.lock();
        // Consume one Mathf.random(-0.1,0.1) for each eligible team, even
        // when the minimum was unique before jitter.
        for &team in &self.eligible {
            let score = self.counts[team as usize] as f32 + effects.rand.range(0.1);
            if score <= minimum {
                minimum = score;
                chosen = team;
            }
        }
        chosen
    }
}

pub(crate) fn join(world: &DynamicWorld, uuid: &str, current: u8) -> u8 {
    let rules = {
        let rules = world.wave_rules.read();
        if !rules.pvp {
            return rules.default_team;
        }
        rules.clone()
    };
    let mut pool = Pool::new(world, &rules);
    let occupied: Vec<_> = world
        .player_sessions
        .iter()
        .filter(|p| p.uuid != uuid)
        .map(|p| (p.unit_id, p.id))
        .collect();
    for (id, owner) in occupied {
        if let Some(body) = world.players.get(&id).filter(|p| p.player_id == owner) {
            pool.counts[body.team as usize] += 1;
        }
    }
    pool.choose(world, current)
}

/// Each assignment replaces one player's old team before the next choice.
/// A fresh round uses the destination's rules, cores and random stream.
pub(crate) fn reload(
    previous: &DynamicWorld,
    next: &DynamicWorld,
    rules: &WaveRules,
    sessions: &[SessionPlayer],
) -> Vec<u8> {
    if !rules.pvp {
        return vec![rules.default_team; sessions.len()];
    }
    let mut pool = Pool::new(next, rules);
    let mut teams: Vec<_> = sessions.iter().map(|p| player_team(previous, p)).collect();
    for &team in &teams {
        pool.counts[team as usize] += 1;
    }
    for team in &mut teams {
        pool.counts[*team as usize] -= 1;
        *team = pool.choose(next, rules.default_team);
        pool.counts[*team as usize] += 1;
    }
    teams
}
