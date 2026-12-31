//! The headless server keeps two clocks. Logic and joins use the full
//! elapsed time. Simulation updates use at most four ticks per frame,
//! even on a slow server. Arc publishes the latter clock as a float.
use parking_lot::{
    MappedRwLockReadGuard, MappedRwLockWriteGuard, RwLock, RwLockReadGuard, RwLockWriteGuard,
};

pub(crate) const MAX_SERVER_DELTA: f32 = 4.;

#[derive(Default, Debug)]
pub struct SimulationClock(RwLock<Frame>);

#[derive(Default, Debug)]
struct Frame {
    visible: f32,
    accumulated: Option<ClockValue>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ClockValue {
    pub tick: f64,
    pub timers: f64,
}

impl Frame {
    fn snapshot(&self) -> ClockValue {
        let start = f64::from(self.visible);
        self.accumulated.unwrap_or(ClockValue {
            tick: start,
            timers: start,
        })
    }

    fn restore(&mut self, value: ClockValue) {
        self.visible = value.timers as f32;
        self.accumulated = Some(value);
    }
}

impl SimulationClock {
    pub fn read(&self) -> MappedRwLockReadGuard<'_, f32> {
        RwLockReadGuard::map(self.0.read(), |t| &t.visible)
    }

    /// Set both clocks together at process startup or in a test fixture.
    pub fn write(&self) -> MappedRwLockWriteGuard<'_, f32> {
        RwLockWriteGuard::map(self.0.write(), |t| {
            t.accumulated = None;
            &mut t.visible
        })
    }

    /// An MSAV records GameState.tick as a float. Loading it or starting
    /// a new round leaves Arc's process-wide interval timers running.
    pub(crate) fn set_round_tick(&self, tick: f32) {
        let mut frame = self.0.write();
        let timers = frame.snapshot().timers;
        frame.restore(ClockValue {
            tick: f64::from(tick),
            timers,
        });
    }

    pub fn tick(&self) -> f64 {
        self.snapshot().tick
    }

    pub(crate) fn snapshot(&self) -> ClockValue {
        self.0.read().snapshot()
    }

    pub(crate) fn restore(&self, time: ClockValue) {
        self.0.write().restore(time);
    }

    /// Both deltas are floats. Accumulate each in double precision to
    /// avoid freezing short-tick timers after several days of uptime.
    pub(crate) fn advance(&self, elapsed: f32) -> f32 {
        let dt = elapsed.min(MAX_SERVER_DELTA);
        let mut frame = self.0.write();
        let mut time = frame.snapshot();
        time.tick += f64::from(elapsed);
        time.timers += f64::from(dt);
        frame.restore(time);
        dt
    }
}

/// Arc headless graphics reports a count over a completed time window.
/// Pausing game time does not pause the headless application.
#[derive(Default)]
pub(crate) struct FrameRate {
    start: Option<std::time::Instant>,
    frames: u8,
    last: u8,
}

impl FrameRate {
    pub(crate) fn sample(&mut self, now: std::time::Instant) -> u8 {
        let start = self.start.get_or_insert(now);
        if now.duration_since(*start) >= std::time::Duration::from_secs(1) {
            self.last = self.frames;
            self.frames = 0;
            *start = now;
        }
        self.frames = self.frames.saturating_add(1);
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_time_survives_long_games_resets_and_rounded_timers() {
        let clock = SimulationClock::default();
        for start in [0., 1_553_214.35, 16_777_216., 68_700_001.125] {
            let mut expected = ClockValue {
                tick: start,
                timers: start,
            };
            clock.restore(expected);
            for dt in [0.1f32, 1. / 3., 2.765, 1.2, 0.001, 0., 0.25, 6., 30., 120.]
                .into_iter()
                .cycle()
                .take(60000)
            {
                expected.tick += f64::from(dt);
                expected.timers += f64::from(dt.min(4.));
                assert_eq!(clock.advance(dt), dt.min(4.));
                assert_eq!(clock.snapshot(), expected);
                assert_eq!(*clock.read(), expected.timers as f32);
            }
            *clock.write() = 0.;
            assert_eq!(clock.tick(), 0.);
            assert_eq!(clock.snapshot().timers, 0.);
        }
    }

    #[test]
    fn network_rate_samples_actual_frames_before_counting_the_current_one() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let mut rate = FrameRate::default();
        for i in 0..20 {
            assert_eq!(rate.sample(start + Duration::from_millis(i * 50)), 0);
        }
        for i in 0..500 {
            assert_eq!(rate.sample(start + Duration::from_millis(1000 + i * 2)), 20);
        }
        assert_eq!(rate.sample(start + Duration::from_secs(2)), 255);
        assert_eq!(rate.sample(start + Duration::from_secs(4)), 1);
    }
}
