//! Core units have a dedicated player identity. Their guns, health and
//! hitboxes come from the same initialized unit type as ordinary units.
use super::mounts;
use crate::game::unit_types::unit_stats;
use crate::network::{
    outbound::FrameEmit, wire::unit_control::player_core_unit_content_id, world::*,
};
use crate::state::weapons::Command;

/// Resolve legacy profiles without reading the player map again.
pub(crate) fn core_ship_type(world: &DynamicWorld, player: &PlayerCombatState) -> i16 {
    if let Some(kind) = player.core_kind {
        return kind;
    }
    player_core_unit_content_id(world, player.team, player.x, player.y)
}

/// Use the current hull even after a privileged team change. Unregistered
/// sessions have not yet received a unit from PlayerSpawn.
pub(crate) fn session_kind(world: &DynamicWorld, p: &SessionPlayer, team: u8) -> i16 {
    world
        .players
        .get(&p.unit_id)
        .and_then(|s| s.core_kind)
        .unwrap_or_else(|| player_core_unit_content_id(world, team, p.x, p.y))
}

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
    let kind = core_ship_type(world, &combat);
    Some(EnemyUnit {
        id,
        spawned_by_core: true,
        unit_type: kind,
        entity_class: unit_stats(kind)?.entity_class,
        move_speed: unit_stats(kind)?.speed,
        team: combat.team,
        x: combat.x,
        y: combat.y,
        rotation: session.rotation,
        velocity_x: session.velocity_x,
        velocity_y: session.velocity_y,
        elevation: 1.0,
        health: combat.health,
        flag: combat.flag,
        shield: combat.shield,
        status_effect: combat.status_effect,
        status_duration: combat.status_duration,
        statuses: combat.statuses,
        payloads: combat.payloads,
        authority: UnitAuthority::Player {
            player_id: session.id,
        },
        items: if amount > 0 || item > 0 {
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
    let waiting = crate::network::units::interpolation::awaiting_input(world, session);
    let aim = if waiting {
        (0., 0.)
    } else {
        session
            .weapon_aim
            .unwrap_or_else(|| super::aim::pointer(&unit, (session.mouse_x, session.mouse_y)))
    };
    let builder = crate::game::mounts::weapon_mounts(unit.unit_type)
        .iter()
        .any(|m| m.no_attack && !m.repair_beam);
    if builder {
        if let Some(q) = world
            .strategy
            .player_plans
            .get(&unit.id)
            .filter(|q| q.body == unit.id.into() && q.player == session.id)
        {
            unit.build_plans.clone_from(&q.plans);
            unit.update_building = q.updating;
        }
    }
    let shooting = !waiting && session.shooting && aim.0.is_finite() && aim.1.is_finite();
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

/// A possessed unit already has its own status pass. A fatal effect on
/// a core ship uses the normal death path after releasing the player guard.
pub(crate) fn tick_status(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    dt: f32,
) -> (bool, Option<i16>) {
    use crate::network::units::{status_kind, StatusContainer};
    if world
        .player_sessions
        .get(&id)
        .is_some_and(|s| s.controlled_unit != ControlledUnit::Core)
    {
        return (false, None);
    }
    let Some(mut current) = world
        .players
        .get_mut(&id)
        .filter(|p| !p.dead && (p.status_effect >= 0 || !p.statuses.is_empty()))
    else {
        return (false, None);
    };
    let kind = status_kind(&*current, world);
    let rule = super::unit_health_rule(world, current.team);
    let status = current.tick_status_damage(dt, kind, rule);
    let fatal = status.lethal || current.health <= 0.;
    drop(current);
    if fatal && super::damage::apply_core_hit(world, out, id, super::damage::CoreHit::LethalStatus)
    {
        return (true, Some(kind));
    }
    (status.changed, None)
}

pub(super) fn targetable(kind: i16, loaded: bool) -> bool {
    unit_stats(kind).is_some_and(|s| s.targetable || s.vulnerable_with_payloads && loaded)
}

pub(crate) fn hittable_size(kind: i16, loaded: bool) -> Option<f32> {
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
    let Some((team, kind, status)) = world
        .players
        .get(&id)
        .filter(|p| !p.dead)
        .map(|p| (p.team, core_ship_type(world, &p), p.status_aggregate()))
    else {
        return false;
    };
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

/// A repulsion moves the controlled body and the position used by combat.
pub(super) fn move_body(world: &DynamicWorld, u: &EnemyUnit) {
    if let Some(mut session) = world
        .player_sessions
        .get_mut(&u.id)
        .filter(|s| s.controlled_unit == ControlledUnit::Core)
    {
        session.x = u.x;
        session.y = u.y;
        session.velocity_x = u.velocity_x;
        session.velocity_y = u.velocity_y;
    }
    if let Some(mut p) = world.players.get_mut(&u.id) {
        p.x = u.x;
        p.y = u.y;
    }
}
