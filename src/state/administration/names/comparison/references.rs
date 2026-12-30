use super::*;

const EXPRESSIONS: &[&str] = &[
    r"^(ab)\1$",
    r"(?<name>x)\k<name>",
    r"(?<team>[a-z]+)-\k<team>",
    r"^([a-z])\1{1,3}$",
    r"([a-z0-9]+)\1",
    r"^(?:(ab)|cd)\1$",
    r"^((?:a|b)*)\1$",
    r"^([ab])(?-i:\1)$",
    r"(?u)^([é])\1$",
    r"^(ab)?\1$",
    r"^(ab|)\1$",
    r"^(ab|cd)+\1$",
    r"^(a(b)?)+\2$",
    r"^(\d)\12$",
    r"^()()()()()()()()()(a)\10$",
    r"^(?=a)(a)[.]\1\b$",
    r"^(?<=^)([a-z])\1{2,3}(?!\d)$",
    r"^(\w)(\w)(\w)\3\2\1$",
    r"^(\\1)\1$",
    r"^\Q\1\E(\w)\1$",
    r"^(?-i:(😸)\1)$",
    r"(?-i)^(.)\1$",
    r"(?-i)^(.+?)\1$",
    r"(?-i)^(?<ch>[a-zA-Z])(?i:\k<ch>)$",
    r"(?u)^([iIıİkſ])\1$",
    r"(?u)^([a-z])(\w)\2\1$",
    r"^([a-z])([a-z])\1\2$",
    r"^(?:(a)(b)?)+\2$",
    r"^(\w)\1{2}$",
    r"^(?:(a)|(b))\1?\2?$",
    r"^(\d+)-\1$",
    r"^\[(\w+)]\1$",
    r"^(?<word>\w+)\s+\k<word>$",
    r"^(?:(a)\1|b)+$",
    r"(?m)^(\w+)\1$",
    r"\b([a-z]{1,3})\1\b",
    r"(?i)^(?-i:(?<unit>[A-Z]+)):\k<unit>$",
    r"^([a-z]+?)(\d+)\2\1$",
    r"^([a-z])\1(?=\s|$)",
    r"^(?!(?:ab){2}$)([a-z]+)\1$",
    r"^(?:(a)|b)+\1$",
    r"^(?:(a)?b)+\1$",
    r"^(a)(b)(c)(d)\4\3\2\1$",
    r"^((a|b)+)-\2-\1$",
    r"(?<=\[)([a-z])\1(?=])",
    r"(?<abc123>[a-z])\k<abc123>+",
    r"^(?<part>[a-z]+)-(\d+)-\2-\k<part>$",
    r"^([a-z])(\1+)($|[-.]\2)$",
];

#[test]
fn name_backreferences_replay_numeric_named_and_repeated_groups_after_restart() {
    let mut names = NAMES.to_vec();
    names.extend([
        "aBAB",
        "ABab",
        "ababab",
        "abba",
        "AbCdDcBa",
        "abab",
        "abcdcd",
        "abcdab",
        "aa",
        "AA",
        "aA",
        "aaA",
        "aabb",
        "aba",
        "ab",
        "ba",
        "baba",
        "aa-bb",
        "a.A",
        "a.a",
        "a.x",
        "BBB",
        "bb",
        "aaba",
        "aab",
        "552",
        "551",
        "11",
        "1010",
        "Oxide-OXIDE",
        "Oxide-Rust",
        "Oxide  Oxide",
        "OXIDE:oxide",
        "12345-12345",
        "éÉ",
        "éé",
        "İi",
        "Iı",
        "ıI",
        "iİ",
        "sſ",
        "Kk",
        "abcCBA",
        r"\1\1",
        r"\1bb",
        "😸😸",
        "😸🍏",
        "🍏🍏",
        "[red]RED",
        "[aa]",
        "blue001001Blue",
        "abab-B-abab",
        "red-24-24-RED",
        "k\nxx\ns",
        "abcabc",
        "abAB\n",
        "aaaa-aaa",
        "AA.a",
        "k.k",
        "foo foo",
        "x y",
        "BobBob",
        "xyXY",
        "abaBA",
        "kkKK",
        "1111",
        "123123",
    ]);
    let hits = compare(&names, EXPRESSIONS, "references.bin");
    assert_eq!((EXPRESSIONS.len(), names.len(), hits), (48, 330, 379));
    let hits = compare(&names, ASSERTIONS, "assertions.bin");
    assert_eq!((ASSERTIONS.len(), names.len(), hits), (80, 330, 2555));
}

