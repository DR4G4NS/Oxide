//! Java name bans only ask whether a match exists. Evaluate independent assertions
//! once for every character boundary, from the innermost groups out. A
//! forward pass finds all valid ends for a lookbehind. The reverse pass
//! finds all valid starts for a lookahead, including overlapping matches.
mod captures;

use super::{
    pattern::{self, Slot},
    Matcher, FILTER_SIZE_LIMIT,
};
use regex_automata::nfa::thompson::{State, NFA};
use regex_syntax::hir::{Capture, Hir, HirKind};

// Java 17's default word boundary differs from \w. A nonspacing mark
// extends a run of letters or decimal digits, but not a lone underscore.
static WORDS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?:[[\p{L}\p{Nd}]&&[\x00-\x{ffff}]]\p{Mn}*|[\p{L}\p{Nd}_])+")
        .expect("word boundary classes")
});

pub(super) struct Filter {
    passes: Vec<Pass>,
    words: Option<&'static regex::Regex>,
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Forward,
    Reverse,
    Behind(Window),
}

#[derive(Clone, Copy, PartialEq)]
struct Window {
    utf16: bool,
    maximum: i32,
}

impl Window {
    fn width(self) -> usize {
        usize::try_from(self.maximum).unwrap_or(usize::MAX)
    }

    // When Java's signed window wraps below zero, subtracting it
    // from an end offset can put the lower bound past that offset.
    // Only positions at or above this UTF-16 length wrap back into range.
    fn first_end(self) -> usize {
        if self.utf16 && self.maximum < 0 {
            (self.maximum & i32::MAX) as usize
        } else {
            0
        }
    }
}

struct Pass {
    nfa: NFA,
    reverse: bool,
    conditions: Vec<Condition>,
    has_registers: bool,
    // The referenced groups owned by this pass and by nested assertions.
    stores: u8,
    descendants: u8,
    behind: Option<Window>,
}

enum Condition {
    At { pass: usize, positive: bool },
    // An assertion that reads or writes referenced captures must
    // execute with the registers of the current search path.
    Probe { pass: usize, positive: bool },
    Start,
    End(bool),
    Store(usize),
    Recall(usize, pattern::Comparison),
}

pub(super) fn compile(source: &str) -> Result<Matcher, String> {
    let (adjusted, slots) = pattern::positioned(source).map_err(|e| e.to_string())?;
    let expr = regex_syntax::parse(&adjusted).map_err(|e| e.to_string())?;
    let words = slots.iter().any(|s| matches!(s, Slot::Boundary(_)));
    // Unreferenced captures cost no registers and remain on the
    // ordinary positional search path.
    let mut registers = vec![];
    for slot in &slots {
        if let Slot::Reference(group, _) = *slot {
            if group == 0 {
                return Err("unknown name in a backreference".into());
            }
            if !registers.contains(&group) {
                if registers.len() == captures::GROUPS {
                    return Err("too many referenced groups in name filter".into());
                }
                registers.push(group);
            }
        }
    }
    let mut plan = Plan {
        words,
        registers,
        passes: vec![],
        slots,
        remaining: FILTER_SIZE_LIMIT,
    };
    plan.compile(expr, Direction::Forward)?;
    Ok(Matcher::Positions(Filter {
        passes: plan.passes,
        words: words.then(|| std::sync::LazyLock::force(&WORDS)),
    }))
}

struct Plan {
    words: bool,
    passes: Vec<Pass>,
    slots: Vec<Slot>,
    registers: Vec<u32>,
    remaining: usize,
}

impl Plan {
    fn assertion(
        &mut self,
        expr: Hir,
        dir: Direction,
        positive: bool,
    ) -> Result<Condition, String> {
        let row = self.compile(expr, dir)?;
        let index = row - usize::from(self.words);
        Ok(if self.passes[index].has_registers {
            Condition::Probe {
                pass: index,
                positive,
            }
        } else {
            Condition::At {
                pass: row,
                positive,
            }
        })
    }

