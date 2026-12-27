//! The parent, extra objectives and resource requirements are separate
//! gates. A content ID is scoped to a ContentType, not to the tech tree.
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Objective {
    Unlocked(&'static str),
    Produced(&'static str),
    Captured(&'static str),
    Base(&'static str),
    Planet(&'static str),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Node {
    pub planet: &'static str,
    pub name: &'static str,
    pub kind: u8,
    pub id: i16,
    pub parent: Option<&'static str>,
    pub required: Vec<(usize, i32)>,
    pub objectives: Vec<Objective>,
}

pub(crate) static NODES: LazyLock<Vec<Node>> = LazyLock::new(|| {
    include_str!("../technologies.tsv")
        .lines()
        .skip(1)
        .map(|line| {
            let row: Vec<_> = line.split('\t').collect();
            let required = row[5]
                .split_terminator(',')
                .map(|pair| {
                    let (item, amount) = pair.split_once('=').unwrap();
                    (item.parse().unwrap(), amount.parse().unwrap())
                })
                .collect();
            let objectives = row[6]
                .split(',')
                .filter(|s| *s != "-")
                .map(|entry| {
                    let (kind, name) = entry.split_once('=').unwrap();
                    match kind {
                        "research" => Objective::Unlocked(name),
                        "produce" => Objective::Produced(name),
                        "capture" => Objective::Captured(name),
                        "base" => Objective::Base(name),
                        "planet" => Objective::Planet(name),
                        _ => panic!("unknown technology objective {kind}"),
                    }
                })
                .collect();
            Node {
                planet: row[0],
                name: row[1],
                kind: row[2].parse().unwrap(),
                id: row[3].parse().unwrap(),
                parent: (!row[4].is_empty()).then_some(row[4]),
                required,
                objectives,
            }
        })
        .collect()
});

type Index = HashMap<&'static str, HashMap<&'static str, &'static Node>>;
static BY_PLANET: LazyLock<Index> = LazyLock::new(|| {
    let mut rows = Index::new();
    for n in &*NODES {
        rows.entry(n.planet).or_default().insert(n.name, n);
    }
    rows
});
static CONTENT: LazyLock<HashMap<&'static str, &'static Node>> =
    LazyLock::new(|| NODES.iter().map(|n| (n.name, n)).collect());
static BY_ID: LazyLock<HashMap<(u8, i16), &'static Node>> =
    LazyLock::new(|| NODES.iter().map(|n| ((n.kind, n.id), n)).collect());

pub(crate) fn find(planet: &str, name: &str) -> Option<&'static Node> {
    BY_PLANET.get(planet)?.get(name).copied()
}

pub(crate) fn content(name: &str) -> Option<&'static Node> {
    CONTENT.get(name).copied()
}

pub(crate) fn by_id(kind: u8, id: i16) -> Option<&'static Node> {
    BY_ID.get(&(kind, id)).copied()
}

#[test]
fn technology_objectives_resolve_to_content_and_live_sectors() {
    use super::{initially_unlocked, sector};
    assert_eq!(NODES.len(), 375);
    assert_eq!(CONTENT.len(), 367);
    for node in &*NODES {
        assert_eq!(by_id(node.kind, node.id).unwrap().name, node.name);
        assert!(initially_unlocked(node.name).is_some());
        assert_eq!(find(node.planet, node.name).unwrap().id, node.id);
        if let Some(parent) = node.parent {
            assert!(find(node.planet, parent).is_some());
        }
        for &(item, amount) in &node.required {
            assert!(item < 22 && amount >= 0);
        }
        for goal in &node.objectives {
            match goal {
                Objective::Unlocked(name) | Objective::Produced(name) => {
                    assert!(content(name).is_some())
                }
                Objective::Captured(id) | Objective::Base(id) => assert!(sector(id).is_some()),
                Objective::Planet(p) => assert!(super::known_planet(p)),
            }
        }
    }
}
