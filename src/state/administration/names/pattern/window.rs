//! Width of a Java 17 lookbehind before class expansion and HIR
//! simplification. Grouping matters here. In particular a repeated
//! group with alternatives can lack a maximum even when a bracketed
//! class matching the same letters has one.
use regex_syntax::ast::{Ast, Group, RepetitionKind as Kind, RepetitionRange as Range};

/// The parser mask replaces the opening delimiter with a non-capturing
/// group and one dot. Ignore that dot when measuring the body.
pub(super) fn maximum(group: &Group, source: &str) -> Option<i32> {
    let marker = group.span.start.offset + 3;
    measure(&group.ast, source, marker, 0).map(|shape| shape.end)
}

struct Shape {
    end: i32,
    fixed: bool,
}

fn measure(ast: &Ast, source: &str, marker: usize, prefix: i32) -> Option<Shape> {
    let mut shape = Shape {
        end: prefix,
        fixed: true,
    };
    match ast {
        Ast::Empty(_) | Ast::Assertion(_) | Ast::Flags(_) => (),
        Ast::Dot(dot) if dot.start.offset == marker => (),
        Ast::Group(group) => {
            let start = &source[group.span.start.offset..];
            if !["(?=", "(?!", "(?<=", "(?<!"]
                .iter()
                .any(|p| start.starts_with(p))
            {
                return measure(&group.ast, source, marker, prefix);
            }
        }
        Ast::Concat(list) => {
            for part in &list.asts {
                let item = measure(part, source, marker, shape.end)?;
                shape.end = item.end;
                shape.fixed &= item.fixed;
            }
        }
        Ast::Alternation(list) => {
            let mut longest = 0;
            for part in &list.asts {
                longest = longest.max(measure(part, source, marker, 0)?.end);
            }
            shape.end = prefix.wrapping_add(longest);
            shape.fixed = false;
        }
        Ast::Repetition(repeat) => {
            let (min, max) = match repeat.op.kind {
                Kind::ZeroOrOne => (0, 1),
                Kind::ZeroOrMore => (0, i32::MAX),
                Kind::OneOrMore => (1, i32::MAX),
                Kind::Range(Range::AtLeast(n)) => (i32::try_from(n).ok()?, i32::MAX),
                Kind::Range(Range::Exactly(n)) => (i32::try_from(n).ok()?, i32::try_from(n).ok()?),
                Kind::Range(Range::Bounded(n, m)) => {
                    (i32::try_from(n).ok()?, i32::try_from(m).ok()?)
                }
            };
            shape.fixed = min == max;
            if (min, max) == (0, 1) {
                shape.end = measure(&repeat.ast, source, marker, prefix)?
                    .end
                    .max(prefix);
            } else if repeat.greedy && max == i32::MAX && !matches!(*repeat.ast, Ast::Group(_)) {
                // A greedy run of single characters adds its length with
                // signed wraparound. A repeated group or lazy run instead
                // needs a determinate body and a nondecreasing bound.
                shape.end = prefix.wrapping_add(max);
            } else {
                let unit = measure(&repeat.ast, source, marker, 0)?;
                shape.end = prefix.wrapping_add(unit.end.wrapping_mul(max));
                if !unit.fixed || shape.end < prefix {
                    return None;
                }
            }
        }
        _ => shape.end = prefix.wrapping_add(1),
    }
    Some(shape)
}