    fn depends(&self, expr: &Hir) -> bool {
        if let HirKind::Capture(cap) = expr.kind() {
            match self.slots[cap.index as usize] {
                Slot::Reference(..) => return true,
                Slot::Capture(n) if self.registers.contains(&n) => return true,
                _ => {}
            }
        }
        expr.kind().subs().iter().any(|child| self.depends(child))
    }

    fn compile(&mut self, expr: Hir, dir: Direction) -> Result<usize, String> {
        let mut conditions = vec![];
        // An assertion that shares a capture with another pass has to
        // run in pattern order. Independent lookaheads still use the
        // single reverse scan for every input position.
        let dynamic = !self.registers.is_empty() && self.depends(&expr);
        let scan = if dynamic && dir == Direction::Reverse {
            Direction::Forward
        } else {
            dir
        };
        let expr = self.prepare(expr, scan, &mut conditions)?;
        let has_registers = conditions.iter().any(|test| {
            matches!(
                test,
                Condition::Store(_) | Condition::Recall(..) | Condition::Probe { .. }
            )
        });
        let mut stores = 0;
        let mut descendants = 0;
        for condition in &conditions {
            match *condition {
                Condition::Store(reg) => stores |= 1 << reg,
                Condition::Probe { pass, .. } => {
                    let child = &self.passes[pass];
                    descendants |= child.stores | child.descendants;
                }
                _ => (),
            }
        }
        let behind = match dir {
            Direction::Behind(window) => Some(window),
            _ => None,
        };
        if behind.is_some()
            && conditions
                .iter()
                .any(|c| matches!(c, Condition::Recall(..)))
        {
            return Err("backreference has no maximum length in lookbehind".into());
        }
        let nfa = NFA::compiler()
            .configure(NFA::config().nfa_size_limit(Some(self.remaining)))
            .build_from_hir(&expr)
            .map_err(|e| e.to_string())?;
        let index = self.passes.len() + usize::from(self.words);
        // One bit per input byte per inner pass. A modified-UTF name
        // fits in a u16 byte length, so these tables use at most 1 MiB.
        if index > 128 {
            return Err("too many name filter assertions".into());
        }
        self.remaining = self
            .remaining
            .checked_sub(nfa.memory_usage() + conditions.len() * size_of::<Condition>())
            .ok_or("name filter conditions are too large")?;
        self.passes.push(Pass {
            nfa,
            has_registers,
            stores,
            descendants,
            behind,
            reverse: scan == Direction::Reverse,
            conditions,
        });
        Ok(index)
    }

