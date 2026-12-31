//! Case-insensitive identifiers used by the console and multiplayer UI.
//! Content names, UUIDs and case-sensitive substrings have their own rules.

fn key(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    // Use the Unicode 13 repertoire of the server JVM (Java 17). Newer
    // Rust tables introduce case pairs that would change the identity of
    // existing players after a compiler upgrade, including Latin letters
    // whose lowercase counterpart was already present in Unicode 13.
    if matches!(
        c as u32,
        0x1c89 | 0x2c2f | 0xa7c0 | 0xa7cb..=0xa7ce | 0xa7d0..=0xa7dd
            | 0xa7e2 | 0xab6c..=0xab6d | 0x10570..=0x10595 | 0x10d50..=0x10d65
            | 0x16ea0..=0x16eb8 | 0x1df40..=0x1df7e
    ) {
        return c;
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

#[test]
fn player_name_case_pairs_cover_the_java_17_repertoire() {
    let mut data = Vec::new();
    for c in (0..=0x10ffff).filter_map(char::from_u32) {
        let folded = key(c);
        if folded != c {
            assert_eq!(key(folded), folded);
            assert_eq!(c.len_utf16(), folded.len_utf16());
            data.extend((c as u32).to_be_bytes());
            data.extend((folded as u32).to_be_bytes());
        }
    }
    assert_eq!(data.len(), 1_416 * 8);
    if let Some(dir) = std::env::var_os("OXIDE_JOIN_POLICY_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("case-pairs.bin"), data).unwrap();
    }
}
