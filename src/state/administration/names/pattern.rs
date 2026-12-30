//! Name filters search a Unicode string with ASCII case-insensitivity by
//! default. Making the whole expression byte-oriented would also change
//! the width of dots, complements and word boundaries. Adapt the parsed
//! atoms, leaving repetition, nesting and set operations to regex-syntax.
use super::case;
mod references;
mod window;
pub(super) use references::Comparison;
use regex_syntax::ast::{
    self, AssertionKind, Ast, ClassPerl, ClassPerlKind, ClassSetItem, ClassUnicode,
    ClassUnicodeKind, Flag, Flags, Span, Visitor,
};
use std::fmt::Write;

const HORIZONTAL: &str = r"\t\x20\xa0\u1680\u180e\u2000-\u200a\u202f\u205f\u3000";
const VERTICAL: &str = r"\x0a-\x0d\x85\u2028\u2029";
const LINE: &str = r"\r\n\x85\u2028\u2029";
// A trailing CRLF is one line terminator. The CRLF-aware assertion on
// the bare LF branch forbids a match between the two characters.
const END: &str = r"(?:\z|(?:\r\n|[\r\x85\u2028\u2029]|(?mR:$)\n)\z)";

/// Expand Java-only escapes before parsing. A quoted sequence consists
/// of individual literals, so a following quantifier binds to the last one.
pub(super) fn escapes(text: &str) -> String {
    let mut chars = text.chars().peekable();
    let mut out = String::with_capacity(text.len());
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '\\' && chars.next_if_eq(&'E').is_some() {
                quoted = false;
            } else {
                if c.len_utf16() == 2 {
                    out.push(c);
                } else {
                    write!(out, r"\x{{{:x}}}", c as u32).unwrap();
                }
            }
        } else if c == '\\' {
            match chars.next() {
                Some('Q') => quoted = true,
                Some('Z') => out.push_str("(?-m:$)"),
                Some('R') => out.push_str(r"(?:\r\n|[\x0a-\x0d\x85\u2028\u2029])"),
                Some('e') => out.push_str(r"\x1b"),
                Some(c @ ('h' | 'H' | 'v' | 'V')) => {
                    out.push('[');
                    if c.is_ascii_uppercase() {
                        out.push('^');
                    }
                    out.push_str(if matches!(c, 'h' | 'H') {
                        HORIZONTAL
                    } else {
                        VERTICAL
                    });
                    out.push(']');
                }
                Some(escape) => out.extend(['\\', escape]),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Clone, Copy, Default)]
struct Mode {
    fold: bool,
    unicode_case: bool,
    unicode_classes: bool,
    dot_all: bool,
    multiline: bool,
}

impl Mode {
    fn ascii(self) -> bool {
        self.fold && !self.unicode_case
    }

    fn flags(&mut self, change: &Flags) -> String {
        let update = |flag, prior| change.flag_state(flag).unwrap_or(prior);
        self.fold = update(Flag::CaseInsensitive, self.fold);
        self.dot_all = update(Flag::DotMatchesNewLine, self.dot_all);
        self.multiline = update(Flag::MultiLine, self.multiline);
        // Java's U changes predefined classes and implies u. Ungreedy
        // search order in the Rust matcher does not affect a boolean find.
        self.unicode_classes = update(Flag::SwapGreed, self.unicode_classes);
        self.unicode_case = update(Flag::Unicode, update(Flag::SwapGreed, self.unicode_case));
        let mut set = String::new();
        let mut unset = String::new();
        for (letter, value) in [
            // Java folds literals and ranges differently. Keep property
            // classes outside the engine's Unicode case expansion.
            ('i', Some(false)),
            ('s', change.flag_state(Flag::DotMatchesNewLine)),
            ('m', change.flag_state(Flag::MultiLine)),
            ('x', change.flag_state(Flag::IgnoreWhitespace)),
            ('R', change.flag_state(Flag::CRLF)),
        ] {
            match value {
                Some(true) => set.push(letter),
                Some(false) => unset.push(letter),
                None => (),
            }
        }
        if !unset.is_empty() {
            set.push('-');
            set.push_str(&unset);
        }
        set
    }

    /// Named POSIX sets use the ASCII repertoire unless U is present.
    fn property(self, name: &str) -> Option<&'static str> {
        if self.fold && matches!(name, "Lu" | "Ll" | "Lt") {
            return Some(r"\p{Lu}\p{Ll}\p{Lt}");
        }
        if self.unicode_classes {
            return None;
        }
        Some(match name {
            "Lower" | "Upper" if self.fold => "a-zA-Z",
            "Lower" => "a-z",
            "Upper" => "A-Z",
            "ASCII" => r"\x00-\x7f",
            "Alpha" => "a-zA-Z",
            "Alnum" => "0-9a-zA-Z",
            "Digit" => "0-9",
            "XDigit" => "0-9a-fA-F",
            "Blank" => r"\x20\t",
            "Cntrl" => r"\x00-\x1f\x7f",
            "Graph" => r"\x21-\x7e",
            "Print" => r"\x20-\x7e",
            "Punct" => r"\x21-\x2f\x3a-\x40\x5b-\x60\x7b-\x7e",
            "Space" => r"\x09-\x0d\x20",
            _ => return None,
        })
    }
}