    // NFA capture indices point to assertions and register actions.
    // Retain a group's body only when a later transition can read it.
    fn prepare(
        &mut self,
        expr: Hir,
        dir: Direction,
        tests: &mut Vec<Condition>,
    ) -> Result<Hir, String> {
        Ok(match expr.into_kind() {
            HirKind::Empty => Hir::empty(),
            HirKind::Literal(text) if dir == Direction::Reverse => {
                let text = std::str::from_utf8(&text.0).map_err(|e| e.to_string())?;
                Hir::literal(text.chars().rev().collect::<String>().into_bytes())
            }
            HirKind::Literal(text) => Hir::literal(text.0),
            HirKind::Class(class) if matches!(dir, Direction::Behind(w) if w.utf16) => {
                surrogate_class(class)
            }
            HirKind::Class(class) => Hir::class(class),
            HirKind::Look(look) => Hir::look(look),
            HirKind::Capture(cap) => {
                let test = match self.slots[cap.index as usize] {
                    Slot::Capture(group) => {
                        let Some(reg) = self.registers.iter().position(|&key| key == group) else {
                            return self.prepare(*cap.sub, dir, tests);
                        };
                        tests.push(Condition::Store(reg));
                        return Ok(Hir::capture(Capture {
                            index: tests.len() as u32,
                            name: None,
                            sub: Box::new(self.prepare(*cap.sub, dir, tests)?),
                        }));
                    }
                    Slot::Reference(group, cmp) => {
                        let reg = self.registers.iter().position(|&key| key == group).unwrap();
                        Condition::Recall(reg, cmp)
                    }
                    Slot::Ahead(positive) => {
                        self.assertion(*cap.sub, Direction::Reverse, positive)?
                    }
                    Slot::Behind {
                        positive,
                        utf16,
                        maximum,
                    } => {
                        let maximum = maximum.ok_or("lookbehind has no definite maximum length")?;
                        self.assertion(
                            *cap.sub,
                            Direction::Behind(Window { utf16, maximum }),
                            positive,
                        )?
                    }
                    Slot::Boundary(positive) => Condition::At { pass: 0, positive },
                    Slot::LineStart => Condition::Start,
                    Slot::LineEnd(multi) => Condition::End(multi),
                };
                let sub = if matches!(test, Condition::Recall(..)) {
                    Box::new(Hir::literal([0]))
                } else {
                    Box::new(Hir::empty())
                };
                tests.push(test);
                Hir::capture(Capture {
                    index: tests.len() as u32,
                    name: None,
                    sub,
                })
            }
            HirKind::Repetition(mut rep) => {
                rep.sub = Box::new(self.prepare(*rep.sub, dir, tests)?);
                Hir::repetition(rep)
            }
            HirKind::Concat(mut parts) => {
                if dir == Direction::Reverse {
                    parts.reverse();
                }
                Hir::concat(
                    parts
                        .into_iter()
                        .map(|part| self.prepare(part, dir, tests))
                        .collect::<Result<_, _>>()?,
                )
            }
            HirKind::Alternation(parts) => Hir::alternation(
                parts
                    .into_iter()
                    .map(|part| self.prepare(part, dir, tests))
                    .collect::<Result<_, _>>()?,
            ),
        })
    }
}

// Java 17 counts the maximum length of a lookbehind in UTF-16 units
// unless a supplementary literal occurs in the remaining pattern. A
// match may then start at the low half of a pair, even for a single dot.
// 0xff is impossible in UTF-8. Only virtual starts can consume it.
const LOW: u8 = 0xff;

fn surrogate_class(class: regex_syntax::hir::Class) -> Hir {
    let includes_gap = match &class {
        regex_syntax::hir::Class::Unicode(set) => set
            .iter()
            .any(|r| r.start() <= '\u{d7ff}' && r.end() >= '\u{e000}'),
        _ => false,
    };
    let normal = Hir::class(class);
    if includes_gap {
        Hir::alternation(vec![normal, Hir::literal([LOW])])
    } else {
        normal
    }
}

struct Positions(Vec<u64>);
impl Positions {
    fn insert(&mut self, at: usize) {
        self.0[at / 64] |= 1 << (at % 64);
    }
}

impl Condition {
    fn holds(&self, text: &str, at: usize, rows: &[Positions]) -> bool {
        match *self {
            Self::Store(_) | Self::Recall(..) | Self::Probe { .. } => {
                unreachable!("capture pass required")
            }
            Self::At { pass, positive } => {
                let found = rows[pass].0[at / 64] & (1 << (at % 64)) != 0;
                found == positive
            }
            Self::Start | Self::End(_) => {
                let left = text[..at].chars().next_back();
                let right = text[at..].chars().next();
                if left == Some('\r') && right == Some('\n') {
                    return false;
                }
                let newline = |c| matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
                if let Self::End(multi) = *self {
                    right.is_none_or(|c| {
                        newline(c)
                            && (multi || at + c.len_utf8() == text.len() || &text[at..] == "\r\n")
                    })
                } else {
                    right.is_some() && left.is_none_or(newline)
                }
            }
        }
    }
}

