//! Ordering and return paths are local to a world. A native map starts
//! with new building identities, while a JSON continuation retains both.
use super::{
    conductor, handles,
    seen::{self, Seen},
    Conductor, DynamicTile, DynamicWorld,
};
use crate::{game::content::block_stats, network::world::BuildingIdentity};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) fn tracks(block: i16) -> bool {
    handles(block) || crate::game::turrets::turret(block).is_some_and(|t| t.heat > 0.)
}

#[derive(Debug, Default)]
pub(crate) struct Contacts {
    sites: HashMap<i32, Site>,
}

#[derive(Debug, Default)]
struct Site {
    age: u64,
    peers: Option<Vec<i32>>,
    seen: Option<Seen>,
}

impl Contacts {
    fn at(&mut self, id: BuildingIdentity) -> &mut Site {
        let slot = self.sites.entry(id.position).or_default();
        if slot.age != id.generation {
            *slot = Site {
                age: id.generation,
                ..Site::default()
            };
        }
        slot
    }
    fn site(&self, t: &DynamicTile) -> Option<&Site> {
        self.sites
            .get(&t.position)
            .filter(|s| s.age == t.generation)
    }

    pub(crate) fn missing(&self, t: &DynamicTile) -> bool {
        tracks(t.block) && self.peers(t).is_none()
    }
    pub(crate) fn replace(&mut self, id: BuildingIdentity, peers: Vec<i32>) {
        self.at(id).peers = Some(peers);
    }
    pub(crate) fn attach(&mut self, id: BuildingIdentity, peer: i32, append: bool) {
        if let Some(peers) = &mut self.at(id).peers {
            if append {
                if !peers.contains(&peer) {
                    peers.push(peer);
                }
            } else {
                peers.retain(|&p| p != peer);
            }
        }
    }
    pub(crate) fn remove(&mut self, p: i32) {
        self.sites.remove(&p);
    }
    pub(super) fn peers(&self, t: &DynamicTile) -> Option<&[i32]> {
        self.site(t)?.peers.as_deref()
    }
    pub(super) fn updated(&mut self, t: &DynamicTile, seen: Seen) {
        self.at(t.identity()).seen = Some(seen);
    }

    pub(super) fn prior(&self, nodes: &HashMap<i32, DynamicTile>, t: &DynamicTile) -> Seen {
        if let Some(visited) = self.site(t).and_then(|s| s.seen.as_ref()) {
            return visited.clone();
        }
        // Older JSON stored direct edges. Recover the old reachability
        // relation for the first read, before any relay is visited.
        let mut visited = Seen::default();
        let mut pending = vec![t];
        while let Some(tile) = pending.pop() {
            if let Some(old) = Conductor::get(tile) {
                for source in old.inputs.iter().filter_map(|p| nodes.get(p)) {
                    if conductor(source.block) && !visited.contains(source.identity()) {
                        visited.visit(source.identity(), &Seen::default());
                        pending.push(source);
                    }
                }
            }
        }
        visited
    }

    pub(crate) fn save(&self, tiles: &[DynamicTile]) -> Option<Snapshot> {
        if self.sites.is_empty() {
            return None;
        }
        let mut writer = seen::Writer::default();
        let mut current = tiles.iter().filter(|t| tracks(t.block)).collect::<Vec<_>>();
        current.sort_unstable_by_key(|t| t.position);
        let sites = current
            .into_iter()
            .filter_map(|t| {
                let entry = self.site(t)?;
                let root = entry.seen.as_ref().and_then(|s| writer.root(s));
                Some(SavedSite {
                    pos: t.position,
                    age: t.generation,
                    peers: entry.peers.clone(),
                    root,
                })
            })
            .collect::<Vec<_>>();
        (!sites.is_empty()).then_some(Snapshot {
            sites,
            nodes: writer.nodes,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    sites: Vec<SavedSite>,
    nodes: Vec<seen::Saved>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedSite {
    pos: i32,
    age: u64,
    peers: Option<Vec<i32>>,
    root: Option<u32>,
}

impl Snapshot {
    pub(crate) fn restore(
        &self,
        tiles: &dashmap::DashMap<i32, DynamicTile>,
        within: impl Fn(i32) -> bool,
    ) -> Option<Contacts> {
        if self.sites.len() > tiles.len() {
            return None;
        }
        let roots = seen::read(&self.nodes, &within)?;
        let mut contacts = Contacts::default();
        for row in &self.sites {
            let t = tiles.get(&row.pos)?;
            if !tracks(t.block) || t.generation != row.age || contacts.sites.contains_key(&row.pos)
            {
                return None;
            }
            if let Some(peers) = &row.peers {
                if peers.len() > 4 * usize::from(block_stats(t.block).size)
                    || peers
                        .iter()
                        .enumerate()
                        .any(|(i, p)| !within(*p) || *p == row.pos || peers[..i].contains(p))
                {
                    return None;
                }
            }
            let seen = match row.root {
                Some(i) if conductor(t.block) => Some(roots.get(i as usize)?.clone()),
                Some(_) => return None,
                None => None,
            };
            contacts.sites.insert(
                row.pos,
                Site {
                    age: row.age,
                    peers: row.peers.clone(),
                    seen,
                },
            );
        }
        Some(contacts)
    }
}
