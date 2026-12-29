//! Host-owned progress is opt-in and scoped to a checkpoint. Ordinary maps
//! can use Rules.sector or Rules.researched without granting technologies.
mod invasions;
pub(crate) mod ruins;
pub(crate) mod settings;
use crate::{
    game::campaign::{resolve_sector, tree::Node},
    network::{
        core_inventory::core_item_capacity,
        economy::{items_for_team, items_for_team_mut},
        outbound::FrameEmit,
        wire::calls::encode_researched_frame,
        world::DynamicWorld,
    },
    state::{campaign::Campaign, CampaignCommand},
};
use std::{
    fmt::Write,
    io::{Error, ErrorKind, Result},
    sync::atomic::Ordering,
};

#[cfg(test)]
pub(crate) fn test_base(w: &DynamicWorld, id: &str) {
    w.wave_rules.write().details.sector = Some(id.to_owned());
    let mut campaign = w.game_state.extras.campaign.lock();
    campaign.active = Some(id.to_owned());
    campaign.bases.insert(
        id.to_owned(),
        crate::state::campaign::Base {
            has_core: true,
            archive: Some(1),
            ..Default::default()
        },
    );
}

#[cfg(test)]
pub(crate) fn record_deltas(w: &DynamicWorld, data: &mut Vec<u8>, item: i16) {
    use crate::network::codec::Writes;
    let mut campaign = w.game_state.extras.campaign.lock();
    let f = campaign.freight().expect("active sector");
    data.write_i(f.core_delta(item as usize)).unwrap();
    data.write_i(f.production_delta(item as usize)).unwrap();
}

/// A captured sector retires every AI-only team, independently of the
/// delayed cleanup scheduled for the former enemy base. Count connected
/// players here, including those waiting for a replacement body.
pub(super) fn garrison(w: &DynamicWorld) -> Option<[bool; 256]> {
    let rules = w.wave_rules.read_recursive();
    if rules.details.sector.is_none()
        || rules.waves_enabled
        || rules.attack_mode
        || rules.pvp
        || w.game_state.game_over.load(Ordering::Relaxed)
    {
        return None;
    }
    let mut keep = [false; 256];
    keep[usize::from(rules.default_team)] = true;
    drop(rules);
    let sessions: Vec<_> = w.player_sessions.iter().map(|p| p.clone()).collect();
    for player in &sessions {
        keep[usize::from(super::player_team(w, player))] = true;
    }
    Some(keep)
}

pub(crate) fn managed(w: &DynamicWorld) -> bool {
    w.game_state.extras.campaign.lock().active.is_some()
}

fn invalid(msg: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, msg.to_owned())
}

pub(crate) fn core_size(w: &DynamicWorld, team: u8) -> u8 {
    crate::network::world::team_core_snapshot(w, team)
        .iter()
        .filter(|c| c.health > 0.)
        .map(|c| crate::game::content::block_size(c.block))
        .max()
        .unwrap_or(0)
}

pub(crate) fn has_spawns(w: &DynamicWorld) -> bool {
    !w.enemy_spawns.read().is_empty()
}

/// Update the departing sector from the final frame, including the shared
/// item module. This copy can be discarded if the next map fails to load.
pub(crate) fn snapshot(w: &DynamicWorld) -> Campaign {
    let mut campaign = w.game_state.extras.campaign.lock().clone();
    if let Some(active) = campaign.active.as_ref() {
        let rules = w.wave_rules.read();
        let team = rules.default_team;
        let base = campaign
            .bases
            .get_mut(active)
            .expect("validated active sector");
        base.wave = w.game_state.wave.load(Ordering::Relaxed);
        base.waves = rules.waves_enabled;
        base.attack = rules.attack_mode;
        base.win_wave = rules.win_wave;
        base.has_spawns = has_spawns(w);
        drop(rules);
        if !base.has_core
            || w.game_state.game_over.load(Ordering::Acquire)
            || !super::outcome::alive(w, team)
        {
            base.lose();
        } else {
            base.has_core = true;
            base.core_size = core_size(w, team);
            base.update_storage(core_item_capacity(w, team), &items_for_team(w, team));
        }
    }
    campaign
}

