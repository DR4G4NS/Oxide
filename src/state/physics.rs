use crate::engine::arc_rand::ArcRand;

/// The physics frame and its random streams are transient. Keep one
/// independent draw sequence in each layer for perfectly stacked bodies.
#[derive(Debug)]
pub(crate) struct Layer {
    pub ids: Vec<i32>,
    pub rng: ArcRand,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            ids: vec![],
            rng: ArcRand::new(rand::random()),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Physics {
    pub layers: [Layer; 4],
    pub members: Vec<(i32, usize)>,
    pub pending: Vec<(i32, f32, f32)>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry<T> {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub value: T,
}

/// A removed bullet leaves the group immediately, but its entry in the
/// physics tree survives until the next frame. Keep just the attributes
/// that a second shield or a point-defense weapon can still observe.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BulletContact {
    pub team: u8,
    pub kind: i16,
    pub at: (f32, f32),
    pub velocity: (f32, f32),
    pub delta: (f32, f32),
    pub damage: f32,
    pub absorbed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct BulletFrame {
    pub order: std::sync::Arc<[Entry<i32>]>,
    pub removed: std::collections::HashMap<i32, BulletContact>,
}
