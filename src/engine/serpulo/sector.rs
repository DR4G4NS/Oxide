//! Final layers of a new survival sector. A base that already exists
//! always resumes its own MSAV instead of entering the generator.
use super::{ruins::Ruin, Landscape, Region};
use crate::{
    engine::{arc_rand::ArcRand, base_parts::BaseParts},
    game::weather::{climate, Schedule},
};

pub(crate) struct Sector {
    pub area: &'static Region,
    pub floors: Vec<i16>,
    pub overlays: Vec<i16>,
    pub blocks: Vec<i16>,
    pub ruins: Vec<Ruin>,
    pub spawn: i32,
    pub naval: bool,
    pub weather: Vec<Schedule>,
}

impl Region {
    pub(crate) fn generate(&'static self, catalog: &BaseParts, random: &mut ArcRand) -> Sector {
        let mut map = Landscape::new(self, 0);
        let (layout, border) = map.shape(|_| {});
        let ruins = map.ruins(&border, layout.spawn, catalog);
        for t in &mut map.tiles {
            if !t.surface().surface {
                t.ore = 0;
            }
        }
        let (x, y) = layout.spawn;
        let spawn = x << 16 | y;
        for (a, b) in layout.enemies {
            let i = map.index(a, b);
            map.tiles[i].ore = 1;
        }
        for v in y - 1..=y + 1 {
            for u in x - 1..=x + 1 {
                let i = map.index(u, v);
                map.tiles[i].block = 339;
            }
        }
        let weather = climate(
            map.tiles
                .iter()
                .zip(border)
                .filter(|(_, d)| *d < 3)
                .map(|(t, _)| (t.floor, t.ore, t.block)),
            random,
        );
        Sector {
            area: self,
            floors: map.tiles.iter().map(|t| t.floor).collect(),
            overlays: map.tiles.iter().map(|t| t.ore).collect(),
            blocks: map.tiles.iter().map(|t| t.block).collect(),
            ruins,
            spawn,
            naval: layout.naval,
            weather,
        }
    }
}