/// Server progress is the source for reconnects. Notifications contain a
/// content-type byte as well as an ID, even for items and sector presets.
fn publish(w: &DynamicWorld, out: &dyn FrameEmit, entries: Vec<&Node>) {
    publish_content(
        w,
        out,
        entries.into_iter().map(|n| (n.kind, n.id)).collect(),
    );
}

fn publish_content(w: &DynamicWorld, out: &dyn FrameEmit, entries: Vec<(u8, i16)>) {
    if entries.is_empty() {
        return;
    }
    let researched = w.game_state.extras.campaign.lock().visible_research();
    w.wave_rules.write().details.researched = researched;
    w.persistence_dirty.store(true, Ordering::Release);
    for (kind, id) in entries {
        if let Ok(frame) = encode_researched_frame(kind, id) {
            out.broadcast(frame);
        }
    }
}

/// Building.produced and dumpLiquid can run deep inside routing. Do
/// not broadcast or acquire a write guard on the rules in that context.
pub(crate) fn produced(w: &DynamicWorld, team: u8, kind: u8, id: i16, amount: i32) {
    {
        let rules = w.wave_rules.read_recursive();
        if rules.details.sector.is_none() || rules.default_team != team {
            return;
        }
    }
    let mut campaign = w.game_state.extras.campaign.lock();
    if campaign.active.is_some() {
        if kind == 0 && amount > 0 {
            if let Some(freight) = campaign.freight() {
                freight.produce(id, amount);
            }
        }
        if campaign.discover(kind, id).is_some() {
            campaign.notify.push((kind, id));
        }
    }
}

/// StatusComp discovers even a hostile or immediately reactive effect.
/// The caller has already rejected immunity and explicit removals.
pub(crate) fn observed_status(w: &DynamicWorld, id: i16) {
    if w.wave_rules.read_recursive().details.sector.is_none() {
        return;
    }
    let mut progress = w.game_state.extras.campaign.lock();
    if progress.active.is_some() && progress.effects.insert(id) {
        progress.notify.push((5, id));
    }
}

/// A unit completing a mining cycle records raw production even before
/// the pickup has reached a core. It does not unlock the item yet.
pub(crate) fn mined(w: &DynamicWorld, team: u8, item: i16) {
    let rules = w.wave_rules.read_recursive();
    if rules.details.sector.is_some() && rules.default_team == team {
        if let Some(freight) = w.game_state.extras.campaign.lock().freight() {
            freight.produce(item, 1);
        }
    }
}

/// Only transfers through the live core count as sector production.
/// Direct changes such as construction and research do not.
pub(crate) fn core_delta(w: &DynamicWorld, team: u8, item: i16, amount: i32) {
    let rules = w.wave_rules.read_recursive();
    if rules.details.sector.is_some() && rules.default_team == team && amount != 0 {
        if let Some(freight) = w.game_state.extras.campaign.lock().freight() {
            freight.core(item, amount);
        }
    }
}

/// LaunchPayload is serializable but absent from periodic sync packets.
pub(crate) fn add_launch(w: &DynamicWorld, flight: crate::state::launch::Flight) {
    let id = flight.id;
    w.game_state.extras.launches.lock().push(flight);
    w.strategy
        .synced
        .add(crate::state::strategy::sync::Member::Launch(id));
}

pub(crate) fn advance(w: &DynamicWorld, dt: f32) -> bool {
    let extras = &w.game_state.extras;
    let now = *w.game_state.simulation_time.read();
    let mut launches = extras.launches.lock();
    let flying = !launches.is_empty();
    let (landed, draws) = crate::state::launch::Flight::advance(&mut launches, now, dt);
    drop(launches);
    for flight in &landed {
        w.strategy
            .synced
            .remove(crate::state::strategy::sync::Member::Launch(flight.id));
    }
    if draws > 0 {
        let mut state = extras.destruction.lock();
        for _ in 0..draws {
            state.rand.next_float();
        }
    }
    let rules = w.wave_rules.read();
    let team = rules.default_team;
    let sector = rules
        .details
        .sector
        .as_deref()
        .and_then(crate::game::campaign::grid::get);
    drop(rules);
    let mut campaign = extras.campaign.lock();
    if campaign.active.is_none() && sector.is_none() {
        return flying;
    }
    let (before, after) = campaign.advance_clock(dt);
    let (incoming, due) = campaign.advance(dt);
    if !landed.is_empty() {
        campaign.settle_launches(team, &landed);
    }
    drop(campaign);
    if due {
        invasions::turn(w);
    }
    if let Some(darkness) =
        sector.and_then(|s| crate::game::campaign::sunlight::darkness(s, before, after))
    {
        // Clients derive this from the universe seconds in StateSnapshot.
        // No extra global SetRules is sent for each fractional change.
        let mut rules = w.wave_rules.write();
        rules.ambient_light.get_or_insert([0.01, 0.01, 0.04, 0.99])[3] = darkness;
        rules.lighting = darkness > 0.000001;
    }
    if incoming.iter().any(|n| *n != 0) {
        let team = w.wave_rules.read().default_team;
        let cap = core_item_capacity(w, team);
        let mut items = items_for_team_mut(w, team);
        for (item, n) in items.iter_mut().zip(incoming) {
            if n > 0 {
                *item = item.saturating_add(n).min(cap);
            }
        }
    }
    true
}

