//! Opt-in campaign transitions use the ordinary map swap and SaveVersion
//! codecs. A checkpoint references immutable MSAV generations, so an older
//! named slot remains restorable after leaving and revisiting a sector.
mod generated;
mod loadout;
mod recovery;
use super::{
    resolve_host_map, switch_match, DynamicWorld, GameMode, HostMapResult, HostMapSource,
    PendingConnection, WaveRules, WorldStore,
};
use crate::{
    game::campaign::{playable, preset, resolve_sector},
    network::{
        core_inventory::core_item_capacity, economy::items_for_team_mut,
        simulation::campaign as progress, world::team_core_snapshot,
    },
    state::campaign::{Base, Campaign, Origin},
};
use dashmap::DashMap;
use std::{
    fs::{self, File, OpenOptions},
    io::{Error, ErrorKind, Result, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidData, text.to_owned())
}

fn archive_path(save: &Path, id: &str, generation: u64) -> Result<PathBuf> {
    playable(id).ok_or_else(|| invalid("invalid campaign sector identifier"))?;
    Ok(save
        .with_file_name("campaign-sectors")
        .join(format!("{id}-{generation:016x}.msav")))
}

/// Files become reachable only when the new world checkpoint commits.
/// Retain all published generations for users' older named slots.
#[derive(Default)]
pub(super) struct PendingArchives(Vec<PathBuf>);

impl Drop for PendingArchives {
    fn drop(&mut self) {
        for path in &self.0 {
            if let Err(err) = fs::remove_file(path) {
                tracing::warn!(
                    "Cannot discard unpublished sector {}: {err}",
                    path.display()
                );
            }
        }
    }
}

impl PendingArchives {
    pub(super) fn commit(mut self) {
        self.0.clear();
    }

    fn archive(&mut self, world: &DynamicWorld, id: &str) -> Result<u64> {
        let _guard = world.persistence_lock.lock();
        let bytes = crate::engine::msav_roundtrip::export_msav_world(world)?;
        let generation = rand::random::<u64>();
        let path = archive_path(&world.save_path, id, generation)?;
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        // A generation only becomes visible when the JSON checkpoint is
        // committed. Never truncate a file which might belong to another slot.
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        self.0.push(path.clone());
        file.write_all(&bytes)?;
        file.sync_all()?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(generation)
    }
}

fn base_path(save: &Path, id: &str, base: &Base) -> Result<PathBuf> {
    let generation = base
        .archive
        .ok_or_else(|| invalid("missing sector generation"))?;
    let path = archive_path(save, id, generation)?;
    let file = File::open(&path)
        .map_err(|e| Error::new(e.kind(), format!("cannot read {}: {e}", path.display())))?;
    let meta = crate::engine::save_io::SaveIO::read_meta(file)?;
    if meta.map_name != id {
        return Err(invalid("sector archive belongs to a different map"));
    }
    Ok(path)
}

/// Read only the header before the map dimensions are known. Legacy tile
/// arrays and ordinary checkpoints use the existing map selection path.
pub(crate) fn restart(save: &Path) -> Result<Option<(String, PathBuf)>> {
    #[derive(serde::Deserialize)]
    struct Header {
        #[serde(default)]
        campaign: Campaign,
        #[serde(default)]
        map_name: String,
    }
    if !save.is_file() {
        return Ok(None);
    }
    let Ok(header) =
        serde_json::from_reader::<_, Header>(std::io::BufReader::new(File::open(save)?))
    else {
        return Ok(None);
    };
    let Some(id) = header.campaign.active.as_ref() else {
        return Ok(None);
    };
    header.campaign.validate()?;
    if id != &header.map_name {
        return Err(invalid("campaign map identity mismatch"));
    }
    let path = base_path(save, id, &header.campaign.bases[id])?;
    Ok(Some((id.clone(), path)))
}

pub(super) struct Launch {
    id: String,
    resume: bool,
    configs: generated::Configs,
    selection: Option<crate::state::LaunchSelection>,
}