/// A capture slot in the temporary expression used to compile positional
/// assertions. Indices refer to the original expression before rewriting.
#[derive(Clone, Copy)]
pub(super) enum Slot {
    Capture(u32),
    Reference(u32, Comparison),
    Ahead(bool),
    Behind {
        positive: bool,
        utf16: bool,
        maximum: Option<i32>,
    },
    Boundary(bool),
    LineStart,
    LineEnd(bool),
}

struct Rewrite<'a> {
    slots: Option<&'a mut Vec<Slot>>,
    last_pair: Option<usize>,
    source: &'a str,
    next: usize,
    first: usize,
    last: usize,
    out: String,
    mode: Mode,
    stack: Vec<Mode>,
    groups: references::Groups,
}

impl Rewrite<'_> {
    // The mask only changed the opening delimiters. Work on real group
    // spans, so parentheses in quoted text, classes or comments stay literal.
    fn assertion(&mut self, group: &ast::Group) -> bool {
        let Some(slots) = self.slots.as_mut() else {
            return false;
        };
        let start = group.span.start.offset;
        let rest = &self.source[start..];
        let (width, slot) = if rest.starts_with("(?=") || rest.starts_with("(?!") {
            (3, Slot::Ahead(rest.as_bytes()[2] == b'='))
        } else if rest.starts_with("(?<=") || rest.starts_with("(?<!") {
            (
                4,
                Slot::Behind {
                    positive: rest.as_bytes()[3] == b'=',
                    utf16: self.last_pair.is_none_or(|at| at < start),
                    maximum: window::maximum(group, self.source),
                },
            )
        } else {
            if let Some(index) = group.capture_index() {
                self.groups.record(group, index);
                slots.push(Slot::Capture(index));
            }
            return false;
        };
        slots.push(slot);
        self.out.push_str(&self.source[self.next..start]);
        self.out.push('(');
        self.next = start + width;
        true
    }

    fn replace(&mut self, span: Span, value: &str) {
        self.out
            .push_str(&self.source[self.next..span.start.offset]);
        self.out.push_str(value);
        self.next = span.end.offset;
    }

    fn apply(&mut self, flags: &Flags) {
        if !flags.items.is_empty() {
            let adjusted = self.mode.flags(flags);
            self.replace(flags.span, &adjusted);
        }
    }

    fn class(&mut self, span: Span, negated: bool, members: &str) {
        let sign = if negated { "^" } else { "" };
        self.replace(span, &format!("[{sign}{members}]"));
    }

    fn shorthand(&mut self, class: &ClassPerl) {
        if !self.mode.unicode_classes {
            let members = match class.kind {
                ClassPerlKind::Digit => "0-9",
                ClassPerlKind::Space => r"\x09-\x0d\x20",
                ClassPerlKind::Word => "0-9A-Za-z_",
            };
            self.class(class.span, class.negated, members);
        }
    }

    fn property(&mut self, class: &ClassUnicode) {
        if let ClassUnicodeKind::Named(name) = &class.kind {
            if let Some(members) = self.mode.property(name) {
                self.class(class.span, class.negated, members);
            }
        }
    }

    fn letter(&mut self, literal: &ast::Literal) {
        let c = literal.c;
        if self.mode.fold && self.mode.unicode_case {
            if let Some(members) = case::variants(c, c, true) {
                self.class(literal.span, false, &members);
            }
        } else if self.mode.ascii() && c.is_ascii_alphabetic() {
            self.class(
                literal.span,
                false,
                &format!("{}{}", c.to_ascii_lowercase(), c.to_ascii_uppercase()),
            );
        }
    }
}

