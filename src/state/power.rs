//! PowerGraph statistics are measured before the battery pass. They do not
//! belong to a native save and remain stable during read-only snapshots.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Reading {
    pub input: f32,
    pub output: f32,
    pub capacity: f32,
    pub stored: f32,
    pub status: f32,
}

type Instance = (i32, u64);

/// Ordered geometry used to find power components. Charge, demand and
/// generator state are sampled from the live members at each use.
#[derive(Debug)]
pub(crate) struct Site {
    pub position: i32,
    pub generation: u64,
    pub block: i16,
    pub team: u8,
    pub range: f32,
    pub occupied: Vec<i32>,
    pub links: Vec<i32>,
}

#[derive(Debug)]
pub(crate) struct Topology {
    pub sites: Vec<Site>,
    pub components: Vec<Vec<usize>>,
}

#[derive(Debug, Default)]
pub(crate) struct Meter {
    /// Ranks belong to a particular generation at a given position.
    pub ranks: HashMap<i32, (u64, usize)>,
    pub next_rank: usize,
    /// A cable cut settles its new components before the next regular update.
    pub delta: Option<f32>,
    pub topology: Option<std::sync::Arc<Topology>>,
    pub values: HashMap<Instance, Reading>,
    /// Signed charge moved by diodes, counted in the following graph update.
    pub transfers: HashMap<Instance, f32>,
}

impl Meter {
    pub(crate) fn key(&self, position: i32, generation: u64) -> (usize, u64, i32) {
        (
            self.ranks
                .get(&position)
                .filter(|(current, _)| *current == generation)
                .map(|pair| pair.1)
                .unwrap_or(usize::MAX),
            generation,
            position,
        )
    }
}
