//! The outer NFA can consume a prior capture. Merge equal paths at
//! each byte position, including the last complete match of each group.
//! A reference jumps directly to a later input boundary. No path recurses.
mod queue;

use super::{pattern::Comparison, Condition, Pass, Positions};
use crate::state::administration::names::case;
use queue::Queue;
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

    // Java 17 reads one code point per UTF-16 unit for a folded
    // reference, yet advances only by the captured width. Check any
    // additional characters it can inspect without reading past EOF.
    fn extra_matches(
        self,
        text: &str,
        end: usize,
        cmp: Comparison,
        budget: &mut usize,
    ) -> Result<bool, &'static str> {
        if matches!(cmp, Comparison::Exact) {
            return Ok(true);
        }
        let span = &text[self.start as usize..self.end as usize];
        let extra = span.bytes().filter(|&b| b >= 0xf0).count();
        let after = text[self.end as usize..].chars();
        for (a, b) in after.zip(text[end..].chars()).take(extra) {
            *budget = budget.checked_sub(a.len_utf8()).ok_or(LIMIT)?;
            let same = match cmp {
                Comparison::Unicode => case::equal(a, b),
                Comparison::Ascii => a.eq_ignore_ascii_case(&b),
                Comparison::Exact => unreachable!(),
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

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

pub(super) fn search(
    passes: &[Pass],
    text: &str,
    rows: &[Positions],
) -> Result<bool, &'static str> {
    // Modified UTF-8 on the wire has an unsigned 16-bit length. The
    // current profile also trims raw names to 256 UTF-16 units.
    if text.len() > u16::MAX as usize {
        return Err(LIMIT);
    }
    let mut queue = Queue::new(text.len(), passes.last().unwrap().descendants != 0);
    let mut seen = HashSet::new();
    for outer in 0..=text.len() {
        seen.clear();
        if text.is_char_boundary(outer) {
            queue.start(outer, passes)?;
        }
        while let Some((at, id, mut saved)) = queue.next(outer, passes, text)? {
            if !queue.ordered() {
                if !seen.insert((id, saved)) {
                    continue;
                }
                if seen.len() > FRONTIER {
                    return Err(LIMIT);
                }
            }
            let pass = queue.current(passes);
            let nfa = &pass.nfa;
            let boundary = text.is_char_boundary(at);
            let low = !boundary && queue.virtual_start(at);
            let byte = if low {
                Some(super::LOW)
            } else {
                text.as_bytes().get(at).copied()
            };
            match nfa.state(id) {
                State::Match { .. } if boundary && queue.accepting(at, pass) => {
                    if queue.outer(passes) {
                        return Ok(true);
                    }
                    queue.finish(Some(saved), pass)?;
                }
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
                    // The assertion stack must pop the first alternative first.
                    queue.add(at, *alt2, saved)?;
                    queue.add(at, *alt1, saved)?;
                }
                State::Union { alternates } => {
                    for &next in alternates.iter().rev() {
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
                    if !boundary && !low {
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
                            if !value.extra_matches(text, end, cmp, &mut queue.bytes)? {
                                continue;
                            }
                            // Consume the saved text in place of the
                            // marker byte retained through HIR expansion.
                            let State::ByteRange { trans } = nfa.state(next) else {
                                return Err("Invalid name reference marker.");
                            };
                            next = trans.next;
                            dest = end;
                        }
                        Condition::Recall(..) => (),
                        Condition::Probe { pass, positive } if opening => {
                            queue.begin(pass, &passes[pass], positive, (at, next, saved))?;
                            continue;
                        }
                        Condition::Probe { .. } => (),
                        ref assertion => {
                            if opening && (low || !assertion.holds(text, at, rows)) {
                                continue;
                            }
                        }
                    }
                    queue.add(dest, next, saved)?;
                }
            }
        }
    }
    Ok(false)
}
