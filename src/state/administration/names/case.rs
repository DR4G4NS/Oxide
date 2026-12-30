//! Pattern's Unicode case option uses one code point at a time. The
//! uppercase and lowercase forms of a candidate can land in different
//! ranges. In particular, [a-z] includes the Kelvin sign but [A-Z] does
//! not. The ASCII property itself always has exactly 128 members.
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use std::fmt::Write;

fn upper(c: char) -> char {
    let mut mapped = c.to_uppercase();
    let first = mapped.next().unwrap();
    if mapped.next().is_none() {
        first
    } else {
        c
    }
}

fn lower(c: char) -> char {
    // The simple lowercase mapping of dotted I is one scalar.
    c.to_lowercase().next().unwrap()
}

pub(super) fn equal(left: char, right: char) -> bool {
    left == right || lower(upper(left)) == lower(upper(right))
}

pub(super) fn variants(start: char, end: char, literal: bool) -> Option<String> {
    let mut set = ClassUnicode::new([ClassUnicodeRange::new(start, end)]);
    let source = set.clone();
    set.case_fold_simple();
    // Unicode simple folding places the Turkic I variants in separate
    // classes, while a Java Unicode literal accepts all four.
    if ['i', 'I', 'İ', 'ı']
        .iter()
        .any(|c| (start..=end).contains(c))
    {
        for c in ['i', 'I', 'İ', 'ı'] {
            set.push(ClassUnicodeRange::new(c, c));
        }
    }
    set.difference(&source);
    let mut extra = String::new();
    for range in set.iter() {
        for c in range.start()..=range.end() {
            let up = upper(c);
            let lo = lower(up);
            let matches = if literal {
                let base = upper(start);
                lower(base) != base && lower(base) == lo
            } else {
                (start..=end).contains(&up) || (start..=end).contains(&lo)
            };
            if matches {
                write!(extra, r"\x{{{:x}}}", c as u32).unwrap();
            }
        }
    }
    if extra.is_empty() {
        return None;
    }
    write!(extra, r"\x{{{:x}}}", start as u32).unwrap();
    if start != end {
        write!(extra, r"-\x{{{:x}}}", end as u32).unwrap();
    }
    Some(extra)
}
