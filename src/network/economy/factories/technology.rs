//! A factory selects its starting recipe once, when the building is
//! created. A reconstructor consults the host's current unlocks both
//! when admitting a payload and while deciding whether to upgrade it.
use super::{production_recipes, reconstructor_upgrade, DynamicTile, DynamicWorld, WaveRules};
use crate::game::unit_types::unit_name_from_id;
use crate::network::wire::tile_config::{factory_plan_config, factory_plan_configured};

pub(crate) fn choose_initial_plan(world: &DynamicWorld, pos: i32, block: i16) {
    if world.wave_rules.read_recursive().details.sector.is_none() {
        return;
    }
    let plan = {
        let campaign = world.game_state.extras.campaign.lock();
        if campaign.active.is_none() {
            return;
        }
        production_recipes()
            .iter()
            .find(|p| {
                p.block == block
                    && p.plan >= 0
                    && unit_name_from_id(p.unit_type).is_some_and(|name| campaign.has(name))
            })
            .map_or(-1, |p| p.plan)
    };
    if let Some(mut tile) = world.tiles.get_mut(&pos).filter(|t| t.block == block) {
        if !factory_plan_configured(&tile.config) {
            tile.config = factory_plan_config(plan);
        }
    }
}

fn researched(world: &DynamicWorld, rules: &WaveRules, team: u8, output: i16) -> bool {
    if rules.details.sector.is_none() || rules.is_ai_team(team) {
        return true;
    }
    let campaign = world.game_state.extras.campaign.lock();
    campaign.active.is_none() || unit_name_from_id(output).is_some_and(|name| campaign.has(name))
}

/// ReconstructorBuild.hasUpgrade checks the passenger's ban after entry.
/// A new ban on the output alone does not eject an existing passenger.
pub(super) fn held_upgrade(
    world: Option<&DynamicWorld>,
    rules: &WaveRules,
    tile: &DynamicTile,
    input: i16,
) -> Option<i16> {
    let output = reconstructor_upgrade(tile.block, input)?;
    (!rules.unit_banned(input) && world.is_none_or(|w| researched(w, rules, tile.team, output)))
        .then_some(output)
}

/// acceptPayload checks the output. canControlSelect also checks the
/// passenger. Transport from another building does not use control select.
pub(crate) fn accepts_upgrade(
    world: &DynamicWorld,
    tile: &DynamicTile,
    input: i16,
    control_select: bool,
) -> bool {
    let Some(output) = reconstructor_upgrade(tile.block, input) else {
        return false;
    };
    let rules = world.wave_rules.read_recursive();
    !rules.unit_banned(output)
        && (!control_select || !rules.unit_banned(input))
        && researched(world, &rules, tile.team, output)
}
