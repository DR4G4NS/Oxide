//! A unit's logic controller outlives individual instructions and program
//! edits. JSON carries the remaining state alongside the unit's lease.
//! Native MSAV reinitializes the controller through its usual reader.
use super::{flights::Flights, point, Armament, EnemyUnit, GameState};
use crate::{
    game::block_names::block_name_from_id,
    network::{buildings::data::Object, world::UnitAuthority},
    state::game_state::LogicControlState,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Control {
    id: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    controller: Option<LogicControlState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_transfer: Option<f64>,
}

pub(super) fn capture(state: &GameState, bodies: &[EnemyUnit]) -> Vec<Control> {
    let extras = &state.extras;
    if extras.logic_controls.is_empty() && extras.logic_transfer_times.is_empty() {
        return Vec::new();
    }
    let live: HashSet<_> = bodies.iter().map(|u| u.id).collect();
    bodies
        .iter()
        .filter_map(|body| {
            let id = body.id;
            let mut controller = if matches!(body.authority, UnitAuthority::Logic { .. }) {
                extras.logic_controls.get(&id).map(|c| c.snapshot())
            } else {
                None
            };
            if let Some(aim) = controller.as_mut().and_then(|c| c.aim.as_mut()) {
                // A departed player's numeric ID may be reused after a restart.
                // Retain only the last position, as for any other detached body.
                aim.unit = aim.unit.filter(|target| live.contains(target));
            }
            // This timer belongs to the unit, including after ucontrol unbind.
            let last_transfer = extras.logic_transfer_times.get(&id).map(|v| *v);
            (controller.is_some() || last_transfer.is_some()).then_some(Control {
                id,
                controller,
                last_transfer,
            })
        })
        .collect()
}

/// A projectile can expire between the controller turn and a save. Retain
/// its last sample, but never attach a saved controller to a future shot.
pub(super) fn missing_bullets(
    rows: &[Control],
    units: &[(i32, Armament)],
    flights: Option<&Flights>,
) -> HashSet<i32> {
    let mut missing: HashSet<_> = rows
        .iter()
        .filter_map(|r| r.controller.as_ref()?.aim?.bullet)
        .chain(
            units
                .iter()
                .flat_map(|(_, a)| a.mounts.iter().filter_map(|m| m.logic_bullet)),
        )
        .collect();
    if !missing.is_empty() {
        for id in flights.into_iter().flat_map(Flights::reference_ids) {
            missing.remove(&id);
            if missing.is_empty() {
                break;
            }
        }
    }
    missing
}

pub(super) fn retain_bullets(
    rows: &mut [Control],
    units: &mut [(i32, Armament)],
    flights: &Flights,
) {
    let missing = missing_bullets(rows, units, Some(flights));
    if missing.is_empty() {
        return;
    }
    for (_, arm) in units {
        for m in &mut arm.mounts {
            m.logic_bullet = m.logic_bullet.filter(|id| !missing.contains(id));
        }
    }
    for r in rows {
        if let Some(aim) = r.controller.as_mut().and_then(|c| c.aim.as_mut()) {
            aim.bullet = aim.bullet.filter(|id| !missing.contains(id));
        }
    }
}

pub(super) fn valid(rows: &[Control], bodies: &[EnemyUnit], within: impl Fn(i32) -> bool) -> bool {
    if rows.is_empty() {
        return true;
    }
    let live: HashMap<_, _> = bodies.iter().map(|u| (u.id, u.authority)).collect();
    let mut owners = HashSet::new();
    rows.iter().all(|row| {
        let Some(authority) = live.get(&row.id) else {
            return false;
        };
        if !owners.insert(row.id) || row.last_transfer.is_some_and(|t| !t.is_finite() || t < 0.) {
            return false;
        }
        let Some(c) = &row.controller else {
            return row.last_transfer.is_some();
        };
        matches!(authority, UnitAuthority::Logic { .. })
            && c.valid_for(&within, |id| live.contains_key(&id))
    })
}

impl LogicControlState {
    /// Live and stored controllers share the same field limits, including
    /// the reusable placement plan and the last observed target position.
    pub(crate) fn valid_for(
        &self,
        within: impl Fn(i32) -> bool,
        registered: impl Fn(i32) -> bool,
    ) -> bool {
        self.mine_tile.is_none_or(&within)
            && (0.0..=10.0).contains(&self.build_credit)
            && self.target_timer.is_finite()
            && self.target_timer <= 40.
            && self.last_plan.as_ref().is_none_or(|p| {
                (p.position == -1 || within(p.position))
                    && block_name_from_id(p.block).is_some()
                    && p.rotation < 4
                    && p.config.len() <= 32 * 1024
                    && Object::try_from(p.config.clone()).is_ok()
            })
            && self.aim.is_none_or(|a| {
                a.unit.is_none_or(registered)
                    && a.building.is_none_or(|(pos, _)| {
                        within(pos) && a.unit.is_none() && a.bullet.is_none() && a.target.is_some()
                    })
                    && a.bullet
                        .is_none_or(|id| id > 0 && a.unit.is_none() && a.target.is_some())
                    && a.target.is_none_or(|target| {
                        point(target.point)
                            && point(target.velocity)
                            && target.radius.is_finite()
                            && target.radius >= 0.
                            && target.elevation.is_finite()
                    })
            })
    }
}

pub(super) fn install(rows: Vec<Control>, state: &GameState) {
    for row in rows {
        if let Some(c) = row.controller {
            state.extras.logic_controls.insert(row.id, c);
        }
        if let Some(last) = row.last_transfer {
            state.extras.logic_transfer_times.insert(row.id, last);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{game_state::LogicAim, strategy::UnitBuildPlan, weapons::Target};

    fn bodies() -> [EnemyUnit; 2] {
        [
            EnemyUnit {
                id: 821,
                unit_type: 6,
                authority: UnitAuthority::Logic {
                    processor_pos: (2 << 16) | 2,
                    remaining_ticks: 123.,
                    processor_generation: 9,
                },
                ..Default::default()
            },
            EnemyUnit {
                id: 820,
                ..Default::default()
            },
        ]
    }

    fn control() -> LogicControlState {
        let mut c = LogicControlState {
            mine_tile: Some(4),
            last_plan: Some(UnitBuildPlan {
                block: 216,
                rotation: 3,
                position: -1,
                config: vec![0],
                ..Default::default()
            }),
            build_credit: 1.25,
            target_timer: -0.25,
            aim: Some(LogicAim {
                building: None,
                unit: Some(820),
                bullet: None,
                target: Some(Target::position(1., 2.)),
                shoot: true,
            }),
            ..Default::default()
        };
        c.radars.insert((456, 8), Some(820));
        c
    }

    #[test]
    fn transfers_survive_unbind_but_departed_pilots_and_program_caches_do_not() {
        let state = GameState::new();
        let units = bodies();
        assert!(capture(&state, &units).is_empty());
        let old: super::super::Saved = serde_json::from_str(r#"{"random":[17,25]}"#).unwrap();
        assert!(old.logic.is_empty());
        let mut c = control();
        c.aim.as_mut().unwrap().unit = Some(400);
        state.extras.logic_controls.insert(821, c);
        state.extras.logic_controls.insert(820, control());
        state.extras.logic_transfer_times.insert(820, 75.);
        let rows = capture(&state, &units);
        assert!(valid(&rows, &units, |p| p == 4));
        assert_eq!(rows.len(), 2);
        let restored = GameState::new();
        let bytes = serde_json::to_vec(&rows).unwrap();
        install(serde_json::from_slice(&bytes).unwrap(), &restored);
        assert_eq!(restored.extras.logic_controls.len(), 1);
        assert_eq!(
            *restored.extras.logic_transfer_times.get(&820).unwrap(),
            75.
        );
        let c = restored.extras.logic_controls.get(&821).unwrap();
        assert_eq!(c.aim.unwrap().unit, None);
        assert_eq!(c.aim.unwrap().target.unwrap().point, (1., 2.));
        assert_eq!(c.last_plan, control().last_plan);
        assert!(c.radars.is_empty());
    }

    #[test]
    fn firing_at_a_projectile_requires_a_live_flight_and_loads_older_aim_records() {
        let mut row = Control {
            id: 821,
            controller: Some(control()),
            last_transfer: None,
        };
        let old = serde_json::to_value(&row).unwrap();
        assert!(old["controller"]["aim"].get("bullet").is_none());
        row = serde_json::from_value(old).unwrap();
        let aim = row.controller.as_mut().unwrap().aim.as_mut().unwrap();
        assert_eq!(aim.unit, Some(820));
        assert!(aim.bullet.is_none());
        aim.unit = None;
        aim.bullet = Some(820);
        let rows = [row];
        assert!(valid(&rows, &bodies(), |p| p == 4));
        assert_eq!(missing_bullets(&rows, &[], None), HashSet::from([820]));
    }

    #[test]
    fn independent_mounts_use_the_same_reference_pool_as_active_orders() {
        let mut arms = [(821, Armament::new(17))];
        arms[0].1.mounts[0].logic_bullet = Some(19);
        assert_eq!(missing_bullets(&[], &arms, None), HashSet::from([19]));
        let (world, _) = crate::network::combat::tests::test_world();
        let (flights, _) = Flights::capture(&world);
        retain_bullets(&mut [], &mut arms, &flights);
        assert!(arms[0].1.mounts[0].logic_bullet.is_none());

        let mut state = control();
        let ok = |s: &LogicControlState| s.valid_for(|p| p == 4, |_| true);
        let aim = state.aim.as_mut().unwrap();
        aim.building = Some((4, 73));
        assert!(!ok(&state)); // A unit and a building cannot share one lock.
        state.aim.as_mut().unwrap().unit = None;
        assert!(ok(&state));
        state.aim.as_mut().unwrap().building = Some((5, 73));
        assert!(!ok(&state));
    }

    #[test]
    fn malformed_or_stale_controllers_are_rejected_before_install() {
        let units = bodies();
        let row = Control {
            id: 821,
            controller: Some(control()),
            last_transfer: Some(60.),
        };
        let ok = |rows: &[Control]| valid(rows, &units, |p| p == 4);
        assert!(ok(std::slice::from_ref(&row)));
        assert!(!ok(&[row.clone(), row.clone()]));
        for case in 0..17 {
            let mut bad = row.clone();
            let c = bad.controller.as_mut().unwrap();
            match case {
                0 => bad.id = 820,
                1 => bad.id = 822,
                2 => bad.last_transfer = Some(-0.25),
                3 => c.build_credit = -0.5,
                4 => c.build_credit = 10.5,
                5 => c.mine_tile = Some(-1),
                6 => c.target_timer = 41.,
                7 => c.aim.as_mut().unwrap().unit = Some(822),
                8 => c.aim.as_mut().unwrap().target.as_mut().unwrap().radius = -1.,
                9 => c.last_plan.as_mut().unwrap().rotation = 4,
                10 => c.last_plan.as_mut().unwrap().position = 25,
                11 => c.last_plan.as_mut().unwrap().block = i16::MAX,
                12 => c.last_plan.as_mut().unwrap().config = vec![1],
                13 => c.aim.as_mut().unwrap().bullet = Some(1),
                14 | 15 => {
                    let a = c.aim.as_mut().unwrap();
                    a.unit = None;
                    a.bullet = Some(if case == 14 { 0 } else { 1 });
                    if case == 15 {
                        a.target = None;
                    }
                }
                _ => {
                    bad.controller = None;
                    bad.last_transfer = None;
                }
            }
            assert!(!ok(&[bad]), "invalid row {case}");
        }
    }
}
