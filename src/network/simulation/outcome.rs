//! End conditions use the current rules. A campaign can change phase while
//! the players, entities and map stay in the same world.
use crate::network::{
    outbound::FrameEmit,
    wire::{
        bootstrap::{client_visible_rules_json, emit_game_over_packet_with_winner},
        calls::{encode_clear_objectives_frame, encode_sector_capture_frame},
        encode::encode_set_rules_frame,
    },
    world::{registered_core_teams, DynamicWorld},
};
use std::sync::atomic::Ordering;

pub(super) fn alive(world: &DynamicWorld, team: u8) -> bool {
    if let Some(list) = world.team_core_lists.get(&team) {
        return list.iter().any(|core| core.health > 0.);
    }
    if let Some(core) = world.cores.get(&team) {
        return core.health > 0.;
    }
    // Old saves without any core registry use the single health slot.
    team == 1
        && !world.strategy.map_has_cores
        && world.cores.is_empty()
        && world.team_core_lists.is_empty()
        && *world.game_state.core_health.read() > 0.
}

fn attack_winner(world: &DynamicWorld, pvp: bool, player: u8, enemy: u8) -> Option<u8> {
    let mut teams = registered_core_teams(world);
    if teams.is_empty() && alive(world, 1) {
        teams.push(1);
    }
    teams.retain(|&team| team != 0 && alive(world, team));
    if teams.len() > 1 && (pvp || teams.contains(&player)) {
        return None;
    }
    if teams.is_empty() && !world.strategy.map_has_cores && !pvp {
        // A legacy checkpoint can have only the shared player core. There
        // was no map roster from which to select a surviving opponent.
        return Some(enemy);
    }
    world.strategy.core_order.sort(&mut teams);
    Some(teams.first().copied().unwrap_or(0))
}

/// Game state checks run after entity updates, with the hostile count
/// sampled at the start of this frame. Damage outside a frame may also
/// end the round but must never trigger a wave-count victory.
pub(crate) fn check(world: &DynamicWorld, out: &dyn FrameEmit, hostiles: Option<u32>) {
    let state = &world.game_state;
    // A projectile may drop several cores in a single update. Only the
    // final topology decides the winner; direct calls outside a tick
    // have no pending entity work.
    if state.game_over.load(Ordering::Acquire) || world.strategy.frame_hostiles.lock().is_some() {
        return;
    }
    let (team, enemy, attack, pvp, campaign, waves, cleared) = {
        let r = world.wave_rules.read();
        if r.editor || !r.can_game_over {
            return;
        }
        let cleared = r.waves_enabled
            && hostiles == Some(0)
            && r.win_wave > 0
            && state.wave.load(Ordering::Relaxed) >= r.win_wave as u32
            && *state.simulation_time.read()
                >= f32::from_bits(state.extras.spawner_until.load(Ordering::Relaxed));
        (
            r.default_team,
            r.wave_team,
            r.attack_mode,
            r.pvp,
            r.details.sector.clone(),
            r.waves_enabled,
            cleared,
        )
    };
    if let Some(sector) = campaign {
        if !alive(world, team) {
            // Loss and capture are independent checks. A simultaneous
            // clear still shuts the scripts down, without preserving a base.
            emit_game_over_packet_with_winner(world, out, enemy);
        }
        let enemy_base = alive(world, enemy);
        let no_spawns = waves && !enemy_base && world.enemy_spawns.read().is_empty();
        if no_spawns {
            world.wave_rules.write().waves_enabled = false;
            world.persistence_dirty.store(true, Ordering::Relaxed);
        }
        if (cleared && !no_spawns) || (attack && !enemy_base) {
            if !attack
                && crate::game::campaign::preset(&sector).is_some_and(|p| p.attack_after_waves)
            {
                let rules = {
                    let mut r = world.wave_rules.write();
                    r.waves_enabled = false;
                    r.attack_mode = true;
                    r.clone()
                };
                if let Ok(frame) = client_visible_rules_json(world, &rules)
                    .and_then(|json| encode_set_rules_frame(&json))
                {
                    out.broadcast(frame);
                }
            } else {
                capture(world, out);
            }
            world.persistence_dirty.store(true, Ordering::Relaxed);
        }
        return;
    }
    let winner = if attack {
        attack_winner(world, pvp, team, enemy)
    } else if !alive(world, team) {
        Some(enemy)
    } else {
        cleared.then_some(team)
    };
    if let Some(winner) = winner {
        emit_game_over_packet_with_winner(world, out, winner);
    }
}

fn capture(world: &DynamicWorld, out: &dyn FrameEmit) {
    let (team, serpulo) = {
        let mut r = world.wave_rules.write();
        r.waves_enabled = false;
        r.attack_mode = false;
        r.disable_world_processors = true;
        r.objectives = Default::default();
        (
            r.wave_team,
            r.details
                .sector
                .as_deref()
                .is_some_and(|s| s.starts_with("serpulo-")),
        )
    };
    if !world.game_state.game_over.load(Ordering::Acquire) {
        crate::network::combat::retire_team(world, out, team);
        super::campaign::captured(world, out);
    }
    if serpulo {
        captured_floors(world);
    }
    *world.strategy.markers.write() = Some(Default::default());
    for frame in [
        encode_clear_objectives_frame(),
        encode_sector_capture_frame(),
    ]
    .into_iter()
    .flatten()
    {
        out.broadcast(frame);
    }
}

