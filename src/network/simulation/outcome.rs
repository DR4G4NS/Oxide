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
    // Damage inside a frame is settled after all entities finish. A
    // paused check or a direct call samples the current permission.
    if world.strategy.frame_hostiles.lock().is_some() {
        return;
    }
    {
        let r = world.wave_rules.read();
        if r.editor || !r.can_game_over {
            return;
        }
    }
    finish(world, out, hostiles);
}

pub(super) fn finish(world: &DynamicWorld, out: &dyn FrameEmit, hostiles: Option<u32>) {
    let state = &world.game_state;
    if state.game_over.load(Ordering::Acquire) {
        return;
    }
    let (team, enemy, attack, pvp, campaign, waves, cleared) = {
        let r = world.wave_rules.read();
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
    let team = {
        let mut r = world.wave_rules.write();
        r.waves_enabled = false;
        r.attack_mode = false;
        r.disable_world_processors = true;
        r.objectives = Default::default();
        r.wave_team
    };
    if !world.game_state.game_over.load(Ordering::Acquire) {
        crate::network::combat::retire_team(world, out, team);
        super::campaign::captured(world, out);
    }
    crate::network::buildings::construction::terrain::sector::captured(world);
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

/// A one-shot timer bound to one published map. Choose the destination
/// exactly once, so the announcement and the eventual load agree.
pub(crate) struct Rotation {
    pub round: u64,
    pub map: Option<String>,
    pub deadline: std::time::Instant,
}

impl Rotation {
    pub(crate) fn select(
        world: &DynamicWorld,
        admin: &crate::state::administration::Administration,
        now: std::time::Instant,
    ) -> Option<Self> {
        let state = &world.game_state;
        let map = if super::campaign::managed(world) {
            None
        } else {
            let mode = *state.mode.read();
            let previous = state.map_name.read().clone();
            let archive = state.campaign_archive.as_ref();
            if state.round_finished.is_some() {
                // A dedicated game without a destination closes the server.
                Some(admin.automatic_round(mode, &previous, archive)?)
            } else {
                admin.next_round(mode, &previous, archive)
            }
        };
        Some(Self::new(
            state.host_map_events.load(Ordering::Acquire),
            now,
            map,
            admin.round_wait_ticks(),
        ))
    }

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
        bootstrap::{resolve_round_map, HostMapSource},
        encode::encode_info_message_frame,
    };
    let winner = *world.strategy.winner.lock();
    let rules = world.wave_rules.read();
    let pvp = rules.pvp;
    let winner = winner.unwrap_or(rules.wave_team);
    drop(rules);
    let mut text = if pvp {
        // The dedicated server uses raw team names and the four icons
        // loaded by Fonts.loadContentIcons, even with no graphics context.
        let (icon, name) = match winner {
            0 => ("\u{f77e}", "derelict".into()),
            1 => ("\u{f77c}", "sharded".into()),
            2 => ("\u{f77d}", "crux".into()),
            3 => ("\u{f6a9}", "malis".into()),
            4 => ("", "green".into()),
            5 => ("", "blue".into()),
            6 => ("", "neoplastic".into()),
            _ => ("", format!("team#{winner}")),
        };
        let color = crate::game::content::COLORS[usize::from(winner)].team;
        format!("[accent]The {icon}[#{color:08x}]{name}[] team is victorious![]\n")
    } else {
        "[scarlet]Game over![]\n".to_string()
    };
    if let Some(next) = map {
        let meta = resolve_round_map(next, world.game_state.campaign_archive.as_ref())
            .ok()
            .and_then(|(source, _)| match source {
                HostMapSource::Msav(bytes) => {
                    let title = crate::engine::SaveIO::map_title(bytes.as_slice()).ok()?;
                    let mut meta = crate::engine::SaveIO::read_meta(bytes.as_slice()).ok()?;
                    if !title.is_empty() {
                        meta.map_name = title;
                    }
                    Some(meta)
                }
                _ => None,
            });
        let name = meta
            .as_ref()
            .map(|m| m.map_name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(next);
        text.push_str(&format!("\nNext selected map: [accent]{name}[white]"));
        if let Some(author) = meta
            .as_ref()
            .map(|m| &m.author)
            .filter(|s| !s.trim().is_empty())
        {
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
