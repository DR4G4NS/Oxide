//! Wire-side outbound constants and the chat rate limiter.
//! Socket delivery lives in `crate::network::outbound` so this module does
//! not depend on the listener adapter.

pub const OUTBOUND_QUEUE_CAPACITY: usize = 2048;

pub(crate) const BLOCK_SNAPSHOT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6);
pub(crate) const HEALTH_SYNC_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
pub(crate) const MAX_SNAPSHOT_SIZE: usize = 800;
pub(crate) const SLOW_CONSUMER_DROP_LIMIT: u64 = 4096;

/// Session snapshots are cloned on every packet. All copies for one
/// connection share a single chat window.
#[derive(Clone, Debug)]
pub struct ChatRateLimiter(std::sync::Arc<parking_lot::Mutex<Window>>);

#[derive(Debug)]
struct Window {
    last: Option<std::time::Instant>,
    count: u32,
}

impl Default for ChatRateLimiter {
    fn default() -> Self {
        Self(std::sync::Arc::new(parking_lot::Mutex::new(Window {
            last: None,
            count: 0,
        })))
    }
}

impl ChatRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allow(&mut self, window_ms: u64, limit: u32) -> bool {
        self.allow_at(std::time::Instant::now(), i128::from(window_ms), limit)
    }

    #[cfg(test)]
    pub(crate) fn advance_window(&self, elapsed: std::time::Duration) {
        let mut window = self.0.lock();
        window.last = window.last.map(|start| start - elapsed);
    }

    pub(super) fn allow_at(&self, now: std::time::Instant, window_ms: i128, limit: u32) -> bool {
        let mut window = self.0.lock();
        if window.last.is_none_or(|start| {
            now.saturating_duration_since(start).as_millis() as i128 > window_ms
        }) {
            window.last = Some(now);
            window.count = 0;
        }
        window.count = window.count.saturating_add(1);
        window.count <= limit
    }
}

#[test]
fn arc_ratekeeper_opens_at_first_use_and_keeps_the_boundary_in_the_old_window() {
    use std::time::{Duration, Instant};
    let start = Instant::now() + Duration::from_secs(10);
    let limiter = ChatRateLimiter::new();
    assert!(limiter.allow_at(start, 2000, 1));
    assert!(!limiter.allow_at(start + Duration::from_millis(2000), 2000, 1));
    assert!(limiter.allow_at(start + Duration::from_millis(2001), 2000, 1));
    assert!(!limiter.allow_at(start + Duration::from_millis(2001), 2000, 0));
    // A zero cooldown still groups calls in the same millisecond.
    assert!(!limiter.allow_at(start + Duration::from_millis(2001), 0, 2));
    assert!(limiter.allow_at(start + Duration::from_millis(2002), 0, 2));
}