pub(crate) fn play(
    store: &WorldStore,
    peers: &DashMap<i32, PendingConnection>,
    name: &str,
    map: Option<&str>,
) -> Result<HostMapResult> {
    select_sector(store, peers, name, map, None)
}

pub(crate) fn launch_sector(
    store: &WorldStore,
    peers: &DashMap<i32, PendingConnection>,
    name: &str,
    selection: crate::state::LaunchSelection,
) -> Result<HostMapResult> {
    select_sector(store, peers, name, None, Some(selection))
}

fn select_sector(
    store: &WorldStore,
    peers: &DashMap<i32, PendingConnection>,
    name: &str,
    map: Option<&str>,
    selection: Option<crate::state::LaunchSelection>,
) -> Result<HostMapResult> {
    let _boundary = store.transition.lock();
    let old = store.load();
    let id = resolve_sector(name).ok_or_else(|| invalid("unknown campaign sector"))?;
    let progress = progress::snapshot(&old);
    progress.can_enter(&id)?;
    let saved = progress.bases.get(&id).filter(|base| base.has_core);
    if selection.is_some() && saved.is_some() {
        return Err(invalid("use campaign play to visit an existing base"));
    }
    let mut configs = Vec::new();
    let source = if let Some(base) = saved {
        if progress.active.as_ref() == Some(&id) {
            return Err(invalid("sector is already active"));
        }
        if map.is_some() {
            return Err(invalid("an existing base already has a map"));
        }
        HostMapSource::Msav(fs::read(base_path(&old.save_path, &id, base)?)?)
    } else if let Some(map) = map {
        resolve_host_map(map)?.0
    } else if let Some(preset) = preset(&id) {
        match resolve_host_map(&preset.map_path()) {
            Ok((map, _)) => map,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if let Some(jar) = &old.game_state.campaign_archive {
                    HostMapSource::Msav(jar.read(preset)?)
                } else {
                    resolve_host_map(preset.name)?.0
                }
            }
            Err(e) => return Err(e),
        }
    } else {
        if !id.starts_with("serpulo-") {
            return Err(invalid("supply a map path for an unnamed Erekir sector"));
        }
        if selection.is_some() && progress.launch_candidate(&id, None).is_none() {
            return Err(invalid("no eligible launch base adjacent to the sector"));
        }
        let jar_parts = old
            .game_state
            .campaign_archive
            .as_ref()
            .map(|a| a.designs())
            .transpose()?;
        let parts = jar_parts.as_ref().unwrap_or(&old.game_state.base_parts);
        let (bytes, plans) = generated::fresh(&id, parts)?;
        configs = plans;
        HostMapSource::Msav(bytes)
    };
    let resume = saved.is_some();
    let mode = (!resume).then_some(GameMode::Survival);
    switch_match(
        store,
        peers,
        source,
        id.clone(),
        mode,
        None,
        Some(Launch {
            id,
            resume,
            configs,
            selection,
        }),
    )
}

/// Fresh preset rules use the file's waves/attack flags. Applying the
/// multiplayer survival preset here would enable waves in Onset.
pub(super) fn rules(json: &str, id: &str) -> (WaveRules, Vec<String>) {
    let (mut r, warnings) = crate::network::units::parse_wave_rules_report(json);
    let (planet, _) = playable(id).unwrap();
    if let Some(preset) = preset(id) {
        r.win_wave = preset.capture_wave;
    }
    r.apply_map_spawns();
    r.details.sector = Some(id.to_owned());
    apply_planet(&mut r, planet);
    progress::settings::apply(
        &mut r,
        planet,
        crate::state::campaign::settings::Settings::defaults(planet),
    );
    (r, warnings)
}

