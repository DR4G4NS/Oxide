//! Team plan previews use a half-second wall clock, including during a
//! pause. The server sends its own group numbers and re-chunks records.
use super::auth::player_team;
use crate::network::{
    decoders::{decode_preview_records, encode_client_plan_snapshot_received},
    outbound::FrameEmit,
    protocol::connection_for_player,
    simulation::teams::assignment::ordered_sessions,
    world::DynamicWorld,
};
use bytes::Bytes;
use std::{io, time::Instant};

const CHUNK: usize = 75;

pub(crate) fn receive(
    w: &DynamicWorld,
    actor: i32,
    payload: &[u8],
    now: Instant,
) -> io::Result<()> {
    let (id, plans, ends) = decode_preview_records(payload, w.game_state.simulation_version)?;
    let raw = Bytes::from(plans);
    let mut offset = 2; // skip the input count
    let records = ends.into_iter().map(|end| {
        let record = raw.slice(offset..end);
        offset = end;
        record
    });
    w.strategy
        .previews
        .entry(actor)
        .or_default()
        .receive(now, id, records);
    Ok(())
}

fn encode(sender: i32, id: i32, records: &[Bytes]) -> io::Result<Vec<u8>> {
    let mut payload = Vec::with_capacity(2 + records.len() * 12);
    payload.extend_from_slice(&(records.len() as i16).to_be_bytes());
    for record in records {
        payload.extend_from_slice(record);
    }
    encode_client_plan_snapshot_received(sender, id, &payload)
}

#[derive(Default)]
pub(crate) struct Clock {
    last: Option<Instant>,
}

impl Clock {
    pub(crate) fn poll(
        &mut self,
        w: &DynamicWorld,
        out: &dyn FrameEmit,
        now: Instant,
    ) -> io::Result<()> {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last).as_millis() <= 500)
            || w.player_sessions.is_empty()
        {
            return Ok(());
        }
        self.last = Some(now);
        let roster: Vec<_> = ordered_sessions(w)
            .iter()
            .map(|p| (p.id, player_team(w, p)))
            .collect();
        let mut recipients = Vec::new();
        let mut frames = Vec::new();
        for &(sender, team) in &roster {
            recipients.clear();
            recipients.extend(
                roster
                    .iter()
                    .filter(|&&(id, side)| id != sender && side == team)
                    .map(|&(id, _)| connection_for_player(id)),
            );
            frames.clear();
            {
                // Even a lone player advances their outgoing sequence.
                let mut state = w.strategy.previews.entry(sender).or_default();
                let (id, plans) = state.sample(now);
                if recipients.is_empty() {
                    continue;
                }
                if plans.is_empty() {
                    frames.push(encode(sender, id, plans)?);
                } else {
                    for chunk in plans.chunks(CHUNK) {
                        frames.push(encode(sender, id, chunk)?);
                    }
                }
            }
            for frame in &frames {
                for &target in &recipients {
                    out.enqueue_to(target, frame.clone(), false);
                }
            }
        }
        Ok(())
    }
}
