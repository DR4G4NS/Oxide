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