/// Both fresh worlds and native sector loads run the planet's rule
/// setter and one WorldLoadEvent. A JSON resume skips these effects.
fn apply_planet(r: &mut WaveRules, planet: &str) {
    let erekir = planet == "erekir";
    r.planet = planet.to_owned();
    r.env = crate::game::campaign::default_environment(planet);
    r.attributes.clear();
    if erekir {
        r.attributes.insert("heat".into(), 0.8);
        r.lighting = false;
        r.only_deposit_core = true;
    } else {
        r.derelict_repair = true;
    }
    r.core_destroy_clear = true;
    r.place_range_check = false;

    r.wave_team = if erekir { 3 } else { 2 };

    r.core_incinerates = true;
    r.infinite_resources = false;
    r.can_game_over = true;
    r.allow_edit_rules = false;
    r.allow_edit_world_processors = false;
    r.world_processor_player_link = false;
    let cloud = if erekir { "ed6542ff" } else { "7457ce7f" };
    r.set_global_rule("cloudColor", &serde_json::json!(cloud))
        .unwrap();
    let enemy = r.team_rules.entry(r.wave_team).or_default();
    enemy.infinite_resources = true;
    enemy.fill_items = true;
    if erekir {
        enemy.build_speed_multiplier *= 0.4;
    } else if enemy.unit_factory_activation_delay == 0. {
        enemy.unit_factory_activation_delay = 7200.;
    }
}

/// Restore the archived game's sector metadata before applying the
/// operator's current campaign settings. The archive owns waveSpacing.
/// Off-world invasions can change the other wave fields after that save.
fn resume_rules(r: &mut WaveRules, id: &str, base: &Base, enemy_core: bool) {
    let (planet, _) = playable(id).unwrap();
    apply_planet(r, planet);
    r.waves_enabled = base.waves;
    r.attack_mode = base.attack || enemy_core;
    r.win_wave = if planet == "erekir" {
        preset(id)
            .map(|p| p.capture_wave)
            .filter(|&wave| wave > 0)
            .unwrap_or(if enemy_core { 0 } else { base.win_wave })
    } else if !r.attack_mode && base.win_wave <= 0 {
        30
    } else {
        base.win_wave
    };
}

/// Read a lost sector as an isolated map. Loading its entities into
/// the new round would revive its units, player bodies and controllers.
fn ruins_world(w: &DynamicWorld, id: &str, base: &Base) -> Result<DynamicWorld> {
    let path = base_path(&w.save_path, id, base)?;
    let template = crate::engine::world_stream::replace_map_from_msav(
        crate::engine::world_stream::embedded_template(),
        &fs::read(&path)?,
    )?;
    let state = crate::state::game_state::GameState {
        simulation_version: w.game_state.simulation_version,
        ..Default::default()
    };
    super::prepare_round(&state, template, id.to_owned(), path, None)
}

pub(super) fn has_powered_launch_pad(w: &DynamicWorld) -> bool {
    let team = w.wave_rules.read().default_team;
    w.tiles.iter().any(|t| {
        t.team == team
            && matches!(t.block, 426 | 427)
            && crate::network::buildings::landing::sample(&t, 0.) > 0.
    })
}

