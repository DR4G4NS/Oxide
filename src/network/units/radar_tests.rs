use super::authority_tests::{authority_world, session};
use crate::{
    logic::{LAccess, LObject, LVar, RadarSort, RadarTarget, SensorValue, WorldView},
    network::{
        outbound::NOOP,
        world::{ControlledUnit, DynamicTile, EnemyUnit, PlayerCombatState, UnitAuthority},
    },
};

#[test]
fn player_radar_sensors_follow_the_active_body_and_hide_an_abandoned_core() {
    let w = authority_world();
    let s = session(77);
    let core = s.unit_id;
    w.players.insert(
        core,
        PlayerCombatState {
            core_kind: None,
            flag: 0.,
            payloads: Vec::new(),
            uuid: s.uuid.clone(),
            player_id: s.id,
            unit_id: core,
            x: 97.,
            y: 76.,
            health: 100.,
            shield: 4.,
            status_effect: -1,
            status_duration: 0.,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.,
            team: 1,
        },
    );
    w.player_sessions.insert(core, s);
    let key = (10 << 16) | 10;
    w.tiles.insert(
        key,
        DynamicTile {
            team: 2,
            block: 349,
            position: key,
            health: 300.,
            ..Default::default()
        },
    );
    let view = WorldView {
        world: &w,
        processor_pos: key,
        out: &NOOP,
    };
    let find = || {
        view.radar_find(
            &LVar::new_obj("source", LObject::Building(key)),
            &[RadarTarget::Player, RadarTarget::Enemy, RadarTarget::Any],
            RadarSort::Distance,
            1.,
        )
    };
    assert_eq!(find(), Some(core));
    assert!(matches!(view.unit_sensor(core,LAccess::X),SensorValue::Num(x) if x==97./8.));
    assert!(matches!(
        view.unit_sensor(core, LAccess::Controlled),
        SensorValue::Num(2.)
    ));
    assert!(
        matches!(view.unit_sensor(core,LAccess::Name),SensorValue::Obj(LObject::Str(s)) if s=="authority")
    );
    w.player_sessions.get_mut(&core).unwrap().controlled_unit = ControlledUnit::Standard(804);
    assert_eq!(find(), None);
    assert!(matches!(
        view.unit_sensor(core, LAccess::Dead),
        SensorValue::Num(1.)
    ));
    w.enemies.insert(
        804,
        EnemyUnit {
            id: 804,
            team: 1,
            unit_type: 0,
            entity_class: 4,
            health: 55.,
            x: 104.,
            y: 92.,
            authority: UnitAuthority::Player { player_id: 77 },
            ..Default::default()
        },
    );
    assert_eq!(find(), Some(804));
    assert!(matches!(
        view.unit_sensor(804, LAccess::Health),
        SensorValue::Num(55.)
    ));
    assert!(
        matches!(view.unit_sensor(804,LAccess::Name),SensorValue::Obj(LObject::Str(s)) if s=="authority")
    );
}
