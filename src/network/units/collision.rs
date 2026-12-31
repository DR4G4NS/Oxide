//! Terrain contact during Unit.move. The tile hitbox is at most 7.8 wide,
//! so the only possible intersections lie in the surrounding 3x3 tiles.
use crate::{
    game::{content::unit_movement, unit_types::unit_stats},
    network::{
        combat::{unit_combat::passable_at, world_to_tile},
        world::{DynamicWorld, EnemyUnit},
    },
};

fn resolve(
    passable: &mut impl FnMut(i32, i32) -> bool,
    size: f32,
    mut x: f32,
    mut y: f32,
) -> (f32, f32) {
    let half = size * 0.5;
    let ix = world_to_tile(x + half);
    let iy = world_to_tile(y + half);
    for col in ix.saturating_sub(1)..=ix.saturating_add(1) {
        for row in iy.saturating_sub(1)..=iy.saturating_add(1) {
            let (cx, cy) = (col as f32 * 8., row as f32 * 8.);
            if x >= cx + 4.
                || x + size <= cx - 4.
                || y >= cy + 4.
                || y + size <= cy - 4.
                || passable(col, row)
            {
                continue;
            }
            let (dx, dy) = (x + half - cx, y + half - cy);
            let (ox, oy) = (half + 4. - dx.abs(), half + 4. - dy.abs());
            if ox <= 0. || oy <= 0. {
                continue;
            }
            if ox < oy {
                x += if dx < 0. { -ox } else { ox }
            } else {
                y += if dy < 0. { -oy } else { oy }
            }
        }
    }
    (x, y)
}

/// Everything a tile sweep needs. In particular, a contact does not
/// need a copy of a carrier's passengers, cargo or construction plans.
#[derive(Clone, Copy)]
pub(super) struct Hitbox {
    kind: i16,
    elevation: f32,
    point: (f32, f32),
    size: f32,
}

impl Hitbox {
    pub(super) fn of(unit: &EnemyUnit, elevation: f32) -> Self {
        Self {
            kind: unit.unit_type,
            elevation,
            point: (unit.x, unit.y),
            size: unit.hit_size(),
        }
    }

    pub(super) fn moved(self, world: &DynamicWorld, dx: f32, dy: f32) -> Option<(f32, f32)> {
        let point = translate(world, self, dx, dy);
        (point != self.point).then_some(point)
    }
}

/// Sweep each axis in one-unit steps, even when the other component is
/// zero. The displacement of the translated hitbox determines the result.
pub(crate) fn slide(world: &DynamicWorld, unit: &EnemyUnit, dx: f32, dy: f32) -> (f32, f32) {
    translate(world, Hitbox::of(unit, unit.elevation), dx, dy)
}

fn translate(world: &DynamicWorld, unit: Hitbox, dx: f32, dy: f32) -> (f32, f32) {
    // Repeated one-unit substeps and the sweep on the other axis
    // normally visit the same few tiles. Remember them only for this
    // move so a door or terrain change is visible on the next one.
    let mut cells = [None; 16];
    sweep(unit, dx, dy, |col, row| {
        let slot = ((col as usize & 3) << 2) | (row as usize & 3);
        if let Some((x, y, pass)) = cells[slot] {
            if (col, row) == (x, y) {
                return pass;
            }
        }
        let pass = passable_at(
            world,
            unit.kind,
            unit.elevation,
            col as f32 * 8.,
            row as f32 * 8.,
        );
        cells[slot] = Some((col, row, pass));
        pass
    })
}

fn sweep(unit: Hitbox, dx: f32, dy: f32, mut passable: impl FnMut(i32, i32) -> bool) -> (f32, f32) {
    let (mut x, mut y) = unit.point;
    if !dx.is_finite() || !dy.is_finite() {
        return (x, y);
    }
    if unit_stats(unit.kind).is_none_or(|s| !s.ground_solidity)
        || (unit.elevation >= 0.09 && !unit_movement(unit.kind).allow_leg_step)
    {
        return (x + dx, y + dy);
    }
    if dx.abs() < 0.0001 && dy.abs() < 0.0001 {
        return (x, y);
    }
    let size = (unit.size * 0.66).min(7.8);
    let half = size * 0.5;
    for (horizontal, delta) in [(true, dx), (false, dy)] {
        let mut remaining = delta.clamp(-1000., 1000.);
        loop {
            let step = remaining.clamp(-1., 1.);
            let (sx, sy) = (x - half, y - half);
            let (ex, ey) = if horizontal {
                (sx + step, sy)
            } else {
                (sx, sy + step)
            };
            let (nx, ny) = resolve(&mut passable, size, ex, ey);
            x += nx - sx;
            y += ny - sy;
            remaining -= step;
            if remaining == 0. {
                break;
            }
        }
    }
    (x, y)
}

