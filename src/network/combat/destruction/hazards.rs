//! Free projectiles created by explosions and burning tiles.

use super::{DynamicWorld, FrameEmit};
use crate::engine::arc_rand::ArcRand;
use crate::network::buildings::{
    effective_block, effective_building_team,
    power::{is_insulated_block, raycast_tiles},
    puddles::FIRE_BALL_BULLET_ID,
};
use crate::network::combat::{
    lightning::{furthest_chain_enemy, LightningTarget, LIGHTNING_BULLET_ALL},
    navigation_index,
    secondary::{Owner, Shot},
    world_to_tile,
};

pub(crate) fn fireball(world: &DynamicWorld, out: &dyn FrameEmit, x: f32, y: f32) {
    launch_fireball(world, out, x, y, false);
}
pub(super) fn reactor_fireball(world: &DynamicWorld, out: &dyn FrameEmit, x: f32, y: f32) {
    launch_fireball(world, out, x, y, true);
}
fn launch_fireball(world: &DynamicWorld, out: &dyn FrameEmit, x: f32, y: f32, scaled: bool) {
    let (angle, speed) = {
        let mut state = world.game_state.extras.destruction.lock();
        let angle = state.rand.next_float() * 360.;
        let speed = if scaled {
            0.5 + state.rand.next_float() * 0.5
        } else {
            1.
        };
        (angle, speed)
    };
    Shot {
        owner: Owner::team(0),
        kind: FIRE_BALL_BULLET_ID,
        at: (x, y),
        angle,
        speed,
        life: 1.,
        damage: None,
    }
    .create(world, out);
    // createNet sends the arguments of the call. The local fireball has
    // already randomized its absolute speed during initialization.
    if let Ok(payload) = crate::network::combat::encode_create_bullet_payload(
        FIRE_BALL_BULLET_ID,
        0,
        x,
        y,
        angle,
        -1.,
        speed,
        1.,
    ) {
        if let Ok(frame) = crate::network::wire::encode::frame_generated_packet(
            crate::network::protocol::CREATE_BULLET_PACKET_ID,
            &payload,
            false,
        ) {
            out.broadcast(frame);
        }
    }
}

/// FireBulletType.update runs after motion, including on the last tick.
/// Expiration and its sound-pitch draw use the regular bullet path.
pub(in crate::network::combat) fn tick_fireball(
    world: &DynamicWorld,
    (x, y): (f32, f32),
    delta: f32,
) -> bool {
    let (tx, ty) = (world_to_tile(x), world_to_tile(y));
    let ignite = world.game_state.extras.destruction.lock().rand.next_float() < 0.04 * delta;
    let created = ignite
        && navigation_index(world, tx, ty).is_some()
        && crate::network::buildings::puddles::ignite(world, (tx << 16) | ty);
    // Both particle emission tests are also run by the headless JAR.
    let mut state = world.game_state.extras.destruction.lock();
    state.rand.next_float();
    state.rand.next_float();
    created
}

pub(super) fn lightning(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    x: f32,
    y: f32,
    damage: f32,
    length: i32,
) {
    let (angle, length) = {
        let mut state = world.game_state.extras.destruction.lock();
        (
            state.rand.next_float() * 360.0,
            length + state.rand.below(5) as i32 - 2,
        )
    };
    directed_lightning(world, out, 0, (x, y), angle, damage, length);
}

pub(in crate::network::combat) fn directed_lightning(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    origin: (f32, f32),
    angle: f32,
    damage: f32,
    length: i32,
) {
    Chain::neutral(team, damage, length).create(world, out, origin, angle);
}

pub(in crate::network::combat) struct Chain {
    pub owner: Owner,
    pub bullet: i16,
    pub damage: f32,
    pub length: i32,
    pub target: LightningTarget,
    pub pierce_cap: i16,
}

impl Chain {
    pub fn neutral(team: u8, damage: f32, length: i32) -> Self {
        Self {
            owner: Owner::team(team),
            bullet: LIGHTNING_BULLET_ALL,
            damage,
            length,
            target: LightningTarget::Unrestricted,
            pierce_cap: -1,
        }
    }

    pub fn create(
        self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        origin: (f32, f32),
        mut angle: f32,
    ) {
        let Self {
            owner,
            bullet,
            damage,
            length,
            target,
            pierce_cap,
        } = self;
        let team = owner.team;
        // 160.5 scales the segment's damage explicitly and gives it no
        // owner. 160.9 keeps the shooter, including its current velocity.
        let (owner, damage) = if world.game_state.simulation_version
            == crate::compat_target::SimulationVersion::Previous
        {
            (Owner::team(team), damage * owner.multiplier(world))
        } else {
            (owner, damage)
        };
        let (mut x, mut y) = origin;
        let count = length / 2;
        let mut turn = {
            let mut state = world.game_state.extras.destruction.lock();
            let seed = state.next_lightning;
            state.next_lightning = seed.wrapping_add(1);
            ArcRand::new(i64::from(seed))
        };
        // All segments are created before the next movement or collision.
        let targets = crate::network::combat::sweep::Frame::new(world);
        let mut hit = Vec::new();
        let mut prev = None;
        for _ in 0..count {
            Shot {
                owner,
                kind: bullet,
                at: (x, y),
                angle,
                speed: 1.0,
                life: 1.0,
                damage: Some(damage),
            }
            .create(world, out);
            let pos = {
                let mut state = world.game_state.extras.destruction.lock();
                (world_to_tile(x + state.rand.range(3.0)) << 16)
                    | i32::from(world_to_tile(y + state.rand.range(3.0)) as u16)
            };
            if let Some(last) = prev {
                if raycast_tiles(last, pos, |cell| {
                    is_insulated_block(effective_block(world, cell))
                        && effective_building_team(world, cell) != team
                }) {
                    break;
                }
            }
            prev = Some(pos);
            if pierce_cap > 0 && hit.len() >= pierce_cap as usize {
                break;
            }
            if let Some((id, ux, uy)) = furthest_chain_enemy(&targets, team, x, y, &hit, target) {
                hit.push(id);
                (x, y) = (ux, uy);
            } else {
                angle += turn.range(20.0);
                let (dx, dy) = crate::game::offset_degrees(angle, 15.0);
                x += dx;
                y += dy;
            }
        }
    }
}

#[test]
fn explicit_fireball_calls_use_arguments_before_local_randomization() {
    use crate::network::combat::{mount_tests::Creations, tests::test_world};
    let (world, _) = test_world();
    let out = Creations::default();
    for n in 0..32 {
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(711 + n);
        launch_fireball(&world, &out, 41. + n as f32, 85., n % 2 == 1);
    }
    let data = out.packets();
    assert_eq!(world.projectiles.len(), 32);
    assert_eq!(data.len(), 32 * 28);
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("fireball-calls.bin"), data).unwrap();
    }
}
