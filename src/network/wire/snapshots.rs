//! Match NetServer's serialization scope. Sessions keep their own transport
//! and backpressure. The world, deadline and fog view identify a shared batch.
use super::encode::{encode_state_snapshot_for, frame_generated_packet};
use super::visibility::{visible_frames, Scope, View};
use crate::network::{protocol::STATE_SNAPSHOT_PACKET_ID, world::DynamicWorld};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::io::Result;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::time::{Instant, Interval, MissedTickBehavior};

type Packets = Arc<[Vec<u8>]>;

pub(crate) struct Clock {
    epoch: Instant,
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
            epoch: Instant::now(),
            batch: Mutex::default(),
        }
    }
}

impl Clock {
    pub fn schedule(&self, millis: i32) -> Interval {
        // A nonpositive interval in NetServer means every update. Bound it
        // by the nominal game clock instead of spinning even while paused.
        let step =
            Duration::from_millis(millis.max(0) as u64).max(Duration::from_secs_f64(1. / 60.));
        let now = Instant::now();
        let offset = (now.duration_since(self.epoch).as_nanos() % step.as_nanos()) as u64;
        let mut timer = tokio::time::interval_at(now + step - Duration::from_nanos(offset), step);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        timer
    }

    pub fn for_view(
        &self,
        world: &Arc<DynamicWorld>,
        team: Option<u8>,
        due: Instant,
    ) -> Result<Packets> {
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
        if let Some(frames) = batch.views.get(&key) {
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
        let packets: Packets = frames.into();
        batch.views.insert(key, packets.clone());
        Ok(packets)
    }
}

/// A packet can end after *any* complete Syncc, including the ship before
/// its Player. Join and immediate single-player RPCs retain their old shape.
#[derive(Default)]
pub(super) struct Entities {
    pub data: Vec<u8>,
    count: usize,
    single: bool,
    payloads: Vec<Vec<u8>>,
}

impl Entities {
    pub fn single_player() -> Self {
        Self {
            single: true,
            ..Self::default()
        }
    }

    pub fn complete(&mut self) -> Result<()> {
        self.count += 1;
        if !self.single && self.data.len() > super::encode::ENEMY_SNAPSHOT_BATCH_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        use std::io::{Error, ErrorKind};
        let width = |n| {
            i16::try_from(n)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "entity batch too large"))
        };
        let mut packet = Vec::with_capacity(self.data.len() + 4);
        packet.extend_from_slice(&width(self.count)?.to_be_bytes());
        packet.extend_from_slice(&width(self.data.len())?.to_be_bytes());
        packet.append(&mut self.data);
        self.payloads.push(packet);
        self.count = 0;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<Vec<u8>>> {
        if self.count > 0 {
            self.flush()?;
        }
        Ok(self.payloads)
    }
}