/// SectorCaptureEvent also runs on each client. Preserve ore as Tile.setFloor
/// does and keep overrides for clients that join after the event.
fn captured_floors(world: &DynamicWorld) {
    use crate::game::block_names::block_id_from_name;
    let floor = |name| block_id_from_name(name).expect("vanilla metal tile");
    let pairs = [
        (floor("metal-tiles-12"), floor("metal-tiles-11")),
        (floor("metal-tiles-6"), floor("metal-tiles-10")),
    ];
    let mut changed = false;
    let overrides = &world.game_state.extras.floor_overrides;
    // All four floor variants are solid metal. Read unmodified terrain
    // linearly, plus the smaller set of world-processor overrides.
    let mut edits = Vec::new();
    for (index, &value) in world.floors.iter().enumerate() {
        if let Some(&(_, replacement)) = pairs.iter().find(|(from, _)| *from == value) {
            let pos = ((index as i32 % world.width) << 16) | (index as i32 / world.width);
            if !overrides.contains_key(&pos) {
                edits.push((pos, replacement));
            }
        }
    }
    for entry in overrides.iter() {
        if let Some(&(_, replacement)) = pairs.iter().find(|(from, _)| from == entry.value()) {
            edits.push((*entry.key(), replacement));
        }
    }
    for (pos, to) in edits {
        overrides.insert(pos, to);
        changed = true;
    }
    if changed {
        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    }
}

/// A one-shot timer bound to one published map. Choose the destination
/// exactly once, so the announcement and the eventual load agree.
pub(super) struct Rotation {
    pub round: u64,
    pub map: Option<String>,
    deadline: std::time::Instant,
}

impl Rotation {
    pub fn new(round: u64, now: std::time::Instant, map: Option<String>, ticks: u32) -> Self {
        Self {
            round,
            map,
            deadline: now + std::time::Duration::from_secs_f64(f64::from(ticks) / 60.),
        }
    }

    pub fn take_due(&mut self, now: std::time::Instant) -> Option<String> {
        if now < self.deadline {
            return None;
        }
        self.map.take()
    }
}

pub(crate) fn announce(world: &DynamicWorld, out: &dyn FrameEmit, map: Option<&str>, ticks: u32) {
    use crate::network::wire::{
        bootstrap::{resolve_host_map, HostMapSource},
        encode::encode_info_message_frame,
    };
    let winner = *world.strategy.winner.lock();
    let rules = world.wave_rules.read();
    let pvp = rules.pvp;
    let winner = winner.unwrap_or(rules.wave_team);
    drop(rules);
    let mut text = if pvp {
        let name = match winner {
            0 => "Derelict".into(),
            1 => "Sharded".into(),
            2 => "Crux".into(),
            3 => "Malis".into(),
            4 => "Green".into(),
            5 => "Blue".into(),
            6 => "neoplastic".into(),
            _ => format!("team#{winner}"),
        };
        let color = crate::game::content::COLORS[usize::from(winner)].team;
        format!("[accent]The [#{color:08x}]{name}[] team is victorious![]\n")
    } else {
        "[scarlet]Game over![]\n".to_string()
    };
    if let Some(next) = map {
        let meta = resolve_host_map(next)
            .ok()
            .and_then(|(source, _)| match source {
                HostMapSource::Msav(bytes) => {
                    crate::engine::save_io::SaveIO::read_meta(bytes.as_slice()).ok()
                }
                _ => None,
            });
        let name = meta
            .as_ref()
            .map(|m| m.map_name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(next);
        text.push_str(&format!("\nNext selected map: [accent]{name}[white]"));
        if let Some(author) = meta.as_ref().map(|m| &m.author).filter(|s| !s.is_empty()) {
            text.push_str(&format!(" by[accent] {author}[white]"));
        }
        let seconds = f64::from(ticks) / 60.;
        text.push_str(&format!(".\nNew game begins in {seconds} seconds."));
    }
    if let Ok(frame) = encode_info_message_frame(&text) {
        out.broadcast(frame);
    }
}

#[test]
fn a_paused_round_uses_wall_time_and_consumes_its_destination_once() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut task = Rotation::new(4, start, Some("frontier".into()), 720);
    assert!(task
        .take_due(start + Duration::from_millis(11999))
        .is_none());
    assert_eq!(
        task.take_due(start + Duration::from_secs(12)).as_deref(),
        Some("frontier")
    );
    assert!(task.take_due(start + Duration::from_secs(25)).is_none());
    assert!(Rotation::new(5, start, Some("maze".into()), 0)
        .take_due(start)
        .is_some());
}
