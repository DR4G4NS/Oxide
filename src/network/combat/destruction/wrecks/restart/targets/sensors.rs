//! Ask a world processor to fetch the falling body and to scan for
//! enemies with a Duo. Use a fresh program at each boundary so that
//! the 30-tick radar cache cannot hide a transition.
use super::*;
use crate::{
    game::content::block_health,
    logic::{compile_for, ExecutorState, LObject, LVar, Program, WorldView},
    network::{buildings::placement::after_placement, world::DynamicTile},
};
use std::sync::Arc;

const SITE: i32 = (17 << 16) | 14;
const SCANS: [&str; 6] = [
    "any distance",
    "flying health",
    "ground distance",
    "attacker shield",
    "player maxHealth",
    "boss armor",
];
const SENSORS: &[&str] = &[
    "dead",
    "type",
    "team",
    "x",
    "y",
    "velocityX",
    "velocityY",
    "rotation",
    "health",
    "maxHealth",
    "shield",
    "armor",
    "flag",
    "flying",
    "speed",
    "range",
    "size",
    "itemCapacity",
    "totalItems",
    "firstItem",
    "lead",
    "copper",
    "controller",
    "controlled",
    "shooting",
    "boosting",
    "mining",
    "mineX",
    "mineY",
    "payloadCount",
    "payloadCapacity",
    "totalPayload",
];

pub(super) fn source() -> String {
    let mut ops = vec!["fetch unit found @crux 0 null".to_owned()];
    for scan in SCANS {
        let (filter, sort) = scan.split_once(' ').unwrap();
        ops.push(format!(
            "radar enemy {filter} any {sort} site 1 out{}",
            ops.len()
        ));
    }
    for access in SENSORS {
        ops.push(format!("sensor out{} found @{access}", ops.len()));
    }
    ops.join("\n")
}

pub(super) fn setup(w: &DynamicWorld) {
    w.tiles.insert(
        SITE,
        DynamicTile {
            block: 349,
            position: SITE,
            team: 1,
            occupied: vec![SITE],
            health: block_health(349),
            enabled: true,
            generation: 1,
            ..Default::default()
        },
    );
    w.tile_footprint.insert(SITE, SITE);
    after_placement(w, SITE, &[]);
}

pub(super) struct Probe {
    program: Arc<Program>,
    site: usize,
    outputs: Vec<usize>,
}

impl Probe {
    pub(super) fn new(w: &DynamicWorld) -> Self {
        let program = compile_for(&source(), true, false, w.game_state.simulation_version)
            .0
            .unwrap();
        let site = program.var_index("site").unwrap();
        let mut outputs = vec![program.var_index("found").unwrap()];
        for index in 1..=SCANS.len() + SENSORS.len() {
            outputs.push(program.var_index(&format!("out{index}")).unwrap());
        }
        assert_eq!(program.instructions.len(), outputs.len());
        Self {
            program,
            site,
            outputs,
        }
    }

    pub(super) fn sample(&self, w: &DynamicWorld, foe: &Aircraft, tick: u8, out: &mut Vec<u8>) {
        let view = WorldView {
            world: w,
            processor_pos: SITE,
            out: &NOOP,
        };
        let mut exec = ExecutorState::new(self.program.clone(), vec![]);
        exec.privileged = true;
        exec.vars[self.site] = LVar::new_obj("site", LObject::Building(SITE));
        exec.run_tick(Some(&view), self.outputs.len());
        let read = |i: usize| &exec.vars[self.outputs[i]];
        let visible = tick < 3;
        let dead = !visible || matches!(foe.mode, 2 | 3);
        let check = |i: usize, expected: bool| {
            let actual = read(i);
            assert!(actual.isobj);
            if expected {
                assert!(matches!(actual.objval, LObject::Unit(id) if id == foe.id));
            } else {
                assert!(matches!(actual.objval, LObject::Null));
            }
        };
        check(0, visible);
        for index in [1, 2, 4] {
            check(index, visible && foe.kind < 58);
        }
        for index in [3, 5, 6] {
            check(index, false);
        }
        let sensor = |key: &str| 1 + SCANS.len() + SENSORS.iter().position(|k| *k == key).unwrap();
        let number = |key: &str, expected: f64| {
            let value = read(sensor(key));
            assert!(!value.isobj);
            assert_eq!(value.numval, expected, "{key} at {tick}");
        };
        check(sensor("controller"), !dead);
        number("dead", f64::from(dead));
        if visible {
            number("lead", 3.);
            number("flag", f64::from(foe.kind) + 0.25);
            number("x", if tick == 2 { 24. } else { 23. });
            number("velocityX", if tick == 2 { -3.75 } else { 1.875 });
            if !dead {
                number("health", -11.5);
            }
            if tick == 2 {
                number("shield", 4.25);
            }
        } else {
            for key in ["type", "lead", "shield", "x"] {
                check(sensor(key), false);
            }
        }
        for &slot in &self.outputs {
            let value = &exec.vars[slot];
            let (kind, n) = if value.isobj {
                match &value.objval {
                    LObject::Null => (0, 0.),
                    LObject::Unit(id) => (2, f64::from(*id)),
                    LObject::UnitType(id) => (3, f64::from(*id)),
                    LObject::Item(id) => (4, f64::from(*id)),
                    other => panic!("unexpected processor result {other:?}"),
                }
            } else {
                (1, value.numval)
            };
            out.write_b(kind).unwrap();
            out.write_d(n).unwrap();
        }
    }
}
