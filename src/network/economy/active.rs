//! Producers and transports share Groups.build. A source can fill a belt
//! before its update, and a drill can occupy the last core slot before
//! another line dumps. Group order can also change when a belt sleeps.
use super::{
    accept_logistics_item_from, crafting, drilling, is_erekir_duct_block, routed_transport,
    separation, update_transport,
};
use crate::network::{
    buildings::{
        duct,
        sandbox::{SandboxSystem, ITEM_SOURCE_BLOCK},
        stack,
    },
    world::{DynamicTile, DynamicWorld},
};

pub(crate) enum Update {
    Routed,
    Stack,
    Duct,
    Drill,
    Craft,
    Separate,
    Source,
}

impl Update {
    pub(crate) fn for_block(block: i16) -> Option<Self> {
        Some(match block {
            ITEM_SOURCE_BLOCK => Self::Source,
            193 | 194 => Self::Separate,
            b if routed_transport(b) => Self::Routed,
            b if stack::is_stack(b) => Self::Stack,
            b if is_erekir_duct_block(b) => Self::Duct,
            b if drilling::handles(b) => Self::Drill,
            // Crafters with heat inputs depend on the thermal network.
            b if crafting::dry(b) || crafting::wet(b) || matches!(b, 199 | 200) => Self::Craft,
            _ => return None,
        })
    }

    pub(crate) fn advance(
        self,
        w: &DynamicWorld,
        t: DynamicTile,
        dt: f32,
        power: Option<f32>,
    ) -> bool {
        match self {
            Self::Routed => update_transport(w, t, dt, power.unwrap_or(0.)),
            Self::Duct => duct::advance(w, &t, dt, power.unwrap_or(0.)),
            Self::Stack => stack::advance(w, &t, dt, power.unwrap_or(1.)),
            Self::Drill => drilling::advance(w, t, dt, power.unwrap_or(0.)),
            Self::Separate => separation::step(w, t, dt, power.unwrap_or(0.)),
            Self::Craft => crafting::advance(w, t, dt, power.unwrap_or(1.), 0.),
            Self::Source => SandboxSystem::advance(w, &t, dt, |w, pos, item, from| {
                accept_logistics_item_from(w, pos, item, from, 0)
            }),
        }
    }
}

/// Isolated traces use the same per-tile drivers as a full frame. They
/// select only one family to compare with manually updated JAR buildings.
#[cfg(test)]
pub(super) fn isolated(
    w: &DynamicWorld,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
    select: fn(i16) -> bool,
) -> bool {
    let mut order: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed && select(t.block))
        .map(|t| (t.generation, t.position))
        .collect();
    order.sort_unstable();
    let mut changed = false;
    for (generation, key) in order {
        let Some(t) = w
            .tiles
            .get(&key)
            .filter(|t| generation == t.generation && select(t.block))
            .map(|t| t.clone())
        else {
            continue;
        };
        let update = Update::for_block(t.block).expect("item building");
        changed |= update.advance(w, t, delta, power.get(&key).copied());
    }
    changed
}
