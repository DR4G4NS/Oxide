//! Ephemeral plan previews belong to the player, independently of the
//! controlled unit, construction queue and persisted team rebuild plans.
use bytes::Bytes;
use std::time::{Duration, Instant};

pub(crate) const LIMIT: usize = 1_000;
const COMMIT_AGE: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub(crate) struct Preview {
    incoming: i32,
    opened: Option<Instant>,
    pending: Vec<Bytes>,
    current: Vec<Bytes>,
    outgoing: i32,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            incoming: -1,
            opened: None,
            pending: Vec::new(),
            current: Vec::new(),
            outgoing: 0,
        }
    }
}

impl Preview {
    pub fn receive(&mut self, now: Instant, group: i32, plans: impl Iterator<Item = Bytes>) {
        if group > self.incoming {
            self.incoming = group;
            self.opened = Some(now);
            self.pending.clear();
        } else if group < self.incoming || self.opened.is_none() {
            return;
        }
        self.pending.extend(plans.take(LIMIT - self.pending.len()));
    }

    /// A group closes at the first poll after its window. More fragments
    /// are accepted until that poll, even when they arrive past 100 ms.
    pub fn sample(&mut self, now: Instant) -> (i32, &[Bytes]) {
        if self
            .opened
            .is_some_and(|start| now.saturating_duration_since(start) >= COMMIT_AGE)
        {
            std::mem::swap(&mut self.current, &mut self.pending);
            self.pending.clear();
            self.opened = None;
        }
        let group = self.outgoing;
        self.outgoing = group.wrapping_add(1);
        (group, &self.current)
    }
}
