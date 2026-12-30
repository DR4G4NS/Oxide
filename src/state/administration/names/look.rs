//! Decompose position-independent Java assertions at installation time.
//! An interior assertion needs both sides to agree on a position. Reject
//! those expressions instead of searching every substring during admission.

use super::{pattern, Matcher, FILTER_SIZE_LIMIT};
use regex::RegexSetBuilder;
use regex_syntax::ast::{self, AssertionKind, Ast, Flag};

pub(super) fn compile(source: &str) -> Result<Matcher, String> {
    // The ordinary parser rejected a lookaround. Give each opening delimiter
    // the same byte width as before, so we can locate real top-level groups
    // in the original text, without interpreting literals or nested groups.
    let masked = source
        .replace("(?=", "(?:")
        .replace("(?!", "(?:")
        .replace("(?<=", "(?:x")
        .replace("(?<!", "(?:x");
    let tree = ast::parse::Parser::new()
        .parse(&masked)
        .map_err(|e| e.to_string())?;
    let mut items = match &tree {
        Ast::Concat(seq) => seq.asts.as_slice(),
        one => std::slice::from_ref(one),
    };
    let mut multiline = false;
    while let [Ast::Flags(flags), rest @ ..] = items {
        multiline = flags.flags.flag_state(Flag::MultiLine).unwrap_or(multiline);
        items = rest;
    }

    let mut body = source.to_owned();
    consume(&mut body, items.last(), "(?=");
    consume(&mut body, items.first(), "(?<=");
    if let [Ast::Assertion(anchor), rest @ ..] = items {
        if anchor.kind == AssertionKind::StartText
            || (anchor.kind == AssertionKind::StartLine && !multiline)
        {
            let first = rest
                .iter()
                .position(|e| !matches!(e, Ast::Flags(_)))
                .unwrap_or(rest.len());
            if let Some(matcher) = anchored(&body, &rest[first..])? {
                return Ok(matcher);
            }
        }
    }

    let adjusted = pattern::adapt(&body).map_err(|e| e.to_string())?;
    Matcher::search(&adjusted)
}

/// At the beginning of the input all conditions have the same origin.
/// Match them together under the same memory budget as one expression.
fn anchored(source: &str, mut items: &[Ast]) -> Result<Option<Matcher>, String> {
    let Some(head) = items.first() else {
        return Ok(None);
    };
    let prefix = &source[..head.span().start.offset];
    let mut clauses = Vec::new();
    let mut required = Vec::new();
    let mut after = prefix.len();
    let mut size = 0;
    while let [Ast::Group(group), rest @ ..] = items {
        let part = &source[group.span.start.offset..group.span.end.offset];
        let want = match part.get(..3) {
            Some("(?=") => true,
            Some("(?!") => false,
            _ => break,
        };
        let pattern = format!("{prefix}(?:{}", &part[3..]);
        let adjusted = pattern::adapt(&pattern).map_err(|e| e.to_string())?;
        size += adjusted.len();
        if size > FILTER_SIZE_LIMIT {
            return Err("name filter conditions are too large".into());
        }
        clauses.push(adjusted);
        required.push(want);
        after = group.span.end.offset;
        items = rest;
    }
    if clauses.is_empty() {
        return Ok(None);
    }

    let rest = format!("{prefix}{}", &source[after..]);
    clauses.push(pattern::adapt(&rest).map_err(|e| e.to_string())?);
    required.push(true);
    let tests = RegexSetBuilder::new(&clauses)
        .size_limit(FILTER_SIZE_LIMIT)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(Some(Matcher::Conditions { tests, required }))
}

/// Administration asks only whether find() succeeds. A single positive
/// lookbehind at the left edge or lookahead at the right can therefore
/// consume its match. Keep groups intact for alternation and scoped flags.
fn consume(expr: &mut String, edge: Option<&Ast>, opening: &str) {
    if let Some(Ast::Group(group)) = edge {
        let start = group.span.start.offset;
        if expr[start..].starts_with(opening) {
            expr.replace_range(start..start + opening.len(), "(?:");
        }
    }
}