/// Control.update also discovers items already in a player's core while
/// paused. Collect the live module before locking progress, then deliver
/// each new content ID once, even if many buildings produced it.
pub(crate) fn discoveries(w: &DynamicWorld, out: &dyn FrameEmit) {
    if !managed(w) || w.game_state.game_over.load(Ordering::Acquire) {
        return;
    }
    let team = w.wave_rules.read().default_team;
    // Control only observes the registered core's inventory. Legacy
    // storage can still hold old items after losing the last core.
    let amounts = (core_size(w, team) != 0).then(|| items_for_team(w, team));
    let mut campaign = w.game_state.extras.campaign.lock();
    let mut grants = std::mem::take(&mut campaign.notify);
    for (item, n) in amounts.into_iter().flatten().enumerate() {
        if n > 0 && campaign.discover(0, item as i16).is_some() {
            grants.push((0, item as i16));
        }
    }
    if grants.iter().any(|(kind, _)| *kind != 5) {
        grants.extend(campaign.automatic().into_iter().map(|n| (n.kind, n.id)));
    }
    drop(campaign);
    publish_content(w, out, grants);
}

/// ConstructBlock discards whole accumulated refunds for locked items.
/// Client hints in Rules.researched never grant a campaign refund.
pub(crate) fn refund(w: &DynamicWorld, item: usize) -> bool {
    let progress = w.game_state.extras.campaign.lock();
    progress.active.is_none()
        || crate::logic::item_name_from_id(item as i16).is_some_and(|name| progress.has(name))
}

pub(crate) fn lost(w: &DynamicWorld) {
    let mut campaign = w.game_state.extras.campaign.lock();
    if let Some(id) = campaign.active.clone() {
        campaign.bases.get_mut(&id).unwrap().lose();
        if let Some(s) = campaign.statistics_mut() {
            s.sectors_lost = s.sectors_lost.saturating_add(1);
        }
    }
}

pub(crate) fn captured(w: &DynamicWorld, out: &dyn FrameEmit) {
    let mut campaign = w.game_state.extras.campaign.lock();
    let Some(id) = campaign.active.clone() else {
        return;
    };
    let base = campaign.bases.get_mut(&id).unwrap();
    if !base.has_core || w.game_state.game_over.load(Ordering::Acquire) {
        return;
    }
    base.capture();
    if let Some(s) = campaign.statistics_mut() {
        s.sectors_captured = s.sectors_captured.saturating_add(1);
    }
    let grants = campaign.automatic();
    drop(campaign);
    publish(w, out, grants);
}

fn total(table: &std::collections::BTreeMap<i16, u32>) -> u64 {
    table.values().copied().map(u64::from).sum()
}

