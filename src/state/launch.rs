//! LaunchPayload is a saved, non-Syncc world entity. A sector's export
//! statistics are updated when the payload leaves the entity group.
use super::campaign::ITEMS;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Flight {
    pub id: i32,
    pub team: u8,
    pub at: (f32, f32),
    pub elapsed: f32,
    pub lifetime: f32,
    pub cargo: Vec<(i16, i32)>,
    #[serde(default)]
    pub smoke_at: f32,
}

impl Flight {
    pub fn valid(&self) -> bool {
        let mut seen = [false; ITEMS];
        self.id >= 0
            && self.id < i32::MAX
            && self.at.0.is_finite()
            && self.at.1.is_finite()
            && self.lifetime.is_finite()
            && (0. ..self.lifetime).contains(&self.elapsed)
            && self.smoke_at.is_finite()
            && self.cargo.len() <= ITEMS
            && self.cargo.iter().all(|&(item, n)| {
                n > 0
                    && seen
                        .get_mut(item as usize)
                        .is_some_and(|s| !std::mem::replace(s, true))
            })
    }

    pub fn valid_group(entries: &[Self]) -> bool {
        let mut ids = HashSet::new();
        entries.len() <= 50_000 && entries.iter().all(|e| e.valid() && ids.insert(e.id))
    }

    /// Sample the visual timer before advancing the lifetime. Its two
    /// random offsets share the gameplay stream even on a headless server.
    fn update(&mut self, now: f32, delta: f32, draws: &mut usize) -> bool {
        if now < self.smoke_at || now - self.smoke_at >= 4. - self.elapsed / self.lifetime * 2. {
            self.smoke_at = now;
            *draws += 2;
        }
        self.elapsed += delta;
        self.elapsed >= self.lifetime
    }

    pub fn advance(entries: &mut Vec<Self>, now: f32, dt: f32) -> (Vec<Self>, usize) {
        let mut removed = Vec::new();
        let mut draws = 0;
        let mut index = 0;
        while index < entries.len() {
            if entries[index].update(now, dt, &mut draws) {
                removed.push(entries.swap_remove(index));
            } else {
                index += 1;
            }
        }
        (removed, draws)
    }
}
