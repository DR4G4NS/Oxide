//! Sandbox payload source and sink. Selection is validated on the change.
//! An existing source keeps its chosen content across subsequent rule edits.
use super::{
    payload::Motion,
    payload_production::{fresh_build, update_empty},
};
use crate::{
    game::{
        building::{source, SourceStats},
        unit_types::unit_supports_env,
    },
    network::{
        economy::{
            apply_move_in, create_unit_for_block, move_out_payload, payload::flight::LineTurn,
        },
        outbound::FrameEmit,
        world::{CarriedPayload, DynamicTile, DynamicWorld},
    },
};

pub(crate) fn selected(config: &[u8]) -> Option<&'static SourceStats> {
    match config {
        [5, kind, h, l] => source(*kind, i16::from_be_bytes([*h, *l])),
        _ => None,
    }
}

pub(crate) fn allowed(world: &DynamicWorld, config: &[u8]) -> bool {
    if config == [0] {
        return true;
    }
    let Some(content) = selected(config) else {
        return false;
    };
    let r = world.wave_rules.read();
    let id = content.content;
    if content.kind == 6 {
        return !r.unit_banned(id) && unit_supports_env(id, r.env);
    }
    let on_planet = match r.planet.as_str() {
        "serpulo" => content.serpulo,
        "erekir" => content.erekir,
        "sun" => true,
        _ => content.serpulo && content.erekir,
    };
    on_planet
        && !r.block_banned(id)
        && (content.normal
            || r.infinite_resources && content.sandbox
            || r.lighting && content.lighting
            || r.fog && content.fog
            || r.editor && content.editor
            || r.allow_edit_world_processors && content.privileged)
}

fn produce(world: &DynamicWorld, t: &DynamicTile) -> Option<Box<CarriedPayload>> {
    let spec = selected(&t.config)?;
    let id = spec.content;
    let cargo = if spec.kind == 1 {
        fresh_build(world, t.team, id)?
    } else {
        CarriedPayload::Unit(create_unit_for_block(world, t, id)?)
    };
    Some(Box::new(cargo))
}

#[cfg(test)]
pub(crate) fn advance(world: &DynamicWorld, out: &dyn FrameEmit, dt: f32) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| matches!(t.block, 416 | 417))
        .map(|t| t.identity())
        .collect();
    keys.sort_unstable_by_key(|v| (v.generation, v.position));
    let mut changed = false;
    for key in keys {
        let Some(t) = world
            .tiles
            .get(&key.position)
            .filter(|t| t.identity() == key && matches!(t.block, 416 | 417))
            .map(|q| q.clone())
        else {
            continue;
        };
        changed |= update(world, out, t, dt);
    }
    changed
}

pub(super) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    dt: f32,
) -> bool {
    let key = t.identity();
    let delta = dt * t.modifiers.time_scale;
    let source = t.block == 416;
    let mut work = LineTurn::default();
    if source {
        if !t.enabled {
            return false;
        }
        if t.payload.is_none() {
            let old = Motion::get(&t);
            let angle = f32::from(t.rotation) * 90.;
            let next = produce(world, &t);
            if next.is_none() && old.x == 0. && old.y == 0. && t.payload_rotation == angle {
                return false;
            }
            t.payload = next;
            t.payload_rotation = angle;
            Motion {
                x: 0.,
                y: 0.,
                ..old
            }
            .store(&mut t);
        } else if let Some(CarriedPayload::Build(b)) = t.payload.as_deref_mut() {
            update_empty(world, b, dt);
        }
    } else {
        if t.payload.is_none() {
            return false;
        }
        work = LineTurn::slider(world, out, &mut t, dt);
        if apply_move_in(&mut t, delta) && t.enabled {
            t.payload = None;
        }
    }
    let send = source && t.payload.is_some();
    if let Some(mut live) = world.tiles.get_mut(&key.position).filter(|q| {
        q.identity() == key && q.team == t.team && q.block == t.block && q.config == t.config
    }) {
        live.payload = t.payload;
        live.building_data = t.building_data;
        live.payload_rotation = t.payload_rotation;
    } else {
        return false;
    }
    work.commit(world, out);
    if send {
        move_out_payload(world, out, key.position, delta);
    }
    true
}