/// Handle a trusted research, launch destination or status request at a
/// simulation boundary. No snapshot is written to an inactive world.
pub(crate) fn command(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    request: CampaignCommand,
) -> Result<String> {
    let mut campaign = snapshot(w);
    if request == CampaignCommand::Status {
        let mut text = format!(
            "campaign active={} unlocked={} projects={} pads={}",
            campaign.active.as_deref().unwrap_or("none"),
            campaign.unlocked.len(),
            campaign.paid.len(),
            if campaign.legacy() {
                "legacy"
            } else {
                "modern"
            }
        );
        let _ = write!(text, " seconds={}", campaign.seconds);
        for planet in ["serpulo", "erekir"] {
            let s = campaign.settings_for(planet);
            let _ = write!(
                text,
                "\n{planet} difficulty={} fog={} hideSpawns={} randomWaveAI={} pauseDisabled={}",
                format!("{:?}", s.difficulty).to_lowercase(),
                s.fog,
                s.hide_spawns,
                s.random_wave_ai,
                s.pause_disabled
            );
            if planet == "serpulo" {
                let _ = write!(
                    text,
                    " rtsAI={} sectorInvasion={} clearSectorOnLose={}",
                    s.rts_ai, s.invasions, s.clear_on_loss
                );
            }
            if let Some(p) = campaign.statistics.get(planet) {
                let _ = write!(
                    text,
                    " captures={} losses={} waves={} built={} dismantled={} destroyed={} enemyBuildings={} produced={} unitsLost={} enemyUnits={}",
                    p.sectors_captured, p.sectors_lost, p.waves_lasted,
                    total(&p.buildings_built), total(&p.buildings_deconstructed),
                    total(&p.buildings_destroyed), total(&p.enemy_buildings_destroyed),
                    total(&p.units_produced), total(&p.units_destroyed), total(&p.enemy_units_destroyed),
                );
            }
        }
        for (key, base) in &campaign.bases {
            let _ = write!(
                text,
                "\n{key} core={} captured={} captures={} losses={} wave={} destination={} from={} attempts={} core_size={} hostile_neighbors={} items={:?} invaded={} minutes={} win_wave={}",
                base.has_core, base.captured(), base.captures, base.losses, base.wave,
                base.destination.as_deref().unwrap_or("none"), base.launched_from.as_deref().unwrap_or("none"), base.attempts, base.core_size, campaign.enemy_neighbors(key),base.stock(), base.invaded, base.minutes_captured, base.win_wave
            );
            if base.destination.is_some() {
                let _ = write!(text, " per_second={:?}", base.freight.exports());
            }
        }
        for (key, paid) in &campaign.paid {
            let _ = write!(text, "\n{key} paid={paid:?}");
        }
        return Ok(text);
    }
    let id = campaign
        .active
        .clone()
        .ok_or_else(|| invalid("start a campaign sector first"))?;
    let (message, grants) = match request {
        CampaignCommand::Rule { key, value } => {
            let (planet, _) = crate::game::campaign::playable(&id).unwrap();
            (
                settings::change(w, out, &mut campaign, planet, &key, &value)?,
                vec![],
            )
        }
        CampaignCommand::Research(name) => {
            let team = w.wave_rules.read().default_team;
            let mut items = items_for_team_mut(w, team);
            let before = campaign.bases[&id].stock();
            // An ingress path from a client can run between the snapshot
            // and this lock. Remove only the amount this operation spent.
            if before
                .iter()
                .enumerate()
                .any(|(i, &n)| items.get(i).copied().unwrap_or(0) < n)
            {
                return Err(invalid("core inventory changed during research"));
            }
            let payment = campaign.research(&id, &name)?;
            for (i, n) in items.iter_mut().enumerate().take(before.len()) {
                *n -= before[i] - campaign.bases[&id].amount(i);
            }
            (
                format!(
                    "campaign research {name} finished={} spent={:?}",
                    payment.finished, payment.spent
                ),
                payment.unlocked,
            )
        }
        CampaignCommand::Pads { legacy } => {
            if !id.starts_with("serpulo-") {
                return Err(invalid("launch pads require a Serpulo sector"));
            }
            campaign.legacy_pads = legacy;
            (
                format!("campaign pads {}", if legacy { "legacy" } else { "modern" }),
                vec![],
            )
        }
        CampaignCommand::Export(target) => {
            let target = resolve_sector(&target).ok_or_else(|| invalid("unknown destination"))?;
            campaign.set_destination(&id, &target)?;
            (format!("campaign export {id} -> {target}"), vec![])
        }
        _ => return Err(invalid("invalid campaign operation")),
    };
    *w.game_state.extras.campaign.lock() = campaign;
    publish(w, out, grants);
    w.persistence_dirty.store(true, Ordering::Release);
    Ok(message)
}