impl Visitor for Rewrite<'_> {
    type Output = String;
    type Err = std::convert::Infallible;

    fn visit_pre(&mut self, expr: &Ast) -> Result<(), Self::Err> {
        match expr {
            Ast::Group(group) => {
                self.stack.push(self.mode);
                if self.assertion(group) {
                    return Ok(());
                }
                if let Some(flags) = group.flags() {
                    self.apply(flags);
                }
            }
            Ast::Flags(flags) => self.apply(&flags.flags),
            Ast::Literal(literal) => {
                let start = literal.span.start.offset;
                if start < self.next {
                    return Ok(());
                }
                if let Some(slots) = &mut self.slots {
                    if let Some((id, cmp, len)) =
                        self.groups.reference(&self.source[start..], self.mode)
                    {
                        slots.push(Slot::Reference(id, cmp));
                        // Keep a byte in the marker so the HIR builder
                        // preserves repetitions of the reference.
                        self.replace(literal.span, r"(\x00)");
                        self.next = start + len;
                        return Ok(());
                    }
                }
                self.letter(literal);
            }
            Ast::ClassPerl(class) => self.shorthand(class),
            Ast::ClassUnicode(class) => self.property(class),
            // Lookbehind has a four-byte opener. Skip the padding dot
            // used by the three-byte non-capturing group in the mask.
            Ast::Dot(span) if span.start.offset < self.next => {}
            Ast::Dot(span) if !self.mode.dot_all => self.class(**span, true, LINE),
            Ast::Assertion(a)
                if self.slots.is_some()
                    && !self.mode.unicode_classes
                    && matches!(
                        a.kind,
                        AssertionKind::WordBoundary | AssertionKind::NotWordBoundary
                    ) =>
            {
                self.slots
                    .as_mut()
                    .unwrap()
                    .push(Slot::Boundary(a.kind == AssertionKind::WordBoundary));
                self.replace(a.span, "()");
            }
            Ast::Assertion(a)
                if self.slots.is_some()
                    && matches!(a.kind, AssertionKind::StartLine | AssertionKind::EndLine) =>
            {
                let slot = if a.kind == AssertionKind::EndLine {
                    Slot::LineEnd(self.mode.multiline)
                } else if self.mode.multiline {
                    Slot::LineStart
                } else {
                    return Ok(());
                };
                self.slots.as_mut().unwrap().push(slot);
                self.replace(a.span, "()");
            }
            // CRLF-aware anchors also cover lone CR and LF. At the outer
            // edges of a find() we can consume Java's three other line
            // separators without moving any of the surrounding matches.
            Ast::Assertion(a) if a.kind == AssertionKind::EndLine => {
                let end = if !self.mode.multiline {
                    END
                } else if a.span.end.offset == self.last {
                    r"(?:(?mR:$)|[\x85\u2028\u2029])"
                } else {
                    r"(?mR:$)"
                };
                self.replace(a.span, end);
            }
            Ast::Assertion(a) if a.kind == AssertionKind::StartLine && self.mode.multiline => {
                let start = if a.span.start.offset == self.first {
                    r"(?:(?mR:^)|[\x85\u2028\u2029])"
                } else {
                    r"(?mR:^)"
                };
                self.replace(a.span, start);
            }
            _ => (),
        }
        Ok(())
    }

    fn visit_post(&mut self, expr: &Ast) -> Result<(), Self::Err> {
        if matches!(expr, Ast::Group(_)) {
            self.mode = self.stack.pop().expect("matching opening group");
        }
        Ok(())
    }

    fn visit_class_set_item_pre(&mut self, item: &ClassSetItem) -> Result<(), Self::Err> {
        match item {
            ClassSetItem::Literal(literal) => self.letter(literal),
            ClassSetItem::Perl(class) => self.shorthand(class),
            ClassSetItem::Unicode(class) => self.property(class),
            ClassSetItem::Range(range) if self.mode.fold && self.mode.unicode_case => {
                if let Some(members) = case::variants(range.start.c, range.end.c, false) {
                    self.class(range.span, false, &members);
                }
            }
            ClassSetItem::Range(range) if self.mode.ascii() => {
                // Preserve all the nonletters in a range such as [B-q].
                let mut value =
                    self.source[range.span.start.offset..range.span.end.offset].to_owned();
                for (first, last) in [('A', 'Z'), ('a', 'z')] {
                    let lo = range.start.c.max(first);
                    let hi = range.end.c.min(last);
                    if lo <= hi {
                        let other = |c: char| (c as u8 ^ 32) as char;
                        write!(value, "{}-{}", other(lo), other(hi)).unwrap();
                    }
                }
                self.replace(range.span, &value);
            }
            _ => (),
        }
        Ok(())
    }

    fn finish(mut self) -> Result<String, Self::Err> {
        self.out.push_str(&self.source[self.next..]);
        Ok(self.out)
    }
}

/// Apply flag and class semantics to a pattern with escapes already expanded.
pub(super) fn adapt(source: &str) -> Result<String, Box<ast::Error>> {
    rewrite(source, source, None)
}

pub(super) fn positioned(source: &str) -> Result<(String, Vec<Slot>), Box<ast::Error>> {
    let mask = source
        .replace("(?=", "(?:")
        .replace("(?!", "(?:")
        .replace("(?<=", "(?:.")
        .replace("(?<!", "(?:.");
    let mask = references::mask(&mask);
    let mut slots = vec![Slot::Capture(0)];
    let adjusted = rewrite(source, &mask, Some(&mut slots))?;
    Ok((adjusted, slots))
}

fn rewrite(
    source: &str,
    mask: &str,
    slots: Option<&mut Vec<Slot>>,
) -> Result<String, Box<ast::Error>> {
    let tree = ast::parse::Parser::new().parse(mask)?;
    let first = match &tree {
        Ast::Concat(seq) => seq
            .asts
            .iter()
            .find(|expr| !matches!(expr, Ast::Flags(_)))
            .map_or(0, |expr| expr.span().start.offset),
        _ => 0,
    };
    let writer = Rewrite {
        last_pair: source.rfind(|c: char| c.len_utf16() == 2),
        slots,
        first,
        last: source.trim_end_matches(')').len(),
        source,
        next: 0,
        out: String::with_capacity(source.len()),
        mode: Mode {
            fold: true,
            ..Mode::default()
        },
        stack: Vec::new(),
        groups: references::Groups::default(),
    };
    Ok(ast::visit(&tree, writer).unwrap())
}
