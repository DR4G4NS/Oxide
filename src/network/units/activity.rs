//! Native saves carry the unit trigger and the selected mining tile.
//! Neither implies an acquired target on a newly reconstructed mount.
use super::mining;
use crate::{
    game::mounts::weapon_mounts,
    network::world::{DynamicWorld, EnemyUnit, UnitAuthority},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(crate) struct Activity {
    pub(crate) shooting: bool,
    pub(crate) mine: Option<i32>,
}

impl Activity {
    pub(crate) fn new(shooting: bool, mine: Option<i32>) -> Option<Self> {
        (shooting || mine.is_some()).then_some(Self { shooting, mine })
    }

    pub(crate) fn tile(self, world: &DynamicWorld) -> Option<i32> {
        self.mine.filter(|&p| {
            (0..world.width).contains(&(p >> 16)) && (0..world.height).contains(&(p as i16 as i32))
        })
    }
}

impl EnemyUnit {
    pub(crate) fn cancel_restored_mining(&mut self) {
        self.restored_activity = self
            .restored_activity
            .and_then(|a| Activity::new(a.shooting, None));
    }
}

/// Run MinerComp on the inherited tile until a controller replaces it or
/// mining ends. A map load can be followed by another save before this pass.
pub(crate) fn advance(world: &DynamicWorld, unit: &EnemyUnit, delta: f32) -> bool {
    let Some(prior) = unit.restored_activity else {
        return false;
    };
    let player = matches!(unit.authority, UnitAuthority::Player { .. });
    // A unit with no weapons does not enter AIController.updateWeapons.
    let shooting = prior.shooting && !player && weapon_mounts(unit.unit_type).is_empty();
    let mut mined = false;
    let mine = prior.tile(world).filter(|&pos| {
        if player || mining::controller_tile(world, unit).is_some() {
            return false;
        }
        if crate::network::buildings::plans::active_build_target(world, unit).is_some() {
            return true;
        }
        mined = true;
        mining::advance_mine_tile(world, unit, pos, delta)
    });
    let next = Activity::new(shooting, mine);
    if next != Some(prior) {
        if let Some(mut live) = world
            .enemies
            .get_mut(&unit.id)
            .filter(|u| u.restored_activity == Some(prior))
        {
            live.restored_activity = next;
        }
        return true;
    }
    mined
}