/// The displacement used by arc shields and mech legs is the difference
/// between physics samples. A velocity cannot capture slides or pushes.
pub(crate) fn sample_motion(world: &DynamicWorld, dt: f32) {
    let mut now = Vec::new();
    if !world.enemies.is_empty() {
        now.extend(world.enemies.iter().map(|u| (u.id, (u.x, u.y))));
    }
    if !world.players.is_empty() {
        now.extend(
            world
                .players
                .iter()
                .filter(|p| !p.dead)
                .map(|p| (p.unit_id, (p.x, p.y))),
        );
    }
    // Falling aircraft stay in the physics group. A controller restored
    // from MSAV can still lead a target during its descent.
    now.extend(
        world
            .game_state
            .extras
            .destruction
            .lock()
            .visible_falls()
            .map(|w| (w.unit.id, (w.unit.x, w.unit.y))),
    );
    let mut steps = Vec::new();
    let mut samples = world.game_state.extras.unit_motion.lock();
    // Keep the allocation and update each body through one lookup.
    // An ID missing for even one sample must start at rest on reuse.
    for (id, (x, y)) in now {
        let sample = samples
            .entry(id)
            .or_insert_with(|| crate::state::game_state::MotionSample {
                position: (x, y),
                ..Default::default()
            });
        sample.delta = (x - sample.position.0, y - sample.position.1);
        sample.position = (x, y);
        sample.previous_walk = std::mem::take(&mut sample.walked);
        if sample.previous_walk {
            steps.push((id, sample.delta));
        }
        sample.splash_sampled = false;
        sample.sampled = true;
    }
    samples.retain(|_, s| std::mem::take(&mut s.sampled));
    // Retain scans the allocated buckets. Avoid paying for the largest
    // wave of the match on every subsequent tick after it is defeated.
    if samples.capacity() > (samples.len() * 4).max(256) {
        samples.shrink_to_fit();
    }
    drop(samples);
    for (id, delta) in steps {
        if let Some(mut u) = world.enemies.get_mut(&id) {
            super::steering::step_legs(&mut u, delta, dt);
        }
    }
}

pub(crate) fn displacement(world: &DynamicWorld, id: i32) -> (f32, f32) {
    last_step(world, id).unwrap_or_default()
}

pub(crate) fn last_step(world: &DynamicWorld, id: i32) -> Option<(f32, f32)> {
    world
        .game_state
        .extras
        .unit_motion
        .lock()
        .get(&id)
        .map(|s| s.delta)
}

#[test]
fn contact_samples_expire_between_moves_and_distinguish_cells_four_tiles_apart() {
    use crate::network::{buildings::construction::rebuild_footprints, world::DynamicTile};
    let mut world = super::authority_tests::authority_world();
    world.floors.fill(33);
    let door = (10 << 16) | 10;
    world.tiles.insert(
        door,
        DynamicTile {
            position: door,
            block: 228,
            occupied: vec![door],
            ..Default::default()
        },
    );
    rebuild_footprints(&world);
    let unit = EnemyUnit {
        unit_type: 0,
        x: 48.,
        y: 80.,
        ..Default::default()
    };
    for open in [false, true, false] {
        world.tiles.get_mut(&door).unwrap().door_open = open;
        let (end, _) = slide(&world, &unit, 112., 0.);
        if open {
            assert_eq!(end, 160.);
        } else {
            assert!((64. ..76.).contains(&end), "{end}");
        }
        for dx in [0.5, 9.25, 35.5, 113., -73.] {
            for dy in [0., -81.5, 5., 123.75] {
                let reference = sweep(Hitbox::of(&unit, unit.elevation), dx, dy, |col, row| {
                    crate::network::combat::collision_position_passable(
                        &world,
                        &unit,
                        col as f32 * 8.,
                        row as f32 * 8.,
                    )
                });
                assert_eq!(slide(&world, &unit, dx, dy), reference);
            }
        }
    }
}

#[test]
fn samples_retire_missing_ids_without_resetting_surviving_steps() {
    let w = super::authority_tests::authority_world();
    let add = |id, x| {
        w.enemies.insert(
            id,
            EnemyUnit {
                id,
                x,
                y: 40.,
                ..Default::default()
            },
        );
    };
    add(1, 40.);
    add(2, 60.);
    sample_motion(&w, 1.);
    {
        let mut motion = w.game_state.extras.unit_motion.lock();
        motion.reserve(8192);
        let one = motion.get_mut(&1).unwrap();
        one.splash_distance = 3.;
        one.splash_sampled = true;
        one.walked = true;
    }
    w.enemies.remove(&2);
    w.enemies.get_mut(&1).unwrap().x += 4.;
    sample_motion(&w, 1.);
    assert_eq!(displacement(&w, 1), (4., 0.));
    {
        let motion = w.game_state.extras.unit_motion.lock();
        assert_eq!(motion.len(), 1);
        assert!(motion.capacity() <= 256);
        let one = &motion[&1];
        assert_eq!(one.splash_distance, 3.);
        assert!(one.previous_walk && !one.walked && !one.splash_sampled);
    }
    add(2, 120.);
    sample_motion(&w, 1.);
    assert_eq!(displacement(&w, 2), (0., 0.));
    assert!(!w.game_state.extras.unit_motion.lock()[&1].previous_walk);
}
