use super::*;
use std::collections::BTreeMap;

fn building(p: i32, generation: u64) -> BuildingIdentity {
    BuildingIdentity {
        position: ((p % 61) << 16) | (p / 61),
        generation,
    }
}

#[test]
fn transitive_sets_are_snapshots_of_the_previous_visit_and_respect_replacements() {
    let mut sources = vec![Seen::default(); 17];
    let mut reference = vec![BTreeMap::new(); sources.len()];
    let mut state = 2737135u32;
    for step in 1..=800 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let source = state as usize % sources.len();
        let into = (state >> 8) as usize % sources.len();
        let input = building(((state >> 16) % 127) as i32, step);
        let before = sources[source].clone();
        sources[into].visit(input, &before);
        for (p, n) in reference[source].clone() {
            let v = reference[into].entry(p).or_insert(0u64);
            *v = (*v).max(n);
        }
        reference[into].insert(input.position, input.generation);
        if source != into {
            assert!(!sources[source].contains(input));
        }
        for (&position, &generation) in &reference[into] {
            assert!(sources[into].contains(BuildingIdentity {
                position,
                generation
            }));
            assert!(!sources[into].contains(BuildingIdentity {
                position,
                generation: generation - 1
            }));
        }
        if step % 31 == 0 {
            sources[into] = Seen::default();
            reference[into].clear();
        }
    }
}

#[test]
fn a_long_route_shares_upstream_branches_in_memory_and_on_disk() {
    const N: i32 = 4096;
    let mut history = Vec::new();
    let mut seen = Seen::default();
    for i in 0..N {
        seen.visit(building(i, 1), &Seen::default());
        history.push(seen.clone());
    }
    let mut writer = Writer::default();
    let roots = history
        .iter()
        .map(|set| writer.root(set).unwrap())
        .collect::<Vec<_>>();
    // One new leaf and at most one new fork per position bit on the
    // way to the root. A flat list for each site would exceed 8M entries.
    assert!(writer.nodes.len() <= N as usize * 33);
    let raw = serde_json::to_vec(&writer.nodes).unwrap();
    let saved: Vec<Saved> = serde_json::from_slice(&raw).unwrap();
    let decoded = read(&saved, |p| p >= 0).unwrap();
    for (i, root) in roots.into_iter().enumerate() {
        let state = &decoded[root as usize];
        assert!(state.contains(building(0, 1)));
        assert!(state.contains(building(i as i32, 1)));
        assert!(!state.contains(building(i as i32 + 1, 1)));
    }
}

#[test]
fn backwards_references_must_split_disjoint_position_prefixes() {
    use Saved::{Cell, Fork};
    for data in [
        vec![Cell(-1, 0)],
        vec![Fork(0, 1)],
        vec![Cell(0, 1), Fork(0, 0)],
        vec![Cell(2, 1), Cell(1, 1), Fork(0, 1)],
        vec![Cell(1, 1), Cell(1, 2), Fork(0, 1)],
        vec![Cell(3, 1), Cell(4, 1), Fork(0, 1), Cell(5, 1), Fork(2, 3)],
    ] {
        assert!(read(&data, |p| p >= 0).is_none());
    }
}
