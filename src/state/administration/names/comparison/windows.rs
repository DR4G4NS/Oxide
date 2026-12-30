use super::*;

const GROUPS: &[&str] = &[
    "[ab]",
    ".",
    "a",
    "a?",
    "a+",
    "a*",
    "a*?",
    "[ab]{1,3}",
    "[ab]{0,2}?",
    "aa|a",
    "a|aa",
    "ab|a|b",
    "a|",
    "(?:a|aa)+",
    "b*a",
    "a*b*",
    "[^a]",
    "[a-z]+",
    "a.*?b",
    "a.*b",
];

const CONTEXTS: &[&str] = &[
    r"X\1",
    r"^X\1$",
    r"aXb\1",
    r"X\1b",
    r"X.\1$",
    r".*X\1$",
    r"(?:(?:X)a|\1)b",
    r"^(?:Xb|\1)$",
    r"X(?=\1)\1",
    r"(?=X)\1",
    r"(?!X)\1",
    r"(?<=X)\1",
    r"(?:Xa)*\1",
    r"(?:X.)+\1$",
    r"(?=a+X)\1",
    r"(?:Xa)+b\1",
    r"(?:(?=X)\1)+b",
    r"(?:b|X.)+\1$",
    r"(?:aX\1|b)+\1",
    r"X(?!\1$)\1",
];

const TAILS: &[&str] = &[
    r"(?=\1)",
    r"(?!\1)",
    r"(?=(\1))\2",
    r"(?!(\1))\2",
    r"(?=(a?)\1)\2",
    r"(?=(\1+)b)\2",
    r"(?<=(?=\1).)\1",
    r"(?<=(.)(?=\1))\2",
    r"(?:a(?=\1))*\1",
    r"a(?=b\1)b\1",
    r"(?:(?!(b))\1|\2)",
    r"(?=(?:b|\1))\1",
    r"(?=(?:\1)+$)\1",
];

fn short_names() -> Vec<String> {
    let mut names = Vec::new();
    for len in 0..=5 {
        for bits in 0..(1 << len) {
            names.push(
                (0..len)
                    .rev()
                    .map(|i| if bits & (1 << i) == 0 { 'a' } else { 'b' })
                    .collect(),
            );
        }
    }
    names.extend(
        [
            "AAAbaaa", "aaabbb", "ababab", "aba-aba", "bba-bba", "ba-aa", "bB", "ɑa", "AaA", "BA",
            "é", "éé", "àÀ", "éaé", "a b", "a\na", "b\nx", "ababAB", "aaaaba", "a-b", "a'a", "a1a",
            "a1aa", "a1b1", "ba-ba", "\n", "\t", "a.b", "abaaba", "baabba", "aaAaAa", "aaaa-aa",
            "bbbbbbbb", "bAab", "ababbaa", "aAAAb", "baAaab",
        ]
        .map(str::to_owned),
    );
    names
}

#[test]
fn java_lookbehind_bounds_and_ordered_branches_with_shared_captures() {
    let full = std::env::var("OXIDE_EXHAUSTIVE_NAMES").as_deref() == Ok("1");
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    let mut invalid_count = 0;
    for &group in GROUPS {
        for direction in ["?=", "?!", "?<=", "?<!"] {
            let behind = direction.starts_with("?<");
            let invalid = behind && matches!(group, "(?:a|aa)+" | "a.*?b");
            if !full && !invalid && !(behind && matches!(group, "a*b*" | "a.*b")) {
                continue;
            }
            let condition = format!("({direction}({group}))");
            for context in CONTEXTS {
                let pattern = context.replace('X', &condition);
                if invalid {
                    assert!(compile(&pattern).is_err(), "{pattern}");
                    write_text(&mut rejected, &pattern);
                    invalid_count += 1;
                } else {
                    accepted.push(pattern);
                }
            }
        }
        if full {
            accepted.extend(TAILS.iter().map(|tail| format!("({group}){tail}")));
        }
    }
    let raw = short_names();
    let names: Vec<_> = raw.iter().map(String::as_str).collect();
    let filters: Vec<_> = accepted.iter().map(String::as_str).collect();
    let matches = references::compare(&names, &filters, "windows.bin");
    assert_eq!((names.len(), invalid_count), (100, 80));
    assert_eq!(
        (filters.len(), matches),
        if full { (1780, 66951) } else { (80, 278) }
    );
    if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("invalid-windows.bin"),
            rejected,
        )
        .unwrap();
    }
}
