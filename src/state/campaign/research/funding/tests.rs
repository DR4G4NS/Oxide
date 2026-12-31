use super::super::Stock;
use super::*;
use byteorder::{BigEndian, ReadBytesExt};
use std::{fs, io::Cursor, path::Path};

fn base(flags: u8, item: usize, quantity: i32) -> Base {
    let mut result = Base {
        has_core: flags & 1 != 0,
        waves: flags & 2 != 0,
        attack: flags & 4 != 0,
        ..Base::default()
    };
    let mut stock = Stock::default();
    stock[item] = quantity;
    result.update_storage(500, &stock);
    result
}

#[test]
fn an_empty_base_can_wrap_a_payer_to_the_first_slot_after_restart() {
    let mut ledger = Campaign::default();
    let active = "serpulo-1";
    ledger.bases.insert(active.into(), base(3, 0, 5));
    for key in ["serpulo-68", "serpulo-144", "erekir-0"] {
        ledger.bases.insert(key.into(), base(1, 0, 7));
    }
    // 55 and 144 hash to slot 63. If 55 is frozen, slot 1 (68) wins.
    for (flags, first) in [(3, 68), (1, 144)] {
        ledger.bases.insert("serpulo-55".into(), base(flags, 0, 0));
        let saved = serde_json::to_vec(&ledger).unwrap();
        let mut copy: Campaign = serde_json::from_slice(&saved).unwrap();
        let mut funding = Funding::new(&mut copy, "serpulo", active, i32::from);
        assert_eq!(funding.contribute(0, 1), 1);
        assert_eq!(copy.bases[&format!("serpulo-{first}")].amount(0), 6);
        assert_eq!(copy.bases[active].amount(0), 5);
        let mut funding = Funding::new(&mut copy, "serpulo", active, i32::from);
        assert_eq!(funding.contribute(0, 15), 15);
        assert_eq!(copy.bases[active].amount(0), 3);
        assert_eq!(copy.bases["erekir-0"].amount(0), 7);
    }
}

fn inventory(i: usize, active: usize, mode: usize) -> (u8, i32) {
    if i == active {
        return (3, 113);
    }
    if mode == 4 && i.is_multiple_of(11) {
        return (0, 0);
    }
    let flags = if mode >= 4 && i % 7 == 4 {
        3
    } else if mode >= 4 && i % 6 == 3 {
        5
    } else {
        1
    };
    let qty = if mode == 0 {
        7
    } else if (i + mode) % 5 == 2 {
        0
    } else if mode >= 5 && i % 8 == 1 {
        519
    } else {
        ((i * 73 + mode * 33) % 411) as i32
    };
    (flags, qty)
}

#[derive(Default)]
struct Cases {
    input: Vec<u8>,
    readback: Option<Cursor<Vec<u8>>>,
    cases: usize,
    balances: usize,
    entries: usize,
}

impl Cases {
    fn run(&mut self, planet: &str, item: usize, n: usize, mode: usize, request: i32) {
        let active = (n * 3 / 4 + mode) % n;
        let mut ledger = Campaign::default();
        let mut available = 0;
        self.input.push(item as u8);
        self.input.extend((n as u16).to_be_bytes());
        self.input.extend((active as u16).to_be_bytes());
        self.input.extend(request.to_be_bytes());
        let mut hashes = Vec::with_capacity(n);
        for i in 0..n {
            let (flags, qty) = inventory(i, active, mode);
            self.input.push(flags);
            self.input.extend(qty.to_be_bytes());
            if flags == 1 || i == active {
                available += qty;
            }
            ledger
                .bases
                .insert(format!("{planet}-{i}"), base(flags, item, qty));
            if let Some(out) = &mut self.readback {
                hashes.push(out.read_i32::<BigEndian>().unwrap());
            }
        }

        let label = format!("{planet} n={n} mode={mode}");
        let key = format!("{planet}-{active}");
        // Only the JVM identities are inputs. Check both the predicted
        // iteration order and the resulting debits against independent data.
        let mut funding = Funding::new(&mut ledger, planet, &key, |id| {
            hashes.get(id as usize).copied().unwrap_or(i32::from(id))
        });
        self.entries += funding.0.len();
        if let Some(out) = &mut self.readback {
            assert_eq!(
                funding.0.len(),
                out.read_u16::<BigEndian>().unwrap() as usize,
                "{label}"
            );
            for entry in &funding.0 {
                assert_eq!(
                    entry.sector,
                    out.read_u16::<BigEndian>().unwrap(),
                    "{label}"
                );
            }
        }
        let spent = funding.contribute(item, request);
        assert_eq!(spent, request.min(available), "{label}");
        let local = ledger.bases[&key].amount(item);
        assert_eq!(local, (available - spent).min(113), "{label}");
        if let Some(out) = &mut self.readback {
            assert_eq!(spent, out.read_i32::<BigEndian>().unwrap(), "{label}");
            for i in 0..n {
                assert_eq!(
                    ledger.bases[&format!("{planet}-{i}")].amount(item),
                    out.read_i32::<BigEndian>().unwrap(),
                    "{label} sector={i}"
                );
            }
        }
        self.cases += 1;
        self.balances += n;
    }
}

#[test]
fn research_funding_replays_sector_tables_and_balances_on_both_planets() {
    let mut run = Cases {
        input: 248_i32.to_be_bytes().to_vec(),
        readback: std::env::var_os("OXIDE_FUNDING_READBACK")
            .map(|dir| Cursor::new(fs::read(Path::new(&dir).join("charged.bin")).unwrap())),
        ..Cases::default()
    };
    // Include both sides of each growth threshold, full planets and
    // sparsely occupied tables with frozen, empty and overfull sectors.
    for (planet, item, limit) in [("serpulo", 0, 272), ("erekir", 16, 92)] {
        for n in [
            1, 3, 8, 23, 50, 51, 52, 63, 64, 91, 92, 101, 102, 103, 190, 203, 204, 205, 271, 272,
        ] {
            if n > limit {
                break;
            }
            for (mode, cost) in [1, 37, 178, 1107, 59, 104, 510000, 26]
                .into_iter()
                .enumerate()
            {
                run.run(planet, item, n, mode, cost);
            }
        }
    }
    assert_eq!((run.cases, run.balances, run.entries), (248, 21176, 18008));
    if let Some(out) = run.readback {
        assert_eq!(out.position(), out.get_ref().len() as u64);
    }
    if let Some(dir) = std::env::var_os("OXIDE_FUNDING_FIXTURES") {
        fs::write(Path::new(&dir).join("funding.bin"), run.input).unwrap();
    }
}
