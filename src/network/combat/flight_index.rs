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
