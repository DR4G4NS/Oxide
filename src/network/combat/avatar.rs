//! Core units have a dedicated player identity. Their guns, health and
//! hitboxes come from the same initialized unit type as ordinary units.
use super::mounts;
use crate::game::unit_types::unit_stats;
use crate::network::{
    outbound::FrameEmit, wire::unit_control::player_core_unit_content_id, world::*,
};
use crate::state::weapons::Command;

pub(crate) fn spawn_health(world: &DynamicWorld, team: u8, x: f32, y: f32) -> f32 {
    let kind = player_core_unit_content_id(world, team, x, y);
    unit_stats(kind).expect("registered core unit").health
}

/// Return a detached view. The player and the controlled unit are never
/// registered a second time in Groups.unit.
pub(crate) fn body(world: &DynamicWorld, id: i32) -> Option<EnemyUnit> {
    let session = world
        .player_sessions
        .get(&id)
        .filter(|s| s.controlled_unit == ControlledUnit::Core)
        .map(|s| s.clone())?;
    let combat = world
        .players
        .get(&id)
        .filter(|p| !p.dead && p.health > 0.0)
        .map(|p| p.clone())?;
    body_for(world, &session, combat)
}

pub(super) fn body_for(
    world: &DynamicWorld,
    session: &SessionPlayer,
    combat: PlayerCombatState,
) -> Option<EnemyUnit> {
    let id = combat.unit_id;
    let (item, amount) = crate::network::units::controller::valid_item_stack(
        session.carried_item,
        session.carried_amount,
    );
    let kind = player_core_unit_content_id(world, combat.team, combat.x, combat.y);
    Some(EnemyUnit {
        id,
        unit_type: kind,
        entity_class: unit_stats(kind)?.entity_class,
        team: combat.team,
        x: combat.x,
        y: combat.y,
        rotation: session.rotation,
        velocity_x: session.velocity_x,
        velocity_y: session.velocity_y,
        elevation: 1.0,
        health: combat.health,
        shield: combat.shield,
        status_effect: combat.status_effect,
        status_duration: combat.status_duration,
        statuses: combat.statuses,
        payloads: combat.payloads,
        authority: UnitAuthority::Player {
            player_id: session.id,
        },
        items: if amount > 0 {
            vec![(item, amount)]
        } else {
            vec![]
        },
        ..Default::default()
    })
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    session: &SessionPlayer,
    delta: f32,
) -> bool {
    let Some(mut unit) = body(world, session.unit_id) else {
        return false;
    };
    let aim = session
        .weapon_aim
        .unwrap_or_else(|| super::aim::pointer(&unit, (session.mouse_x, session.mouse_y)));
    let builder = crate::game::mounts::weapon_mounts(unit.unit_type)
        .iter()
        .any(|m| m.no_attack && !m.repair_beam);
    if builder {
        if let Some(q) = world
            .strategy
            .player_plans
            .get(&unit.id)
            .filter(|q| q.body == unit.id && q.player == session.id)
        {
            unit.build_plans.clone_from(&q.plans);
            unit.update_building = q.updating;
        }
    }
    let shooting = session.shooting && aim.0.is_finite() && aim.1.is_finite();
    if !shooting && !builder && !world.game_state.extras.weapons.contains_key(&unit.id) {
        return false;
    }
    let command = Command {
        aim,
        shoot: shooting,
        rotate: shooting,
    };
    mounts::update(world, out, &unit, command, delta)
}

pub(crate) fn hittable_size(
    world: &DynamicWorld,
    team: u8,
    x: f32,
    y: f32,
    loaded: bool,
) -> Option<f32> {
    let kind = player_core_unit_content_id(world, team, x, y);
    let stats = unit_stats(kind)?;
    (stats.hittable || (loaded && stats.vulnerable_with_payloads))
        .then(|| crate::game::content::unit_movement(kind).hit_size)
}

pub(super) fn damage_avatar(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    damage: f32,
    armor: f32,
    effect: i16,
    duration: f32,
) -> bool {
    use crate::network::units::StatusContainer;
    let Some((team, x, y, status)) = world
        .players
        .get(&id)
        .filter(|p| !p.dead)
        .map(|p| (p.team, p.x, p.y, p.status_aggregate()))
    else {
        return false;
    };
    let kind = player_core_unit_content_id(world, team, x, y);
    let base = status
        .armor_override
        .unwrap_or_else(|| super::enemy_armor(kind));
    let reduced = super::apply_unit_armor(damage, base * armor);
    let amount = crate::network::units::scaled_damage(
        reduced,
        status.health,
        super::damage::unit_health_rule(world, team),
    );
    let effect = if effect >= 0 && super::unit_immune_to_status(kind, effect) {
        -1
    } else {
        effect
    };
    super::damage_player(world, out, id, amount, effect, duration)
}
