//! Vanilla planet grid used for sector adjacency and launch distances.
//! Grid order also breaks ties between equally close launch sites.
use super::playable;
use std::{collections::HashMap, sync::LazyLock};

pub(crate) struct Cell {
    pub id: &'static str,
    pub planet: &'static str,
    pub(super) index: u16,
    pub(crate) position: [f32; 3],
    pub enemy: bool,
    pub neighbors: Vec<String>,
}

impl Cell {
    pub fn distance_squared(&self, other: &Self) -> f32 {
        let [x, y, z] = self.position;
        let [a, b, c] = other.position;
        (x - a) * (x - a) + (y - b) * (y - b) + (z - c) * (z - c)
    }
}

pub(crate) static CELLS: LazyLock<Vec<Cell>> = LazyLock::new(|| {
    include_str!("../sector_grid.tsv")
        .lines()
        .skip(1)
        .map(|row| {
            let [id, x, y, z, enemy, near] =
                row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            let (planet, index) = playable(id).unwrap();
            Cell {
                id,
                planet,
                index,
                position: [x, y, z].map(|n| n.parse().unwrap()),
                enemy: enemy.parse().unwrap(),
                neighbors: near
                    .split(',')
                    .map(|idx| format!("{planet}-{idx}"))
                    .collect(),
            }
        })
        .collect()
});

static BY_ID: LazyLock<HashMap<&'static str, &'static Cell>> =
    LazyLock::new(|| CELLS.iter().map(|cell| (cell.id, cell)).collect());

pub(crate) fn get(id: &str) -> Option<&'static Cell> {
    BY_ID.get(id).copied()
}

#[cfg(test)]
#[test]
fn planet_graph_is_symmetric_and_in_sector_order() {
    assert_eq!(CELLS.len(), 364);
    assert_eq!(BY_ID.len(), CELLS.len());
    for (planet, count) in [("serpulo", 272), ("erekir", 92)] {
        let cells: Vec<_> = CELLS.iter().filter(|c| c.planet == planet).collect();
        assert_eq!(cells.len(), count);
        let mut edges = 0;
        for (i, c) in cells.iter().enumerate() {
            assert_eq!(c.id, format!("{planet}-{i}"));
            assert!((5..=6).contains(&c.neighbors.len()));
            edges += c.neighbors.len();
            for n in &c.neighbors {
                let other = get(n).unwrap();
                assert!(other.neighbors.iter().any(|key| key == c.id));
                assert!(other.distance_squared(c) > 0.);
            }
        }
        assert_eq!(edges, 6 * count - 12);
    }
}
