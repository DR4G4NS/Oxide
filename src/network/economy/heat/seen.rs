//! A relay sees the upstream set as it was at the instant of the read.
//! Later visits may extend that set, including visits on the same stack.
//! A persistent binary trie shares unchanged subtrees along long chains.
//! Branches split on strictly decreasing position bits, so neither a map
//! nor a save can make the recursion deeper than a packed coordinate.
use crate::network::world::BuildingIdentity;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Clone, Default)]
pub(super) struct Seen(Option<Arc<Node>>);

#[derive(Debug)]
enum Node {
    Cell(BuildingIdentity),
    Fork {
        bit: u32,
        first: i32,
        low: Arc<Node>,
        high: Arc<Node>,
    },
}

impl Node {
    fn first(&self) -> i32 {
        match self {
            Self::Cell(id) => id.position,
            Self::Fork { first, .. } => *first,
        }
    }

    fn mask(&self) -> u32 {
        match self {
            Self::Cell(_) => 0,
            Self::Fork { bit, .. } => *bit,
        }
    }

    fn difference(&self, other: &Self) -> u32 {
        let bits = (self.first() ^ other.first()) as u32;
        if bits == 0 {
            0
        } else {
            1 << (31 - bits.leading_zeros())
        }
    }

    fn fork(low: &Arc<Self>, high: &Arc<Self>, bit: u32) -> Arc<Self> {
        Arc::new(Self::Fork {
            bit,
            first: low.first(),
            low: low.clone(),
            high: high.clone(),
        })
    }

    fn merge(a: &Arc<Self>, b: &Arc<Self>) -> Arc<Self> {
        if Arc::ptr_eq(a, b) {
            return a.clone();
        }
        let difference = a.difference(b);
        if difference > a.mask().max(b.mask()) {
            return if a.first() as u32 & difference == 0 {
                Self::fork(a, b, difference)
            } else {
                Self::fork(b, a, difference)
            };
        }
        if b.mask() > a.mask() {
            return Self::merge(b, a);
        }
        let Self::Fork { bit, low, high, .. } = a.as_ref() else {
            let (Self::Cell(one), Self::Cell(two)) = (a.as_ref(), b.as_ref()) else {
                unreachable!()
            };
            // A replacement at the same position has a new generation.
            return if one.generation >= two.generation {
                a.clone()
            } else {
                b.clone()
            };
        };
        let (l, r) = match b.as_ref() {
            Self::Fork {
                bit: other,
                low: x,
                high: y,
                ..
            } if bit == other => (Self::merge(low, x), Self::merge(high, y)),
            _ if b.first() as u32 & bit == 0 => (Self::merge(low, b), high.clone()),
            _ => (low.clone(), Self::merge(high, b)),
        };
        if Arc::ptr_eq(low, &l) && Arc::ptr_eq(high, &r) {
            a.clone()
        } else {
            Self::fork(&l, &r, *bit)
        }
    }
}

impl Seen {
    pub(super) fn contains(&self, id: BuildingIdentity) -> bool {
        let Some(mut node) = self.0.as_deref() else {
            return false;
        };
        loop {
            match node {
                Node::Cell(cell) => return *cell == id,
                Node::Fork { bit, low, high, .. } => {
                    node = if id.position as u32 & bit == 0 {
                        low
                    } else {
                        high
                    }
                }
            }
        }
    }

    fn extend(&mut self, node: &Arc<Node>) {
        self.0 = Some(
            self.0
                .as_ref()
                .map_or_else(|| node.clone(), |old| Node::merge(old, node)),
        );
    }

    pub(super) fn visit(&mut self, source: BuildingIdentity, upstream: &Self) {
        if let Some(prev) = &upstream.0 {
            self.extend(prev);
        }
        if !self.contains(source) {
            self.extend(&Arc::new(Node::Cell(source)));
        }
    }
}

// Save shared prefixes only once. References always point backwards.
// This preserves sharing even for a long run of fully warmed conductors.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(super) enum Saved {
    Cell(i32, u64),
    Fork(u32, u32),
}

#[derive(Default)]
pub(super) struct Writer {
    pub nodes: Vec<Saved>,
    indices: HashMap<*const Node, u32>,
}
impl Writer {
    pub fn root(&mut self, seen: &Seen) -> Option<u32> {
        seen.0.as_ref().map(|root| self.index(root))
    }
    fn index(&mut self, n: &Arc<Node>) -> u32 {
        let key = Arc::as_ptr(n);
        if let Some(id) = self.indices.get(&key) {
            return *id;
        }
        let saved = match n.as_ref() {
            Node::Cell(c) => Saved::Cell(c.position, c.generation),
            Node::Fork { low, high, .. } => Saved::Fork(self.index(low), self.index(high)),
        };
        let index = self.nodes.len() as u32;
        self.nodes.push(saved);
        self.indices.insert(key, index);
        index
    }
}

pub(super) fn read(saved: &[Saved], within: impl Fn(i32) -> bool) -> Option<Vec<Seen>> {
    let mut roots: Vec<Seen> = Vec::with_capacity(saved.len());
    for &entry in saved {
        let node = match entry {
            Saved::Cell(position, generation) if within(position) => {
                Arc::new(Node::Cell(BuildingIdentity {
                    position,
                    generation,
                }))
            }
            Saved::Cell(..) => return None,
            Saved::Fork(i, j) => {
                let a = roots.get(i as usize)?.0.as_ref()?;
                let b = roots.get(j as usize)?.0.as_ref()?;
                let bit = a.difference(b);
                if bit <= a.mask().max(b.mask()) || a.first() as u32 & bit != 0 {
                    return None;
                }
                Node::fork(a, b, bit)
            }
        };
        roots.push(Seen(Some(node)));
    }
    Some(roots)
}

#[cfg(test)]
mod tests;