pub(super) fn transition(
    old: &DynamicWorld,
    world: &DynamicWorld,
    launch: Option<Launch>,
    pending: &mut PendingArchives,
) -> Result<Option<GameMode>> {
    let mut campaign = progress::snapshot(old);
    // Fixed launch resources come from the destination's map rules.
    // Select the paying sector before leaving the current one.
    let deployment = launch
        .as_ref()
        .and_then(|next| {
            next.selection
                .as_ref()
                .map(|s| loadout::Deployment::plan(world, &campaign, &next.id, s))
        })
        .transpose()?;
    let previous = campaign.active.clone();
    if let Some(id) = previous.as_deref() {
        let base = campaign.bases.get_mut(id).unwrap();
        if base.has_core {
            base.freight.depart(has_powered_launch_pad(old));
            base.archive = Some(pending.archive(old, id)?);
        } else if id.starts_with("serpulo-")
            && base.origin.is_some()
            && launch.as_ref().is_none_or(|next| next.id != id)
        {
            base.archive = Some(pending.archive(old, id)?);
        }
    }
    if previous.is_some() {
        // Control saves the entity group first. Reset removes its members
        // while the departing sector is still active.
        let team = old.wave_rules.read().default_team;
        campaign.settle_launches(team, &old.game_state.extras.launches.lock());
        campaign.active = None;
    }
    let Some(Launch {
        id,
        resume,
        configs,
        ..
    }) = launch
    else {
        *world.game_state.extras.campaign.lock() = campaign;
        return Ok(None);
    };
    generated::finish(world, configs);
    let planet = playable(&id).unwrap().0;
    let options = campaign.settings_for(planet);
    {
        let rules = world.wave_rules.read();
        if rules.details.sector.as_ref() != Some(&id) || rules.planet != planet {
            return Err(invalid("wrong planet or sector in archive"));
        }
    }
    if resume {
        let wave_team = if planet == "erekir" { 3 } else { 2 };
        let enemy_core = team_core_snapshot(world, wave_team)
            .iter()
            .any(|core| core.health > 0.);
        let base = &campaign.bases[&id];
        let mut rules = world.wave_rules.write();
        resume_rules(&mut rules, &id, base, enemy_core);
        world.game_state.wave.store(base.wave, Ordering::Relaxed);
    }
    let swapped = progress::settings::apply(&mut world.wave_rules.write(), planet, options);
    if swapped {
        let enemy = world.wave_rules.read().wave_team;
        progress::settings::refresh_controllers(world, enemy);
    }
    if !resume {
        *world.game_state.wave_time.write() *= options.difficulty.multipliers().2;
    }
    let rules = world.wave_rules.read();
    let team = rules.default_team;
    let mode = rules.effective_mode();
    drop(rules);
    let restore = if !resume && planet == "serpulo" && !options.clear_on_loss {
        recovery::prepare(
            old,
            world,
            &campaign,
            &id,
            team,
            previous.as_deref() == Some(&id),
        )?
    } else {
        None
    };
    if !team_core_snapshot(world, team)
        .iter()
        .any(|core| core.health > 0.)
    {
        return Err(invalid("the selected map has no living default team core"));
    }
    let location = Origin {
        core: team_core_snapshot(world, team)[0].position,
        preset: preset(&id).map(|p| p.name.to_owned()),
    };
    let cargo = if let Some(design) = deployment {
        *world.game_state.extras.campaign.lock() = campaign.clone();
        Some(design.deploy(&mut campaign, &id, world, team, location.core)?)
    } else {
        None
    };
    let base = campaign.bases.entry(id.clone()).or_default();
    if !resume {
        base.attempts = base.attempts.saturating_add(1);
    }
    let rules = world.wave_rules.read();
    base.has_core = true;
    base.core_size = progress::core_size(world, team);
    base.attack = rules.attack_mode;
    base.win_wave = rules.win_wave;
    base.has_spawns = progress::has_spawns(world);
    base.waves = rules.waves_enabled;
    base.wave = if resume {
        world.game_state.wave.load(Ordering::Relaxed)
    } else {
        1
    };
    drop(rules);
    if let Some(source) = restore {
        progress::ruins::restore(source.world(), world, location.core);
    }
    if !resume || base.origin.is_none() {
        base.origin = Some(location);
    }
    let capacity = core_item_capacity(world, team);
    let mut items = items_for_team_mut(world, team);
    if resume {
        // Off-map spending and deliveries supersede archived ItemModules.
        *items = base.on_return(capacity).to_vec();
    } else if id.starts_with("serpulo-") && !preset(&id).is_some_and(|p| p.add_starting_items) {
        *items = cargo.unwrap_or_default().to_vec();
    }
    base.update_storage(capacity, &items);
    for (item, n) in items.iter().enumerate() {
        if *n > 0 {
            campaign.discover(0, item as i16);
        }
    }
    drop(items);
    campaign.active = Some(id.clone());
    campaign.automatic();
    world.wave_rules.write().details.researched = campaign.visible_research();
    if !resume {
        campaign.bases.get_mut(&id).unwrap().archive = Some(pending.archive(world, &id)?);
    }
    campaign.validate()?;
    *world.game_state.extras.campaign.lock() = campaign;
    Ok(Some(mode))
}

#[cfg(test)]
mod tests;
