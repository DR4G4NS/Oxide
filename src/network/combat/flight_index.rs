//! Spatial queries shared by the projectile update pass. The first shot
//! requiring a search builds its index. A subsequent impact invalidates
//! the view before another shot can acquire or hit a stale target.
use super::{
    damage::segment_hitbox_entry,
    sweep,
    targeting::{visit_structures, Structure},
};
use crate::{
    game::bullet_catalog::BulletCollision,
    network::{
        units::nearby::{Entry, Index},
        world::{DynamicWorld, ProjectileHit},
    },
};
use std::cell::OnceCell;

type Point = (f32, f32);

struct Layer {
    team: u8,
    sites: Vec<Entry<Structure>>,
    tree: OnceCell<Index>,
}

#[derive(Default)]
pub(super) struct FlightIndex {
    structures: OnceCell<Vec<Layer>>,
    units: OnceCell<sweep::Frame>,
}

pub(crate) fn initialize_targets(world: &DynamicWorld) {
    let mut sites = crate::network::units::nearby::sites::Buildings::new(world);
    for layer in FlightIndex::default().buildings(world) {
        for site in &layer.sites {
            sites.register(layer.team, site.value.pos, site.value.block);
        }
    }
    sites.baseline();
    *world.strategy.target_sites.write() = Some(sites);
}

/// A missed placement would make a real target invisible to every spatial
/// query. Compare the complete registry against the underlying world, even
/// for teams and positions the fixture's turrets never visit.
#[cfg(test)]
pub(crate) fn assert_registered(world: &DynamicWorld) {
    let mut expected = std::collections::HashMap::new();
    visit_structures(world, |s| {
        if s.block > 0 && s.health > 0. && crate::game::content::block_stats(s.block).has_building {
            assert!(
                expected.insert(s.pos, (s.team, s.block)).is_none(),
                "duplicate origin {}",
                s.pos
            );
        }
    });
    let bounds = [0., 0., world.width as f32 * 8., world.height as f32 * 8.];
    let index = world.strategy.target_sites.read();
    let sites = index
        .as_ref()
        .expect("published world needs a building index");
    for team in 0..=u8::MAX {
        sites.visit_rect(
            bounds,
            |side| side == team,
            |pos| {
                let block = sites.block(pos).expect("unregistered building in tree");
                assert_eq!(
                    expected.remove(&pos),
                    Some((team, block)),
                    "registration at {pos}"
                );
            },
        );
    }
    assert!(
        expected.is_empty(),
        "{} buildings missing, including {:?}",
        expected.len(),
        expected.iter().next()
    );
}

impl FlightIndex {
    pub fn units(&self, world: &DynamicWorld) -> &sweep::Frame {
        self.units.get_or_init(|| sweep::Frame::new(world))
    }

    fn buildings(&self, world: &DynamicWorld) -> &[Layer] {
        self.structures.get_or_init(|| {
            let mut sites = Vec::new();
            visit_structures(world, |s| {
                if s.block > 0 && s.health > 0. {
                    sites.push(s);
                }
            });
            // Read generations only after visit_structures drops its tile
            // guards. Map origins without generations use tile scan order.
            let mut groups: Vec<Layer> = Vec::new();
            sites.sort_by_cached_key(|s| {
                let generation = world.tiles.get(&s.pos).map_or(0, |t| t.generation);
                (generation, s.pos.rotate_left(16) as u32)
            });
            let mut layers = [usize::MAX; 256];
            for s in sites {
                let i = &mut layers[usize::from(s.team)];
                if *i == usize::MAX {
                    *i = groups.len();
                    groups.push(Layer {
                        team: s.team,
                        sites: Vec::new(),
                        tree: OnceCell::new(),
                    });
                }
                let target = s.target();
                groups[*i].sites.push(Entry {
                    x: target.point.0,
                    y: target.point.1,
                    size: 2. * target.radius,
                    value: s,
                });
            }
            groups
        })
    }

    pub fn visit_buildings_in_rect(
        &self,
        world: &DynamicWorld,
        rect: [f32; 4],
        allow: impl Fn(u8) -> bool,
        mut accept: impl FnMut(&Entry<Structure>),
    ) {
        for layer in self.buildings(world) {
            if allow(layer.team) {
                let tree = layer
                    .tree
                    .get_or_init(|| Index::buildings(world, &layer.sites));
                tree.visit_rect(&layer.sites, rect, &mut accept);
            }
        }
    }

    pub fn line(
        &self,
        world: &DynamicWorld,
        team: u8,
        from: Point,
        to: Point,
        collision: BulletCollision,
    ) -> Vec<(f32, ProjectileHit)> {
        let mut hits = Vec::new();
        if !collision.ground || !collision.tiles {
            return hits;
        }
        // The broad phase uses strict overlap. Include both end points
        // and grazing edges, then evaluate the original closed segment.
        let bounds = [
            from.0.min(to.0) - 1.,
            from.1.min(to.1) - 1.,
            (to.0 - from.0).abs() + 2.,
            (to.1 - from.1).abs() + 2.,
        ];
        self.visit_buildings_in_rect(
            world,
            bounds,
            |side| team != side || collision.team,
            |entry| {
                let s = entry.value;
                if s.block == crate::network::buildings::dummy::BLOCK {
                    return;
                }
                if let Some(t) =
                    segment_hitbox_entry(from, to, (entry.x, entry.y), entry.size * 0.5)
                {
                    hits.push((t, s.id()));
                }
            },
        );
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits
    }
}