impl Filter {
    pub(super) fn is_match(&self, text: &str) -> Result<bool, &'static str> {
        let reversed: String = if self.passes.iter().any(|p| p.reverse) {
            text.chars().rev().collect()
        } else {
            String::new()
        };
        let mut rows = Vec::new();
        if let Some(words) = self.words {
            let mut boundaries = Positions(vec![0; 1 + text.len() / 64]);
            for word in words.find_iter(text) {
                boundaries.insert(word.start());
                boundaries.insert(word.end());
            }
            rows.push(boundaries);
        }
        for (index, pass) in self.passes.iter().enumerate() {
            if pass.has_registers {
                if index + 1 == self.passes.len() {
                    return captures::search(&self.passes, text, &rows);
                }
                // Preserve row indices of independent nested assertions.
                rows.push(Positions(Vec::new()));
                continue;
            }
            let mut marks = Positions(vec![0; 1 + text.len() / 64]);
            let scan = if pass.reverse { &reversed } else { text };
            if pass.run(
                scan,
                text,
                &rows,
                &mut marks,
                index + 1 == self.passes.len(),
            ) {
                return Ok(true);
            }
            rows.push(marks);
        }
        Ok(false)
    }
}

impl Pass {
    // Advance every possible start together. At a given offset the
    // continuation of a state is independent of the path that reached
    // it, including inside a repeated group with an empty alternative.
    fn run(
        &self,
        scan: &str,
        text: &str,
        rows: &[Positions],
        marks: &mut Positions,
        outer: bool,
    ) -> bool {
        let mut seen = vec![usize::MAX; self.nfa.states().len()];
        let mut pending = Vec::new();
        let mut next = Vec::new();
        let window = self.behind.filter(|w| w.utf16);
        let first_end = window.map_or(0, Window::first_end);
        let mut pair_end = 0;
        let mut units = 0;
        for pos in 0..=scan.len() {
            let at = if self.reverse { text.len() - pos } else { pos };
            let boundary = scan.is_char_boundary(pos);
            let input = scan.as_bytes().get(pos).copied();
            if boundary {
                if window.is_some() {
                    if pos != 0 {
                        units += 1 + usize::from(pos == pair_end);
                    }
                    if input.is_some_and(|b| b >= 0xf0) {
                        pair_end = pos + 4;
                    }
                }
                pending.push((self.nfa.start_anchored(), units));
            } else if pos + 1 == pair_end {
                pending.push((self.nfa.start_anchored(), units + 1));
            }
            while let Some((id, start)) = pending.pop() {
                if window.is_some_and(|w| units.saturating_sub(start) > w.width()) {
                    continue;
                }
                let half = start > units;
                let byte = if half { Some(LOW) } else { input };
                let last = &mut seen[id.as_usize()];
                if *last == pos {
                    continue;
                }
                *last = pos;
                match self.nfa.state(id) {
                    State::Match { .. } => {
                        if !boundary || units < first_end {
                            continue;
                        }
                        if outer {
                            return true;
                        }
                        marks.insert(at);
                    }
                    State::Fail => {}
                    State::ByteRange { trans } => {
                        if byte.is_some_and(|b| trans.matches_byte(b)) {
                            next.push((trans.next, start));
                        }
                    }
                    State::Sparse(map) => {
                        next.extend(byte.and_then(|b| map.matches_byte(b)).map(|id| (id, start)))
                    }
                    State::Dense(map) => {
                        next.extend(byte.and_then(|b| map.matches_byte(b)).map(|id| (id, start)))
                    }
                    State::BinaryUnion { alt1, alt2 } => {
                        pending.extend([(*alt1, start), (*alt2, start)])
                    }
                    State::Union { alternates } => {
                        pending.extend(alternates.iter().map(|&id| (id, start)))
                    }
                    State::Look { look, next } => {
                        // Even for reverse passes, ^, \b and friends
                        // inspect the full input in its original order.
                        if !half && self.nfa.look_matcher().matches(*look, text.as_bytes(), at) {
                            pending.push((*next, start));
                        }
                    }
                    State::Capture {
                        group_index, next, ..
                    } => {
                        let group = group_index.as_usize();
                        if group == 0 || !half && self.conditions[group - 1].holds(text, at, rows) {
                            pending.push((*next, start));
                        }
                    }
                }
            }
            // The most recent start reaches each state first. An older
            // one can only expire sooner within the lookbehind window.
            if window.is_some() {
                next.reverse();
            }
            std::mem::swap(&mut pending, &mut next);
        }
        false
    }
}
