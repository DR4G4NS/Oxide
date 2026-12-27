//! A projectile checks its building ray before unit collisions. The blast
//! starts at the post-movement position unless the tile center is closer.
use super::enemy::world_to_tile;
use crate::game::bullet_catalog::bullet_stats;
use crate::game::content::{block_health, block_size, block_under_bullets};
use crate::network::buildings::power::raycast_tiles;
use crate::network::world::{team_core_snapshot, DynamicWorld, Projectile, ProjectileHit};

type Point = (f32, f32);

/// A floor-sensitive round (Retusa's mine) despawns on the first dry
/// surface or occupied tile, even an allied block. No direct hit is dealt.
pub(super) fn terrain_contact(
    world: &DynamicWorld,
    from: Point,
    to: Point,
    collision: crate::game::bullet_catalog::BulletCollision,
) -> bool {
    use crate::game::{content::block_navigation, environment::environment};
    use crate::network::buildings::construction::effective_block;
    let packed = |(x, y): Point| (world_to_tile(x) << 16) | i32::from(world_to_tile(y) as u16);
    let mut contact = false;
    raycast_tiles(packed(from), packed(to), |cell| {
        let (x, y) = (cell >> 16, i32::from(cell as i16));
        if !(0..world.width).contains(&x) || !(0..world.height).contains(&y) {
            return true;
        }
        let block = effective_block(world, cell);
        let floor = block_navigation(super::enemy::floor_at_tile(world, x, y));
        contact = collision.collide_floor && (block != 0 || !floor.liquid && !floor.solid)
            || collision.collide_terrain && environment(block).static_wall;
        contact
    });
    contact
}

#[derive(Clone, Copy)]
pub(super) struct BuildingContact {
    pub block: i16,
    pub pos: i32,
    pub team: u8,
    pub point: Point,
}

impl BuildingContact {
    pub(super) fn on_segment(
        world: &DynamicWorld,
        p: &Projectile,
        target: ProjectileHit,
        from: Point,
        to: Point,
    ) -> Option<Self> {
        let (pos, block, team, health) = match target {
            ProjectileHit::Core(team, pos) => {
                let block = team_core_snapshot(world, team)
                    .into_iter()
                    .find(|b| b.position == pos)
                    .map_or(339, |b| b.block);
                (pos, block, team, block_health(block))
            }
            ProjectileHit::Building(pos) => {
                let (block, team, health) = world
                    .tiles
                    .get(&pos)
                    .map(|b| (b.block, b.team, b.health))
                    .or_else(|| {
                        world
                            .base_buildings
                            .get(&pos)
                            .map(|b| (b.block, b.team, b.health))
                    })?;
                (pos, block, team, health)
            }
            _ => return None,
        };
        // TargetDummyBuild.collide always refuses the building contact.
        if block == crate::network::buildings::dummy::BLOCK {
            return None;
        }
        let stats = bullet_stats(p.bullet_id)?;
        if team == p.team
            && stats.heal_percent > 0.0
            && (health >= block_health(block) || (5..=20).contains(&block))
        {
            return None;
        }
        let size = i32::from(block_size(block));
        let left = (pos >> 16) - (size - 1) / 2;
        let bottom = i32::from(pos as i16) - (size - 1) / 2;
        let contains =
            |x, y| (left..left + size).contains(&x) && (bottom..bottom + size).contains(&y);
        let packed = |(x, y): Point| (world_to_tile(x) << 16) | i32::from(world_to_tile(y) as u16);
        let origin = (p.source_x, p.source_y);
        let aim = (world_to_tile(p.aim_x), world_to_tile(p.aim_y));
        let aimed = p.enemy_target_position == Some(pos) || contains(aim.0, aim.1);
        let under = block_under_bullets(block)
            && team != p.team
            && !stats.hit_under
            && !aimed
            && (p.aim_x != -1.0 || p.aim_y != -1.0);
        let distance = |(x, y): Point, (tx, ty): Point| (x - tx) * (x - tx) + (y - ty) * (y - ty);
        let mut point = None;
        raycast_tiles(packed(from), packed(to), |cell| {
            let cx = cell >> 16;
            let cy = i32::from(cell as i16);
            if !contains(cx, cy) {
                return false;
            }
            let center = (cx as f32 * 8.0, cy as f32 * 8.0);
            if under
                && (!stats.pierce
                    || distance(center, origin).sqrt()
                        <= distance((aim.0 as f32 * 8.0, aim.1 as f32 * 8.0), origin).sqrt() + 2.0)
            {
                return false;
            }
            point = Some(if distance(from, center) < distance(from, to) {
                center
            } else {
                to
            });
            true
        });
        Some(Self {
            block,
            pos,
            team,
            point: point?,
        })
    }
}

impl BuildingContact {
    /// Wall reactions run after normal collision damage. They are never
    /// triggered by fire, blast damage, or a scripted health adjustment.
    pub(super) fn react(
        self,
        world: &DynamicWorld,
        out: &dyn crate::network::outbound::FrameEmit,
        shot: &mut Projectile,
    ) -> bool {
        if self.team == shot.team {
            return false;
        }
        let wall = crate::game::content::block_stats(self.block);
        let Some(motion) = shot.motion.as_mut() else {
            return false;
        };
        let center =
            crate::network::buildings::construction::building_world_center(self.pos, self.block);
        let chance = |odds: f32| {
            odds >= 1.0 || world.game_state.extras.destruction.lock().rand.next_float() < odds
        };
        if wall.lightning_chance > 0.0 && chance(wall.lightning_chance) {
            super::destruction::directed_lightning(
                world,
                out,
                self.team,
                center,
                motion.heading().0 + 180.0,
                wall.lightning_damage,
                wall.lightning_length,
            );
            world.game_state.extras.destruction.lock().rand.next_float(); // sound pitch
        }
        if wall.deflect_chance <= 0.0
            || motion.heading().1 <= 0.1
            || !bullet_stats(shot.bullet_id).is_some_and(|b| b.reflectable)
            || !chance(wall.deflect_chance / shot.damage)
        {
            return false;
        }
        world.game_state.extras.destruction.lock().rand.next_float();
        motion.x -= motion.vx;
        motion.y -= motion.vy;
        if (center.0 - motion.x).abs() > (center.1 - motion.y).abs() {
            motion.vx = -motion.vx;
        } else {
            motion.vy = -motion.vy;
        }
        shot.team = self.team;
        shot.shooter_id = -1;
        shot.source_position = Some(self.pos);
        motion.age += 1.0;
        shot.remaining_ticks = shot.total_ticks - motion.age;
        shot.target_x = motion.x + motion.vx * shot.remaining_ticks;
        shot.target_y = motion.y + motion.vy * shot.remaining_ticks;
        true
    }
}
