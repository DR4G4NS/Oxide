pub mod administration;
pub(crate) mod campaign;
pub use campaign::{CampaignCommand, LaunchSelection};
pub mod clock;
pub(crate) mod destruction;
pub mod game_state;
pub(crate) mod launch;
pub(crate) mod physics;
pub(crate) mod power;
pub(crate) mod strategy;
pub(crate) mod weapons;

pub(crate) mod weather;

pub(crate) mod timestamp;

/// The native reader, writer and network world use this bound for all
/// top-level entities together. A JSON checkpoint keeps separate arrays
/// for units, flights and environmental hazards, each with its own budget.
pub(crate) const MAX_WORLD_ENTITIES: usize = 50_000;
