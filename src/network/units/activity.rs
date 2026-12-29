//! Native saves carry the unit trigger and the selected mining tile.
//! Neither implies an acquired target on a newly reconstructed mount.
use super::mining;
use crate::{
    game::mounts::weapon_mounts,
    network::{
        combat::{aim, checkpoint},
        world::{CarriedPayload, DynamicWorld, EnemyUnit, SessionPlayer, UnitAuthority},
    },
    state::weapons::Armament,
};

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct Activity {
    pub(crate) shooting: bool,
    pub(crate) mine: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carried: Option<Box<Weapons>>,
    /// Placing a factory that has already released its passenger keeps
    /// a reference to the same body. The reference travels with the cargo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live_output: bool,
}

/// Pickup removes the passenger from Groups.unit without rebuilding its
/// mounts. Keep these private values in JSON. MSAV restores cold mounts.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
struct Weapons {
    focus: (f32, f32),
    armament: Armament,
}

impl Activity {
    pub(crate) fn cold(shooting: bool, mine: Option<i32>) -> Option<Box<Self>> {
        (shooting || mine.is_some()).then(|| {
            Box::new(Self {
                shooting,
                mine,
                ..Self::default()
            })
        })
    }

    pub(super) fn tile(&self, world: &DynamicWorld) -> Option<i32> {
        self.mine.filter(|&p| {
            (0..world.width).contains(&(p >> 16)) && (0..world.height).contains(&(p as i16 as i32))
        })
    }
}

impl EnemyUnit {
    pub(crate) fn mark_live_output(&mut self) {
        self.restored_activity.get_or_insert_default().live_output = true;
    }

    pub(crate) fn live_output(&self) -> bool {
        self.restored_activity
            .as_ref()
            .is_some_and(|a| a.live_output)
    }

    /// A passenger view can move or launch the existing body. Never
    /// register another entity or override its orders and weapon state.
    pub(crate) fn move_output(&self, world: &DynamicWorld, launch: bool) -> bool {
        let Some(mut live) = world
            .enemies
            .get_mut(&self.id)
            .filter(|u| u.team == self.team && u.unit_type == self.unit_type && u.health > 0.)
        else {
            return false;
        };
        (live.x, live.y, live.rotation) = (self.x, self.y, self.rotation);
        if launch {
            (live.velocity_x, live.velocity_y) = (self.velocity_x, self.velocity_y);
        }
        true
    }

    pub(crate) fn cancel_restored_mining(&mut self) {
        if let Some(a) = &mut self.restored_activity {
            a.mine = None;
            if !a.shooting && a.carried.is_none() {
                self.restored_activity = None;
            }
        }
    }

    pub(crate) fn carried_armament(&self) -> Option<&Armament> {
        let weapons = self.restored_activity.as_ref()?.carried.as_ref()?;
        Some(&weapons.armament)
    }

    pub(crate) fn valid_activity(&self, passenger: bool) -> bool {
        if self.live_output() && (!passenger || self.id <= 0) {
            return false;
        }
        self.restored_activity
            .as_ref()
            .and_then(|a| a.carried.as_ref())
            .is_none_or(|w| {
                passenger
                    && w.armament.kind == self.unit_type
                    && w.focus.0.is_finite()
                    && w.focus.1.is_finite()
                    && checkpoint::valid_armament(&w.armament)
            })
    }

    /// PayloadComp.remove releases a live carrier's own hold. Only use
    /// this transition for new entries. A saved passenger can still
    /// contain cargo which must survive loading and further transfers.
    pub(crate) fn into_passenger(mut self) -> CarriedPayload {
        self.payloads.clear();
        CarriedPayload::Unit(self)
    }

    /// Capture before detaching the old controller and runtime indexes.
    /// Nothing in the active world is changed if a receiver rejects entry.
    pub(crate) fn pack_activity(&mut self, world: &DynamicWorld, player: Option<&SessionPlayer>) {
        let shooting = aim::firing(world, self, player);
        let mine = mining::active_mine_tile(world, self, player);
        let focus = aim::focus(world, self.id, player);
        let live = world
            .game_state
            .extras
            .weapons
            .get(&self.id)
            .filter(|a| a.kind == self.unit_type)
            .map(|a| a.clone());
        let carried = if live.is_some() || focus != (0., 0.) {
            let mut armament = live.unwrap_or_else(|| Armament::new(self.unit_type));
            checkpoint::detach_session_targets(&mut armament);
            for m in &mut armament.mounts {
                m.continuous = None;
            }
            Some(Box::new(Weapons { focus, armament }))
        } else {
            None
        };
        self.restored_activity = (shooting || mine.is_some() || carried.is_some()).then(|| {
            Box::new(Activity {
                shooting,
                mine,
                carried,
                live_output: false,
            })
        });
    }

    pub(crate) fn unpack_activity(&mut self, world: &DynamicWorld) {
        let Some(a) = &mut self.restored_activity else {
            return;
        };
        if let Some(w) = a.carried.take() {
            world.weapon_aims.insert((false, self.id), w.focus);
            world.game_state.extras.weapons.insert(self.id, w.armament);
        }
        if !a.shooting && a.mine.is_none() {
            self.restored_activity = None;
        }
    }
}

/// Run MinerComp on the inherited tile until a controller replaces it or
/// mining ends. A map load can be followed by another save before this pass.
pub(crate) fn advance(world: &DynamicWorld, unit: &EnemyUnit, delta: f32) -> bool {
    let Some(prior) = unit.restored_activity.as_ref() else {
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
    if (shooting, mine) != (prior.shooting, prior.mine) {
        if let Some(mut live) = world.enemies.get_mut(&unit.id).filter(|u| {
            u.restored_activity
                .as_ref()
                .is_some_and(|a| a.shooting == prior.shooting && a.mine == prior.mine)
        }) {
            live.restored_activity = Activity::cold(shooting, mine);
        }
        return true;
    }
    mined
}
