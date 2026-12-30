//! Case-insensitive identifiers used by the console and multiplayer UI.
//! Content names, UUIDs and case-sensitive substrings have their own rules.

fn key(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    // equalsIgnoreCase compares simple uppercase forms, then their simple
    // lowercase forms. Expansions such as sharp S to two letters have no
    // place in the comparison. Dotted capital I has a single-letter mapping.
    let mut upper = c.to_uppercase();
    let initial = upper.next().unwrap_or(c);
    let simple = if upper.next().is_none() { initial } else { c };
    simple.to_lowercase().next().unwrap_or(simple)
}

pub(crate) fn case_key(text: &str) -> String {
    text.chars().map(key).collect()
}

pub(crate) fn same_name(left: &str, right: &str) -> bool {
    left.chars().map(key).eq(right.chars().map(key))
}
