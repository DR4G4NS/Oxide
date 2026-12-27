//! Host-owned progress is opt-in and scoped to a checkpoint. Ordinary maps
//! can use Rules.sector or Rules.researched without granting technologies.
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

pub(crate) fn managed(w: &DynamicWorld) -> bool {
    w.game_state.extras.campaign.lock().active.is_some()
}

fn invalid(msg: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, msg.to_owned())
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
        drop(rules);
        if w.game_state.game_over.load(Ordering::Acquire) || !super::outcome::alive(w, team) {
            base.lose();
        } else {
            base.has_core = true;
            base.update_storage(core_item_capacity(w, team), &items_for_team(w, team));
        }
    }
    campaign
}

/// Server progress is the source for reconnects. Notifications contain a
/// content-type byte as well as an ID, even for items and sector presets.
fn publish(w: &DynamicWorld, out: &dyn FrameEmit, entries: Vec<&Node>) {
    if entries.is_empty() {
        return;
    }
    let researched = w.game_state.extras.campaign.lock().visible_research();
    w.wave_rules.write().details.researched = researched;
    w.persistence_dirty.store(true, Ordering::Release);
    for entry in entries {
        if let Ok(frame) = encode_researched_frame(entry.kind, entry.id) {
            out.broadcast(frame);
        }
    }
}

pub(crate) fn lost(w: &DynamicWorld) {
    let mut campaign = w.game_state.extras.campaign.lock();
    if let Some(id) = campaign.active.clone() {
        campaign.bases.get_mut(&id).unwrap().lose();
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
    let grants = campaign.automatic();
    drop(campaign);
    publish(w, out, grants);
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
            "campaign active={} unlocked={} projects={}",
            campaign.active.as_deref().unwrap_or("none"),
            campaign.unlocked.len(),
            campaign.paid.len()
        );
        for (key, base) in &campaign.bases {
            let _=write!(text,"\n{key} core={} captured={} captures={} losses={} wave={} destination={} items={:?}",base.has_core,base.captured(),base.captures,base.losses,base.wave,base.destination.as_deref().unwrap_or("none"),base.items);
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
        CampaignCommand::Research(name) => {
            let team = w.wave_rules.read().default_team;
            let mut items = items_for_team_mut(w, team);
            let before = campaign.bases[&id].items;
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
                *n -= before[i] - campaign.bases[&id].items[i];
            }
            (
                format!(
                    "campaign research {name} finished={} spent={:?}",
                    payment.finished, payment.spent
                ),
                payment.unlocked,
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
