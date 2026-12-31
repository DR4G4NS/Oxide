//! BuilderAI and its fallback keep clocks independently of the mount
//! timers. Preserve fractional work, the chosen blueprint, the retreat
//! interval and prebuild mining state across a JSON restart.
use super::{point, EnemyUnit, GameState};
use crate::{
    game::{block_names::block_name_from_id, content::item_stats},
    state::game_state::{BuilderLead, BuilderState},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Builder {
    id: i32,
    kind: i16,
    controller: BuilderState,
}

pub(super) fn capture(state: &GameState, bodies: &[EnemyUnit]) -> Vec<Builder> {
    let units = &state.extras.builders;
    if units.is_empty() {
        return Vec::new();
    }
    bodies
        .iter()
        .filter_map(|body| {
            let mut controller = *units.get(&body.id)?;
            // Sessions and their controlled towers detach on restart.
            controller.player = None;
            if matches!(
                controller.primary,
                Some(BuilderLead::Player(_) | BuilderLead::Tower { .. })
            ) {
                controller.primary = None;
            }
            Some(Builder {
                id: body.id,
                kind: body.unit_type,
                controller,
            })
        })
        .collect()
}

pub(super) fn valid(rows: &[Builder], bodies: &[EnemyUnit], within: impl Fn(i32) -> bool) -> bool {
    if rows.is_empty() {
        return true;
    }
    let mut units: HashMap<_, _> = bodies.iter().map(|u| (u.id, u.unit_type)).collect();
    rows.iter().all(|row| {
        let b = &row.controller;
        let gather = &b.prebuild;
        let fallback = &b.retreat;
        units.remove(&row.id) == Some(row.kind)
            && b.player.is_none()
            && !matches!(
                b.primary,
                Some(BuilderLead::Player(_) | BuilderLead::Tower { .. })
            )
            && (0.0..=10.0).contains(&b.credit)
            && point((b.build_scan, b.assist_scan))
            && b.blueprint.is_none_or(&within)
            && gather
                .collecting
                .is_none_or(|block| block_name_from_id(block).is_some())
            && gather
                .last_item
                .is_none_or(|item| item_stats(item).is_some())
            && gather.ore.is_none_or(&within)
            && gather.beam.is_none_or(&within)
            && fallback.goal.is_none_or(point)
            && point((fallback.scan_time, fallback.danger_time))
            && point((fallback.retreat, fallback.idle))
    })
}

pub(super) fn install(rows: Vec<Builder>, state: &GameState) {
    for row in rows {
        state.extras.builders.insert(row.id, row.controller);
    }
}

#[test]
fn builder_checkpoint_detaches_sessions_and_keeps_plan_credit_and_mining() {
    use crate::state::game_state::{BuilderMode, Prebuild};
    let state = GameState::new();
    let mut u = super::super::tests::enemy_unit(704);
    u.unit_type = 58;
    let bodies = [u];
    let tile = (7 << 16) | 11;
    let b = BuilderState {
        mode: BuilderMode::Prebuild,
        credit: 0.625,
        build_scan: 37.,
        assist_scan: 20.,
        primary: Some(BuilderLead::Player(47)),
        player: Some(BuilderLead::Player(47)),
        prebuild: Prebuild {
            collecting: Some(216),
            mining: true,
            last_item: Some(1),
            ore: Some(tile),
            beam: Some(tile),
        },
        ..Default::default()
    };
    state.extras.builders.insert(704, b);
    state.extras.builders.insert(705, b);
    let data = serde_json::to_vec(&capture(&state, &bodies)).unwrap();
    let tower = Some(BuilderLead::Tower {
        position: tile,
        generation: 91,
    });
    state.extras.builders.insert(
        704,
        BuilderState {
            primary: tower,
            player: tower,
            ..b
        },
    );
    assert_eq!(serde_json::to_vec(&capture(&state, &bodies)).unwrap(), data);
    let saved: Vec<Builder> = serde_json::from_slice(&data).unwrap();
    assert_eq!(saved.len(), 1);
    let acceptable = |rows: &[Builder]| valid(rows, &bodies, |pos| pos == tile);
    assert!(acceptable(&saved));
    assert!(!acceptable(&[saved[0].clone(), saved[0].clone()]));
    for case in 0..9 {
        let mut copy = saved.clone();
        let r = &mut copy[0];
        match case {
            0 => r.kind = 59,
            1 => r.controller.player = Some(BuilderLead::Player(47)),
            2 => r.controller.credit = 10.1,
            3 => r.controller.prebuild.last_item = Some(22),
            4 => r.controller.prebuild.ore = Some(-1),
            5 => r.controller.prebuild.collecting = Some(-1),
            6 => r.controller.primary = tower,
            7 => r.controller.player = tower,
            _ => r.controller.retreat.retreat = f32::NAN,
        }
        assert!(!acceptable(&copy), "case={case}");
    }
    let restored = GameState::new();
    install(saved, &restored);
    let kept = restored.extras.builders.get(&704).unwrap();
    assert_eq!(kept.credit, 0.625);
    assert_eq!(kept.prebuild.beam, Some(tile));
    assert_eq!((kept.player, kept.primary), (None, None));
}
