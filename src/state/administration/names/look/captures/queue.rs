//! Capture-dependent assertions have ordered, atomic matches. Keep
//! their choices separate from the search at the surrounding position.
//! Every frame shares the same limits as the enclosing name filter.
use super::{Pass, Register, Registers, Thread, FRONTIER, LIMIT};
use regex_automata::util::primitives::StateID;
use std::collections::HashSet;

type Step = (usize, StateID, Registers);

enum Choice {
    Visit(Step),
    Leave(Step),
}

struct Assertion {
    pass: usize,
    positive: bool,
    resume: Step,
    start: usize,
    remaining: usize,
    choices: Vec<Choice>,
    seen: HashSet<Step>,
}

impl Assertion {
    // Java 17 tries the shortest possible lookbehind first. A width
    // measured in UTF-16 can start at the second unit of a pair.
    fn previous(&mut self, text: &str, pass: &Pass) -> bool {
        if self.start == 0 || self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        if !text.is_char_boundary(self.start) {
            self.start -= 3;
        } else {
            let c = text[..self.start].chars().next_back().unwrap();
            self.start -= if pass.behind.is_some_and(|w| w.utf16) && c.len_utf16() == 2 {
                1
            } else {
                c.len_utf8()
            };
        }
        true
    }
}

pub(super) struct Queue {
    // The outer search merges paths at every byte, as before.
    pending: Vec<Vec<Thread>>,
    nested: Vec<Assertion>,
    published: Registers,
    units: Vec<u16>,
    count: usize,
    histories: usize,
    steps: usize,
    pub bytes: usize,
}

impl Queue {
    pub fn new(text: &str, passes: &[Pass]) -> Self {
        let len = text.len();
        let ordered = passes.last().unwrap().descendants != 0;
        let mut units = Vec::new();
        if passes
            .iter()
            .any(|p| p.has_registers && p.behind.is_some_and(|w| w.first_end() > 0))
        {
            // The caller already enforces the wire's u16 byte length.
            units.resize(len + 1, 0);
            let mut pos = 0;
            for (at, c) in text.char_indices() {
                units[at] = pos;
                if c.len_utf16() == 2 {
                    units[at + 3] = pos + 1;
                }
                pos += c.len_utf16() as u16;
            }
            units[len] = pos;
        }
        Self {
            units,
            pending: if ordered {
                Vec::new()
            } else {
                vec![Vec::new(); len + 1]
            },
            published: [Register::UNSET; super::GROUPS],
            nested: Vec::new(),
            count: 0,
            histories: 0,
            steps: 1 << 20,
            bytes: 8 << 20,
        }
    }

