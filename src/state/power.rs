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

#[derive(Debug, Default)]
pub(crate) struct Meter {
    pub values: HashMap<Instance, Reading>,
    /// Signed charge moved by diodes, counted in the following graph update.
    pub transfers: HashMap<Instance, f32>,
}
