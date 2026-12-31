//! A campaign ledger can reach every stock project without granting any
//! project directly. Simulate production, visit both planets and interrupt
//! purchases. The official dialog replays the resulting inputs and checks
//! every objective and balance before proceeding.
use super::*;
use crate::game::campaign::{preset, resolve_sector};
use std::{fs, path::Path};

#[derive(Default)]
struct Run {
    ledger: Campaign,
    trace: Vec<u8>,
    visits: usize,
    projects: usize,
    payments: usize,
    cost: i32,
}

impl Run {
    fn event(&mut self, opcode: u8, node: &Node) {
        let index = tree::NODES
            .iter()
            .position(|n| std::ptr::eq(n, node))
            .unwrap();
        self.trace.push(opcode);
        self.trace.extend((index as u16).to_be_bytes());
    }

    fn check(&mut self) {
        for node in &*tree::NODES {
            let mut bits =
                u8::from(self.ledger.has(node.name)) | (u8::from(self.ledger.eligible(node)) << 1);
            if node.kind == 9 {
                let id = resolve_sector(node.name).unwrap();
                bits |= u8::from(self.ledger.can_enter(&id).is_ok()) << 2;
            }
            self.trace.push(bits);
        }
    }

    fn reload(&mut self) {
        let serialized = serde_json::to_vec(&self.ledger).unwrap();
        let next: Campaign = serde_json::from_slice(&serialized).unwrap();
        next.validate().unwrap();
        assert_eq!(self.ledger, next);
        self.ledger = next;
    }

    fn visit(&mut self, node: &Node) {
        let id = resolve_sector(node.name).unwrap();
        self.ledger.can_enter(&id).unwrap();
        let attack = preset(&id).unwrap().capture_wave == 0;
        let base = Base {
            has_core: true,
            capacity: if node.planet == "serpulo" { 4000 } else { 2000 },
            archive: Some(self.visits as u64 + 1),
            waves: !attack,
            attack,
            ..Base::default()
        };
        self.event(1, node);
        self.ledger.active = Some(id.clone());
        assert!(self.ledger.bases.insert(id.clone(), base).is_none());
        self.visits += 1;
        self.ledger.automatic();
        self.check();
        self.event(2, node);
        self.ledger.bases.get_mut(&id).unwrap().capture();
        self.ledger.automatic();
        self.reload();
        self.check();
    }

    fn buy(&mut self, node: &Node) {
        let id = self.ledger.active.clone().unwrap();
        let key = format!("{}/{}", node.planet, node.name);
        let mut payments = 0;
        loop {
            self.event(4, node);
            let saved = self.ledger.paid.get(&key).copied().unwrap_or_default();
            let base = self.ledger.bases.get_mut(&id).unwrap();
            let mut deposit = Stock::default();
            for &(item, required) in &node.required {
                let unspent = required - saved[item];
                let limit = if payments == 0 { unspent / 2 } else { unspent };
                deposit[item] = limit.min(base.capacity);
                self.trace.extend(deposit[item].to_be_bytes());
            }
            assert_eq!(base.stock(), Stock::default());
            base.items = deposit;
            let payment = self.ledger.research(&id, node.name).unwrap();
            assert_eq!(payment.spent, deposit);
            self.payments += 1;
            self.cost += payment.spent.iter().sum::<i32>();
            payments += 1;
            assert!(payments < 200, "stalled on {}", node.name);
            if !payment.finished && payments == 1 {
                self.reload();
            }
            let saved = self.ledger.paid.get(&key).copied().unwrap_or_default();
            for &(item, _) in &node.required {
                self.trace.extend(saved[item].to_be_bytes());
            }
            self.check();
            if payment.finished {
                break;
            }
        }
        assert!(self.ledger.research(&id, node.name).is_err());
        self.projects += 1;
    }

    fn play(&mut self, planet: &str, start: &str) {
        self.visit(tree::find(planet, start).unwrap());
        let local: Vec<_> = tree::NODES
            .iter()
            .filter(|node| node.planet == planet)
            .collect();
        for node in &local {
            if matches!(node.kind, 0 | 4) {
                self.event(3, node);
                self.ledger.discover(node.kind, node.id);
                self.ledger.automatic();
                self.check();
            }
        }
        loop {
            if let Some(node) = local.iter().find(|n| {
                if n.kind != 9 || !self.ledger.has(n.name) {
                    return false;
                }
                let id = resolve_sector(n.name).unwrap();
                !self.ledger.bases.contains_key(&id) && self.ledger.can_enter(&id).is_ok()
            }) {
                self.visit(node);
            } else if let Some(node) = local.iter().find(|n| {
                !n.required.is_empty() && !self.ledger.has(n.name) && self.ledger.eligible(n)
            }) {
                self.buy(node);
            } else {
                break;
            }
        }
        let missing: Vec<_> = local
            .iter()
            .filter(|n| !self.ledger.has(n.name))
            .map(|n| n.name)
            .collect();
        assert!(missing.is_empty(), "locked on {planet}: {missing:?}");
    }
}

#[test]
fn campaign_research_progresses_through_both_planets_with_partial_payments() {
    let mut run = Run::default();
    run.play("serpulo", "groundZero");
    run.play("erekir", "onset");
    run.reload();
    assert!(run.ledger.paid.is_empty());
    assert_eq!(run.ledger.visible_research().len(), 367);
    assert_eq!((run.visits, run.projects), (46, 282));
    assert_eq!((run.payments, run.cost), (1027, 5_238_101));
    run.trace.push(0);
    if let Some(dir) = std::env::var_os("OXIDE_TREE_FIXTURES") {
        fs::write(Path::new(&dir).join("progression.bin"), run.trace).unwrap();
    }
}
