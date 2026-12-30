//! Research spends other, unfrozen bases on the same planet before
//! drawing from the current core. A partial payment is not an unlock.
use super::{invalid, Base, Campaign, Result, Stock};
use crate::game::campaign::{
    initially_unlocked, playable,
    tree::{self, Node, Objective},
};

mod funding;
use funding::Funding;

pub(crate) struct Payment {
    pub spent: Stock,
    pub finished: bool,
    pub unlocked: Vec<&'static Node>,
}

impl Campaign {
    pub fn has(&self, name: &str) -> bool {
        initially_unlocked(name) == Some(true)
            || self.unlocked.contains(name)
            || self
                .effects
                .iter()
                .any(|&id| crate::game::status::status_name(id) == Some(name))
    }

    pub fn visible_research(&self) -> Vec<String> {
        let mut items = tree::NODES
            .iter()
            .filter(|n| self.has(n.name))
            .map(|n| n.name.to_owned())
            .collect::<Vec<_>>();
        items.sort_unstable();
        items.dedup();
        items
    }

    fn objective(&self, goal: Objective) -> bool {
        match goal {
            Objective::Unlocked(name) | Objective::Produced(name) => self.has(name),
            Objective::Captured(id) => self.bases.get(id).is_some_and(Base::captured),
            Objective::Base(id) => self.bases.get(id).is_some_and(|s| s.has_core),
            Objective::Planet(planet) => self
                .bases
                .iter()
                .any(|(id, s)| s.has_core && playable(id).is_some_and(|(p, _)| p == planet)),
        }
    }

    fn eligible(&self, node: &Node) -> bool {
        node.parent.is_none_or(|parent| self.has(parent))
            && node.objectives.iter().all(|&goal| self.objective(goal))
    }

    pub fn automatic(&mut self) -> Vec<&'static Node> {
        let mut result = Vec::new();
        for node in &*tree::NODES {
            if node.required.is_empty() && !self.has(node.name) && self.eligible(node) {
                self.unlocked.insert(node.name.into());
                result.push(node);
            }
        }
        result
    }

    /// A production event can unlock a resource with no technology node.
    /// Only the tree-backed subset belongs in NetworkIO's research list.
    pub fn discover(&mut self, kind: u8, id: i16) -> Option<&'static str> {
        use crate::game::resources::{item_name_from_id, liquid_name_from_id};
        let name = match kind {
            0 => item_name_from_id(id)?,
            4 => liquid_name_from_id(id)?,
            _ => tree::by_id(kind, id)?.name,
        };
        if self.has(name) {
            return None;
        }
        self.unlocked.insert(name.into());
        Some(name)
    }

    pub fn research(&mut self, active: &str, name: &str) -> Result<Payment> {
        let (planet, _) = playable(active).ok_or_else(|| invalid("no campaign planet"))?;
        let node = tree::find(planet, name)
            .ok_or_else(|| invalid("unknown technology for this planet"))?;
        if !self.bases.get(active).is_some_and(|s| s.has_core) {
            return Err(invalid("current base has no core"));
        }
        if self.has(name) {
            return Err(invalid("already researched"));
        }
        if !self.eligible(node) {
            return Err(invalid("parent or objectives still locked"));
        }
        let key = format!("{planet}/{name}");
        let mut paid = self.paid.remove(&key).unwrap_or_default();
        let mut spent = Stock::default();
        let mut finished = true;
        // A JVM's sector identities never enter saves or the wire. Use
        // stable sector indices for local purchases across restarts.
        let mut funding = Funding::new(self, planet, active, i32::from);
        for &(item, amount) in &node.required {
            let used = funding.contribute(item, amount - paid[item]);
            paid[item] += used;
            spent[item] += used;
            finished &= paid[item] >= amount;
        }
        let mut unlocked = Vec::new();
        if finished {
            self.unlocked.insert(node.name.into());
            unlocked.push(node);
            unlocked.extend(self.automatic());
        } else if paid.iter().any(|n| *n > 0) {
            self.paid.insert(key, paid);
        }
        Ok(Payment {
            spent,
            finished,
            unlocked,
        })
    }
}

#[cfg(test)]
mod progression;
