//! A UnitTetherBlock and its live unit reference each other. Native saves
//! can contain the two records in either order. Link them on first update.
use crate::network::{
    economy::encode_unit_despawn_frame_legacy,
    outbound::FrameEmit,
    wire::encode::encode_unit_tether_block_spawned_frame,
    world::{DynamicTile, DynamicWorld, EnemyUnit},
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Binding {
    position: i32,
    generation: Option<u64>,
    #[serde(default)]
    pub(super) flight: Option<super::cargo::Flight>,
    // Assigned after the unit pass. A newly added drone has no order until
    // the assembler assigns its first perimeter slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) assembly: Option<(f32, f32, f32)>,
    #[serde(default)]
    pub(super) last_item: i16,
    #[serde(skip)]
    pub(crate) dummy: Option<crate::network::buildings::dummy::Counter>,
}
impl Binding {
    pub(crate) fn read(position: i32, item: i16) -> Option<Box<Self>> {
        (position != -1).then(|| {
            Box::new(Self {
                position,
                generation: None,
                flight: None,
                assembly: None,
                dummy: None,
                last_item: if crate::game::content::item_stats(item).is_some() {
                    item
                } else {
                    0
                },
            })
        })
    }
    fn matches(&self, t: &DynamicTile) -> bool {
        self.position == t.position && self.generation.is_none_or(|g| g == t.generation)
    }
}

pub(crate) fn position(w: Option<&DynamicWorld>, unit: &EnemyUnit) -> i32 {
    if let Some(bind) = &unit.tether {
        bind.position
    } else {
        w.map_or(-1, |world| world.drone_building(unit.id))
    }
}

/// Keep the same building reference through the full descent. Native
/// BuildingTetherc encodes only a position. A JSON save also has a generation.
pub(crate) fn falling_home(w: &DynamicWorld, unit: &mut EnemyUnit) -> (i32, u64) {
    let pos = position(Some(w), unit);
    let generation = w.tiles.get(&pos).map_or(0, |t| t.generation);
    let Some(link) = unit.tether.as_mut() else {
        return (pos, generation);
    };
    if link.flight.is_none() {
        link.flight = Some(super::cargo::Flight::new(
            unit.id,
            *w.game_state.simulation_time.read(),
        ));
    }
    (pos, *link.generation.get_or_insert(generation))
}

/// After a native read the drone has no transient death flag. Its
/// original loader still waits for it until impact or despawn.
pub(crate) fn returning(w: &DynamicWorld, t: &DynamicTile) -> bool {
    w.descending_controller(t.stored_amount).is_some_and(|u| {
        u.unit_type == 62 && u.team == t.team && u.tether.as_deref().is_some_and(|b| b.matches(t))
    })
}

pub(crate) fn announce(out: &dyn FrameEmit, position: i32, id: i32) {
    if let Ok(frame) = encode_unit_tether_block_spawned_frame(position, id) {
        out.broadcast(frame);
    }
}

pub(crate) fn claim(w: &DynamicWorld, t: &DynamicTile, id: i32, kind: i16) -> bool {
    let Some(mut unit) = w
        .enemies
        .get_mut(&id)
        .filter(|u| u.unit_type == kind && u.health > 0. && (kind == 64 || u.team == t.team))
    else {
        return false;
    };
    if let Some(link) = &mut unit.tether {
        if !link.matches(t) {
            return false;
        }
        link.generation = Some(t.generation);
    } else {
        unit.tether = Some(Box::new(Binding {
            position: t.position,
            generation: Some(t.generation),
            flight: None,
            assembly: None,
            dummy: None,
            last_item: 0,
        }));
    }
    if kind == 62 {
        if let Some(link) = unit.tether.as_mut().filter(|l| l.flight.is_none()) {
            link.flight = Some(super::cargo::Flight::new(
                id,
                *w.game_state.simulation_time.read(),
            ));
        }
    }
    true
}

pub(crate) fn prune(w: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    let mut linked = w
        .enemies
        .iter()
        .filter(|u| matches!(u.unit_type, 62..=64))
        .filter_map(|u| {
            let link = u.tether.as_deref()?;
            Some((u.id, u.team, u.unit_type, link.position, link.generation))
        })
        .collect::<Vec<_>>();
    linked.sort_unstable_by_key(|q| q.0);
    let mut changed = false;
    for (id, team, kind, position, generation) in linked {
        let assigned = kind != 63 || w.assembler_drone_ids(position).contains(&id);
        if assigned
            && w.tiles.get(&position).is_some_and(|t| {
                generation.is_none_or(|g| g == t.generation)
                    && match (kind, t.block) {
                        (62, 281) => t.stored_amount == id && t.team == team,
                        (63, 393..=395) => t.team == team,
                        (64, 419) => crate::network::buildings::dummy::Dummy::get(&t).id == id,
                        _ => false,
                    }
            })
        {
            continue;
        }
        changed |= retire(w, out, id, kind, position, generation);
    }
    changed
}

pub(super) fn leave_carrier(w: &DynamicWorld, out: &dyn FrameEmit, u: &EnemyUnit) -> bool {
    let Some(link) = u.tether.as_deref() else {
        return false;
    };
    retire(w, out, u.id, u.unit_type, link.position, link.generation)
}

fn retire(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    kind: i16,
    position: i32,
    generation: Option<u64>,
) -> bool {
    if w.enemies
        .remove_if(&id, |_, u| {
            u.unit_type == kind
                && u.tether
                    .as_ref()
                    .is_some_and(|b| b.position == position && b.generation == generation)
        })
        .is_some()
    {
        w.unregister_unit_group(id);
        if let Ok(frame) = encode_unit_despawn_frame_legacy(id) {
            out.broadcast(frame);
        }
        return true;
    }
    false
}