pub(super) fn compare(names: &[&str], patterns: &[&str], file: &str) -> usize {
    let mut output = Vec::new();
    output.extend((names.len() as u32).to_be_bytes());
    for name in names {
        write_text(&mut output, name);
    }
    let path = super::super::super::tests::temp_file("name-recall");
    let admin = Administration::with_file(path.clone());
    let mut hits = 0;
    for &pattern in patterns {
        assert!(
            admin
                .add_name_pattern(pattern)
                .unwrap_or_else(|err| panic!("{pattern}: {err:?}")),
            "{pattern}"
        );
        write_text(&mut output, pattern);
        let answers = || {
            names
                .iter()
                .map(|name| u8::from(admin.check_name_ban(name).unwrap()))
                .collect::<Vec<_>>()
        };
        let live = answers();
        admin.load();
        assert_eq!(admin.name_patterns(), [pattern]);
        assert_eq!(live, answers(), "{pattern}");
        hits += live.iter().map(|&v| usize::from(v)).sum::<usize>();
        output.extend(live);
        assert!(admin.remove_name_pattern(pattern));
    }
    std::fs::remove_file(path).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(file), output).unwrap();
    }
    hits
}

const ASSERTIONS: &[&str] = &[
    r"(?=(a))\1",
    r"(a)(?=\1)",
    r"^(?=(a|aa))\1b$",
    r"^(?=(aa|a))\1b$",
    r"^(?=(a+))\1b$",
    r"^(?=(a+?))\1b$",
    r"^(?=(a{1,3}))\1b$",
    r"^(?=(a{1,3}?))\1b$",
    r"^(?=(a+)a)\1$",
    r"^(?=((?:ab|a)+))\1$",
    r"^(?=(\w+)-)\1-\1$",
    r"^(?=(?<x>[a-z]+)-)\k<x>-\k<x>$",
    r"^(?=(\w)(\w))\2\1",
    r"^(?=(.))\1",
    r"^(?=(.))\1\1$",
    r"^(?=(..))\1\1$",
    r"^(?=(\d+))\1-\1$",
    r"^(?=(\d+?))\1\1$",
    r"(?<=(a))\1",
    r"(?<=(a|aa))b\1",
    r"(?<=([a-z]{1,3}))\1",
    r"(?<=([a-z]+))\1",
    r"(?<=([a-z]*))\1",
    r"(?<=([a-z]))(?=\1)\1",
    r"(?<=(?<first>[akb]))\k<first>$",
    r"(?<=(?<tag>[a-z]{1,5})-)\k<tag>$",
    r"(?<=(a)(?=\1))a",
    r"(?<=(?=(a))a)\1",
    r"^(?=(?=(a)))\1$",
    r"^(?=(?:(a)|(b)))\1?\2?$",
    r"^(?!([ab])\1)[ab]+$",
    r"^(?!([a-z]+)-\1$).+$",
    r"^([a-z])(?!\1)$",
    r"^(\w)(?!\1)\w$",
    r"^([a-z])(?=\1([a-z]))\1\2$",
    r"^([a-z])(?=(\1+))\2$",
    r"^([ab])(?=([ab]+)\1$)\2\1$",
    r"^([ab])(?=\1$)\1",
    r"^(\w)(?=(?:\1)+$)\1+$",
    r"^(?<left>\w+)(?=-\k<left>$).+",
    r"(?-i)^(?=([ab]+)-)\1-(?i:\1)$",
    r"(?i)^(?=(?<x>[a-z])(?-i:\k<x>))..",
    r"(?-i)^(?=(.))\1\1$",
    r"(?U)^(?=(\w))\1\1$",
    r"(?u)^(?=([iIkſıİ]))\1\1$",
    r"(?=(😸))\1",
    r"(?<=(😸))\1",
    r"(?<=(.))\1",
    r"(?=(.))\1(?=\1)",
    r"(?=(.))\1(?<=([ab]))\2",
    r"(?m)^(?=(\w+)$)\1$",
    r"(?s)^(?=(.+?)\1$).+",
    r"(?=(?<word>\w+)\s+\k<word>)\k<word>",
    r"(?=\[([a-z]+)])\[\1]\1",
    r"^(?=(?:[ab]+)(?<=([ab])))ab-\1$",
    r"^\b(?=(\w{1,3}))\1\b$",
    r"(?<=\[([a-z]{1,4})])\1",
    r"(?=(?:(\w)\1)+)\1",
    r"(?=(a?))\1b",
    r"(?=(a?))\1",
    r"^(?=()\1)\1$",
    r"^(?=(?:a*(b)?))a*\1$",
    r"^(?!(a))\1$",
    r"^((?=(a))\2)+\1$",
    r"^(?=(a))(?=(\1))\2$",
    r"^(?=(\w))(?!(?:\1){3})\1\1$",
    r"^(?=(\w)(\w))(?=\1\2\2\1)\1\2\2\1$",
    r"^(?=(\w)(\w)(\w)(\w))\1\2\3\4$",
    r"(?<!(a))a",
    r"(?<!([ab]))\1",
    r"^(\w)(?!(\1))\w$",
    r"^(?=(?:a|(ab)))\1$",
    r"^(?=((?:a|ab)+))\1b$",
    r"^[a-z]+(?<=([a-z]))-\1$",
    r"(?<=([a-z]{1,2})(?=\1))\1",
    r"^(?=(a)(?!b))\1$",
    r"^(?=(?!(b))(a))\2$",
    r"^(?=(?<first>[^.]+)\.)\k<first>\.\k<first>$",
    r"^(?=([ab]*?)(?:b|a))\1[ab]$",
    r"^(?=([a-z]{1,4}))(?:\1|x)+$",
];
