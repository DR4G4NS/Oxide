//! The outer NFA can consume a prior capture. Merge equal paths at
//! each byte position, including the last complete match of each group.
//! A reference jumps directly to a later input boundary. No path recurses.
use super::{pattern::Comparison, Condition, Pass, Positions};
use crate::state::administration::names::case;
use regex_automata::{nfa::thompson::State, util::primitives::StateID};
use std::collections::HashSet;

pub(super) const GROUPS: usize = 4;
const FRONTIER: usize = 16_384;
const LIMIT: &str = "Name filter search limit reached.";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Register {
    opening: u16,
    start: u16,
    end: u16,
}

impl Register {
    // A group that never participated differs from the empty string.
    const UNSET: Self = Self {
        opening: 0,
        start: 1,
        end: 0,
    };

    fn compare(self, text: &str, at: usize, cmp: Comparison) -> Option<usize> {
        let expected = text.get(self.start as usize..self.end as usize)?;
        if let Comparison::Unicode = cmp {
            let mut rest = text.get(at..)?.chars();
            for c in expected.chars() {
                if !case::equal(c, rest.next()?) {
                    return None;
                }
            }
            return Some(text.len() - rest.as_str().len());
        }
        let end = at + expected.len();
        let actual = text.get(at..end)?;
        match cmp {
            Comparison::Exact => actual == expected,
            Comparison::Ascii => actual.eq_ignore_ascii_case(expected),
            Comparison::Unicode => unreachable!(),
        }
        .then_some(end)
    }
}

type Registers = [Register; GROUPS];
type Thread = (StateID, Registers);

struct Queue {
    pending: Vec<Vec<Thread>>,
    count: usize,
    steps: usize,
    bytes: usize,
}

impl Queue {
    fn add(&mut self, at: usize, next: StateID, saved: Registers) -> Result<(), &'static str> {
        if self.count == FRONTIER || self.steps == 0 {
            return Err(LIMIT);
        }
        self.steps -= 1;
        self.count += 1;
        self.pending[at].push((next, saved));
        Ok(())
    }
}

pub(super) fn search(pass: &Pass, text: &str, rows: &[Positions]) -> Result<bool, &'static str> {
    // Modified UTF-8 on the wire has an unsigned 16-bit length. The
    // current profile also trims raw names to 256 UTF-16 units.
    if text.len() > u16::MAX as usize {
        return Err(LIMIT);
    }
    let nfa = &pass.nfa;
    let mut queue = Queue {
        pending: vec![Vec::new(); text.len() + 1],
        count: 0,
        steps: 1 << 20,
        bytes: 8 << 20,
    };
    let mut seen = HashSet::new();
    for at in 0..=text.len() {
        seen.clear();
        let boundary = text.is_char_boundary(at);
        if boundary {
            queue.add(at, nfa.start_anchored(), [Register::UNSET; GROUPS])?;
        }
        let byte = text.as_bytes().get(at).copied();
        while let Some((id, mut saved)) = queue.pending[at].pop() {
            queue.count -= 1;
            if !seen.insert((id, saved)) {
                continue;
            }
            if seen.len() > FRONTIER {
                return Err(LIMIT);
            }
            match nfa.state(id) {
                State::Match { .. } if boundary => return Ok(true),
                State::Match { .. } | State::Fail => (),
                State::ByteRange { trans } => {
                    if byte.is_some_and(|b| trans.matches_byte(b)) {
                        queue.add(at + 1, trans.next, saved)?;
                    }
                }
                State::Sparse(map) => {
                    if let Some(next) = byte.and_then(|b| map.matches_byte(b)) {
                        queue.add(at + 1, next, saved)?;
                    }
                }
                State::Dense(map) => {
                    if let Some(next) = byte.and_then(|b| map.matches_byte(b)) {
                        queue.add(at + 1, next, saved)?;
                    }
                }
                State::BinaryUnion { alt1, alt2 } => {
                    queue.add(at, *alt1, saved)?;
                    queue.add(at, *alt2, saved)?;
                }
                State::Union { alternates } => {
                    for &next in alternates.iter() {
                        queue.add(at, next, saved)?;
                    }
                }
                State::Look { look, next } => {
                    if nfa.look_matcher().matches(*look, text.as_bytes(), at) {
                        queue.add(at, *next, saved)?;
                    }
                }
                State::Capture {
                    group_index,
                    slot,
                    next,
                    ..
                } => {
                    let group = group_index.as_usize();
                    if !boundary {
                        continue;
                    }
                    if group == 0 {
                        queue.add(at, *next, saved)?;
                        continue;
                    }
                    let opening = slot.as_usize().is_multiple_of(2);
                    let mut dest = at;
                    let mut next = *next;
                    match pass.conditions[group - 1] {
                        Condition::Store(reg) => {
                            let s = &mut saved[reg];
                            if opening {
                                s.opening = at as u16;
                            } else {
                                s.start = s.opening;
                                s.end = at as u16;
                            }
                        }
                        Condition::Recall(reg, cmp) if opening => {
                            let value = saved[reg];
                            let bytes = value.end.saturating_sub(value.start) as usize;
                            queue.bytes = queue.bytes.checked_sub(bytes).ok_or(LIMIT)?;
                            let Some(end) = value.compare(text, at, cmp) else {
                                continue;
                            };
                            // Consume the saved text in place of the
                            // marker byte retained through HIR expansion.
                            let State::ByteRange { trans } = nfa.state(next) else {
                                return Err("Invalid name reference marker.");
                            };
                            next = trans.next;
                            dest = end;
                        }
                        Condition::Recall(..) => (),
                        ref assertion => {
                            if opening && !assertion.holds(text, at, rows) {
                                continue;
                            }
                        }
                    }
                    queue.add(dest, next, saved)?;
                }
            }
        }
        // Expired frontiers must not retain capacity across the input.
        queue.pending[at] = Vec::new();
    }
    Ok(false)
}
