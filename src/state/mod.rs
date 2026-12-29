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