    pub fn start(&mut self, at: usize, passes: &[Pass]) -> Result<(), &'static str> {
        let outer = passes.len() - 1;
        let rule = &passes[outer];
        let id = rule.nfa.start_anchored();
        if rule.descendants == 0 {
            self.add(at, id, self.published)
        } else {
            // In Java, captures from completed assertions remain visible
            // to later branches and even later starts of the same find.
            // Finish the current start before opening another one.
            self.begin(outer, rule, true, (at, id, self.published))
        }
    }

    pub fn add(&mut self, at: usize, next: StateID, saved: Registers) -> Result<(), &'static str> {
        if self.count == FRONTIER || self.steps == 0 {
            return Err(LIMIT);
        }
        self.steps -= 1;
        self.count += 1;
        if let Some(top) = self.nested.last_mut() {
            top.choices.push(Choice::Visit((at, next, saved)));
        } else {
            self.pending[at].push((next, saved));
        }
        Ok(())
    }

    pub fn begin(
        &mut self,
        pass: usize,
        rule: &Pass,
        positive: bool,
        resume: Step,
    ) -> Result<(), &'static str> {
        if let Some(window) = rule.behind {
            if self
                .units
                .get(resume.0)
                .is_some_and(|&units| usize::from(units) < window.first_end())
            {
                return if positive {
                    Ok(())
                } else {
                    self.add(resume.0, resume.1, resume.2)
                };
            }
        }
        self.nested.push(Assertion {
            pass,
            positive,
            resume,
            start: resume.0,
            remaining: rule.behind.map_or(0, |w| w.width()),
            choices: Vec::new(),
            seen: HashSet::new(),
        });
        self.add(resume.0, rule.nfa.start_anchored(), resume.2)
    }

    // The first success commits the assertion. Later failure in the
    // caller cannot make it try an alternative capture.
    pub fn finish(&mut self, matched: Option<Registers>, pass: &Pass) -> Result<(), &'static str> {
        let check = self.nested.pop().unwrap();
        self.count -= check.choices.len();
        self.histories -= check.seen.len();
        // Committing the condition precedes the polarity test, even
        // when a negative assertion therefore fails its caller.
        if let Some(registers) = matched {
            for (index, value) in registers.into_iter().enumerate() {
                if pass.stores & (1 << index) != 0 {
                    self.published[index] = value;
                }
            }
        }
        if check.positive == matched.is_some() {
            let (at, next, prior) = check.resume;
            self.add(at, next, matched.unwrap_or(prior))?;
        }
        Ok(())
    }

    pub fn accepting(&self, at: usize, pass: &Pass) -> bool {
        pass.behind.is_none() || self.nested.last().is_some_and(|c| c.resume.0 == at)
    }
    pub fn outer(&self, passes: &[Pass]) -> bool {
        self.nested
            .last()
            .is_none_or(|c| c.pass + 1 == passes.len())
    }
    pub fn ordered(&self) -> bool {
        !self.nested.is_empty()
    }
    pub fn current<'a>(&self, passes: &'a [Pass]) -> &'a Pass {
        &passes[self.nested.last().map_or(passes.len() - 1, |c| c.pass)]
    }
    pub fn virtual_start(&self, at: usize) -> bool {
        self.nested.last().is_some_and(|c| c.start == at)
    }
    pub fn next(
        &mut self,
        outer: usize,
        passes: &[Pass],
        text: &str,
    ) -> Result<Option<Step>, &'static str> {
        while let Some(top) = self.nested.last_mut() {
            let pass = &passes[top.pass];
            if let Some(choice) = top.choices.pop() {
                self.count -= 1;
                let mut step = match choice {
                    Choice::Visit(step) => step,
                    Choice::Leave(step) => {
                        top.seen.remove(&step);
                        self.histories -= 1;
                        continue;
                    }
                };
                if pass.behind.is_some() && step.0 > top.resume.0 {
                    continue;
                }
                for (index, reg) in step.2.iter_mut().enumerate() {
                    if pass.descendants & (1 << index) != 0 {
                        *reg = self.published[index];
                    }
                }
                if !top.seen.insert(step) {
                    continue;
                }
                self.histories += 1;
                if self.histories > FRONTIER {
                    return Err(LIMIT);
                }
                if pass.descendants != 0 {
                    // Reject cycles on this path, but let a later branch
                    // revisit it. Even a failing branch can change the
                    // captures published by an inner assertion. Reuse
                    // the frontier slot this step just vacated.
                    top.choices.push(Choice::Leave(step));
                    self.count += 1;
                }
                return Ok(Some(step));
            }
            if top.previous(text, pass) {
                let (start, saved) = (top.start, top.resume.2);
                self.add(start, pass.nfa.start_anchored(), saved)?;
            } else {
                self.finish(None, pass)?;
            }
        }
        if self.pending.is_empty() {
            return Ok(None);
        }
        if let Some((id, saved)) = self.pending[outer].pop() {
            self.count -= 1;
            Ok(Some((outer, id, saved)))
        } else {
            // Expired frontiers must not retain capacity across the input.
            self.pending[outer] = Vec::new();
            Ok(None)
        }
    }
}
