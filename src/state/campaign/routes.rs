//! Source selection for a campaign launch. The identity of the source and
//! its stock are independent of the sector currently loaded on the host.
use super::{Campaign, Stock};
use crate::game::campaign::{grid, preset};

impl Campaign {
    pub fn enemy_neighbors(&self, id: &str) -> usize {
        grid::get(id).map_or(0, |s| {
            s.neighbors
                .iter()
                .filter(|other| {
                    let key = other.as_str();
                    grid::get(key).is_some_and(|n| n.enemy)
                        && !self.bases.get(key).is_some_and(|b| b.has_core)
                        && !preset(key).is_some_and(|p| p.require_unlock)
                })
                .count()
        })
    }

    /// Mandatory cargo is known before selecting a launch site. User-selected
    /// cargo and construction costs are checked against that one site later.
    pub fn launch_candidate(&self, to: &str, fixed: Option<&Stock>) -> Option<&'static str> {
        let dst = grid::get(to)?;
        let selected = self
            .active
            .as_deref()
            .and_then(grid::get)
            .filter(|c| c.planet == dst.planet);
        let eligible = |id: &str| self.bases.get(id).filter(|b| b.captured() && id != to);
        let near = || dst.neighbors.iter().filter_map(|n| grid::get(n));
        if dst.planet == "serpulo" && !preset(to).is_some_and(|p| p.require_unlock) {
            // Numbered sectors require an adjacent Foundation or Nucleus.
            let numbered = |c: &&grid::Cell| eligible(c.id).is_some_and(|b| b.core_size >= 4);
            return selected
                .filter(|s| dst.neighbors.iter().any(|id| id == s.id))
                .filter(numbered)
                .or_else(|| near().find(numbered))
                .map(|c| c.id);
        }
        let funded = |c: &&grid::Cell| {
            eligible(c.id).is_some_and(|b| {
                fixed.is_none_or(|cargo| {
                    cargo
                        .iter()
                        .zip(&b.stock())
                        .all(|(cost, stock)| cost <= stock)
                })
            })
        };
        let active = selected.filter(funded);
        if fixed.is_none() {
            if let Some(c) =
                active.filter(|s| dst.neighbors.iter().any(|id| id == s.id) || preset(to).is_some())
            {
                return Some(c.id);
            }
            if let Some(c) = near().find(funded) {
                return Some(c.id);
            }
            preset(to)?;
        } else if let Some(c) = active {
            return Some(c.id);
        }
        let distance = |cell: &grid::Cell| {
            let d = dst.distance_squared(cell);
            if fixed.is_some() {
                d.sqrt()
            } else {
                d
            }
        };
        // Arc's filtered minimum keeps the *last* equal value. In the
        // symmetric grid two adjacent tiles can have the same f32 distance.
        grid::CELLS
            .iter()
            .rev()
            .filter(|c| c.planet == dst.planet)
            .filter(funded)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .map(|c| c.id)
    }
}

#[cfg(test)]
#[test]
fn sector_routes_observe_frozen_bases_distance_neighbors_and_fixed_stock() {
    use crate::{
        game::{campaign::playable, content::block_size},
        network::codec::Writes,
        state::campaign::{Base, ITEMS},
    };
    use std::{fs, path::Path};
    let mut data = Vec::new();
    data.write_utf(include_str!("../../game/sector_grid.tsv"))
        .unwrap();
    let mut fixed = [0; ITEMS];
    fixed[9] = 80;
    let mut choices = 0;
    let mut routes = 0;
    for dst in grid::CELLS.iter() {
        let candidates: Vec<_> = dst
            .neighbors
            .iter()
            .take(3)
            .map(|s| s.as_str())
            .chain(
                grid::CELLS
                    .iter()
                    .filter(|x| {
                        x.planet == dst.planet
                            && x.id != dst.id
                            && !dst.neighbors.iter().any(|id| id == x.id)
                    })
                    .map(|x| x.id)
                    .take(2),
            )
            .collect();
        // Each candidate has a saved core type, items and attack state.
        // 0 absent, 1 attacked, 2 small, 3 medium, 4 large, 5 short of silicon.
        for (active, cases) in [
            (0, [0, 0, 0, 0, 0]),
            (3, [2, 3, 4, 3, 2]),
            (1, [1, 1, 2, 4, 3]),
            (4, [0, 0, 0, 3, 3]),
            (1, [1, 5, 2, 3, 2]),
            (3, [3, 4, 5, 2, 4]),
            (0, [2, 3, 0, 4, 0]),
            (0, [0, 0, 0, 3, 4]),
        ] {
            let mut campaign = Campaign::default();
            data.write_utf(dst.id).unwrap();
            let selected = if active == 0 {
                ""
            } else {
                candidates[active - 1]
            };
            data.write_utf(selected).unwrap();
            if !selected.is_empty() {
                campaign.active = Some(selected.into());
            }
            data.write_b(cases.iter().filter(|&&n| n != 0).count() as u8)
                .unwrap();
            for (id, case) in candidates.iter().copied().zip(cases) {
                if case == 0 {
                    continue;
                }
                let block = match case {
                    2 => 339,
                    4 => 341,
                    _ => 340,
                };
                let mut b = Base {
                    has_core: true,
                    core_size: block_size(block),
                    waves: case == 1,
                    capacity: 1000,
                    ..Default::default()
                };
                b.items[9] = if case == 5 { 79 } else { 80 };
                data.write_utf(id).unwrap();
                data.write_s(block).unwrap();
                data.write_bool(b.waves).unwrap();
                data.write_i(b.items[9]).unwrap();
                campaign.bases.insert(id.into(), b);
            }
            let target = preset(dst.id);
            let need = target.is_some_and(|p| !p.loadout).then_some(&fixed);
            let from = campaign.launch_candidate(dst.id, need);
            choices += usize::from(from.is_some());
            routes += 1;
            data.write_s(from.map_or(-1, |n| playable(n).unwrap().1 as i16))
                .unwrap();
            data.write_b(campaign.enemy_neighbors(dst.id) as u8)
                .unwrap();
        }
    }
    assert_eq!(routes, 2912);
    assert!(choices > 1500 && choices < routes);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        fs::write(Path::new(&dir).join("routes.bin"), data).unwrap();
    }
}
