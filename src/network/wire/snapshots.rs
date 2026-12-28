//! Match NetServer's serialization scope. Sessions keep their own transport
//! and backpressure. Share a deadline and fog view until an immediate update.
use super::encode::{encode_state_snapshot_for, frame_generated_packet};
use super::visibility::{visible_frames, Scope, View};
use crate::network::{protocol::STATE_SNAPSHOT_PACKET_ID, world::DynamicWorld};
use crate::state::strategy::sync::{Member, SyncGroup};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::io::Result;
use std::sync::{Arc, Weak};
use tokio::{sync::watch, time::Instant};

/// The joining socket writes a fresh block batch over TCP. A periodic
/// datagram sent during that replay could overtake it. Only subscribe a
/// player after the complete batch, including power link corrections.
pub(crate) fn block_replay_complete(world: &DynamicWorld, player: i32) {
    world.strategy.block_ready.lock().insert(player);
}

pub(crate) fn suspend_blocks(world: &DynamicWorld, player: i32) {
    world.strategy.block_ready.lock().remove(&player);
}

pub(crate) fn periodic_blocks(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    supply: Option<std::collections::HashMap<i32, f32>>,
) -> Result<()> {
    let peers: Vec<_> = world
        .strategy
        .block_ready
        .lock()
        .iter()
        .copied()
        .map(crate::network::protocol::connection_for_player)
        .collect();
    if peers.is_empty() {
        return Ok(());
    }
    let power = supply.unwrap_or_else(|| crate::network::economy::compute_power_efficiency(world));
    for frame in super::encode::encode_block_snapshots(world, &power)? {
        out.send_to_group(&peers, &frame);
    }
    Ok(())
}

type Packets = Arc<Series>;

#[derive(Debug, PartialEq)]
pub(crate) struct Series {
    revision: u64,
    pub frames: Vec<Vec<u8>>,
}

/// An immediate update can race another session's periodic deadline. A
/// cached Player from before UnitControl must never be sent afterwards.
/// No world lookups, serialization or await while holding this lock.
pub(crate) fn retire(world: &DynamicWorld) {
    let mut revision = world.game_state.extras.snapshot_revision.write();
    *revision = revision.wrapping_add(1);
}

impl Series {
    pub fn if_current<T>(&self, world: &DynamicWorld, send: impl FnOnce() -> T) -> Option<T> {
        let revision = world.game_state.extras.snapshot_revision.read();
        (*revision == self.revision).then(send)
    }
}

pub(crate) struct Clock {
    pulse: watch::Sender<Instant>,
    batch: Mutex<Option<Batch>>,
}

struct Batch {
    world: Weak<DynamicWorld>,
    due: Instant,
    views: BTreeMap<Option<u8>, Packets>,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            pulse: watch::Sender::new(Instant::now()),
            batch: Mutex::default(),
        }
    }
}

impl Clock {
    pub fn subscribe(&self) -> watch::Receiver<Instant> {
        self.pulse.subscribe()
    }

    /// Serialize a complete frame under the simulation boundary. A slow
    /// session receives only the most recent batch when it can write again.
    pub fn publish(&self, world: &Arc<DynamicWorld>, due: Instant) -> Result<()> {
        if self.pulse.receiver_count() == 0 || world.player_sessions.is_empty() {
            return Ok(());
        }
        if world.wave_rules.read().fog {
            let players: Vec<_> = world.player_sessions.iter().map(|p| p.clone()).collect();
            let mut seen = [false; 256];
            for player in players {
                let team = super::auth::player_team(world, &player);
                if !std::mem::replace(&mut seen[usize::from(team)], true) {
                    self.for_view(world, Some(team), due)?;
                }
            }
        } else {
            self.for_view(world, None, due)?;
        }
        self.pulse.send_replace(due);
        Ok(())
    }

    pub fn current(
        &self,
        world: &Arc<DynamicWorld>,
        team: Option<u8>,
        due: Instant,
    ) -> Option<Packets> {
        let view = View::new(world, team);
        let cache = self.batch.lock();
        let batch = cache.as_ref()?;
        if batch.due != due || !std::ptr::eq(batch.world.as_ptr(), Arc::as_ptr(world)) {
            return None;
        }
        batch.views.get(&view.team).cloned()
    }

    pub fn for_view(
        &self,
        world: &Arc<DynamicWorld>,
        team: Option<u8>,
        due: Instant,
    ) -> Result<Packets> {
        let revision = *world.game_state.extras.snapshot_revision.read();
        let view = View::new(world, team);
        let key = view.team;
        let mut cache = self.batch.lock();
        let batch = match cache.as_mut() {
            Some(batch)
                if batch.due == due && std::ptr::eq(batch.world.as_ptr(), Arc::as_ptr(world)) =>
            {
                batch
            }
            _ => cache.insert(Batch {
                world: Arc::downgrade(world),
                due,
                views: BTreeMap::new(),
            }),
        };
        if let Some(frames) = batch.views.get(&key).filter(|p| p.revision == revision) {
            return Ok(frames.clone());
        }
        let state = encode_state_snapshot_for(&world.game_state, Some(world))?;
        let mut frames = vec![frame_generated_packet(
            STATE_SNAPSHOT_PACKET_ID,
            &state,
            true,
        )?];
        for (kind, data) in visible_frames(world, view, Scope::All)? {
            frames.push(frame_generated_packet(kind, &data, true)?);
        }
        let packets = Arc::new(Series { revision, frames });
        batch.views.insert(key, packets.clone());
        Ok(packets)
    }
}

/// Record boundaries before splitting the stream. The normal encoder
/// visits one type at a time. NetServer measures batches in Groups.sync
/// order across all types. Directed replies retain their original order.
#[derive(Default)]
pub(super) struct Entities {
    pub data: Vec<u8>,
    records: Vec<(Member, std::ops::Range<usize>)>,
    order: Option<SyncGroup>,
    single: bool,
}

impl Entities {
    pub fn periodic(order: &SyncGroup) -> Self {
        Self {
            order: Some(order.clone()),
            ..Self::default()
        }
    }

    pub fn single_player() -> Self {
        Self {
            single: true,
            ..Self::default()
        }
    }

    pub fn complete(&mut self, actor: Member) {
        let start = self.records.last().map_or(0, |(_, range)| range.end);
        self.records.push((actor, start..self.data.len()));
    }

    pub fn finish(mut self) -> Result<Vec<Vec<u8>>> {
        if let Some(order) = self.order {
            order.order(&mut self.records, |&(actor, _)| actor);
        }
        let mut payloads = Vec::new();
        let mut start = 0;
        let mut size = 0;
        for (i, (_, record)) in self.records.iter().enumerate() {
            size += record.len();
            if i + 1 == self.records.len()
                || (!self.single && size > super::encode::ENEMY_SNAPSHOT_BATCH_BYTES)
            {
                let count = i + 1 - start;
                let mut packet = Vec::with_capacity(size + 4);
                for n in [count, size] {
                    let length = i16::try_from(n).map_err(|_| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "entity batch too large",
                        )
                    })?;
                    packet.extend_from_slice(&length.to_be_bytes());
                }
                for (_, range) in &self.records[start..=i] {
                    packet.extend_from_slice(&self.data[range.clone()]);
                }
                payloads.push(packet);
                start = i + 1;
                size = 0;
            }
        }
        Ok(payloads)
    }
}
