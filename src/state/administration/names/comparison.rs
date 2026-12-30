use super::*;

const PATTERNS: &[&str] = &[
    "^k.$",
    "^[a-z].$",
    "^.[a-z]$",
    "^[a-z][^0-9]$",
    "^[^a-z].$",
    r"^\w\W$",
    r"^\w.+$",
    r"^\d.+$",
    r"^\D.$",
    r"^\s.$",
    r"^\S.$",
    r"^\s+\d+$",
    r"^[\w\d].$",
    r"^[^\d].$",
    r"^[^\w]+$",
    r"^[\D].$",
    r"^[\S].$",
    "^[A-Z&&[^K]].$",
    "^[B-q].$",
    "^á.$",
    r"^á\p{L}$",
    r"^\p{Lu}.$",
    r"^\P{Ll}.$",
    r"^\p{Lower}.$",
    r"^\p{Upper}.$",
    r"^\p{Alpha}.$",
    r"^\p{Digit}.$",
    r"^\p{Alnum}.$",
    r"^\p{Space}.$",
    r"^\p{XDigit}.$",
    r"^\p{IsHan}.$",
    r"^\p{L}\w$",
    r"^(?-i:K).$",
    r"^(?-i:k)(?i:s).?$",
    r"^(?i:k).$",
    r"(?i)^á.$",
    r"(?iu)^á.$",
    r"(?U)^\w.$",
    r"(?U)^\d.$",
    r"^a.b$",
    r"(?s)^a.b$",
    r"(?s:a.b)",
    r"^(?:a(?s:.)c|a.b)$",
    r"^k$",
    r"^k\z",
    r"^k\Z",
    r"\bblue\b",
    r"\Bblue\b",
    r"^\Q[a-z].*\E$",
    r"^\Q[C++]\E.$",
    r"^\Q[A].",
    r"^\Q+*\E+$",
    r"^\\Qk\\E$",
    r"^\x6B.$",
    r"^\u006B.$",
    r"^[\x41-\x5a]+.$",
    r"^\h.$",
    r"^\v.$",
    r"^a\Rb$",
    r"^\Q[red]\E\w+$",
    r"^\p{Blank}.$",
    r"^\p{Cntrl}.$",
    r"^\p{Graph}.$",
    r"^\p{Print}.$",
    r"^\p{Punct}.$",
    r"^\p{ASCII}.$",
    r"^\P{ASCII}.$",
    r"^\P{IsHan}.$",
    r"^\H.$",
    r"^\V.$",
    r"^\e.$",
    r"^\a.$",
    r"^\x{1f3ae}.$",
    r"^\Q🎮\E.$",
    r"^\Q\W+\E.$",
    r"(?x)^k \h K$",
    r"^(?i:K)(?-i:s)K$",
    r"(?U)^\s.$",
    r"^(?U:\d)\d$",
    r"^(?:\w|\s)(?:k|á)$",
    r"^(?!kk$)[a-z]+$",
    r"^(?=.{2,3}$)(?!.*k$)(?=.*[a-z])",
    r"(?i)^(?=k|b)(?!(?:kk|ks)$).+$",
    r"(?-i)^(?!K)(?=k).+$",
    r"(?U)\A(?=\w{2}$)(?!\d+)\S",
    r"^(?-i)(?=K)(?!(?i:kk)).",
    r"^(?=\Q[red]\E)(?!.*[A-Z]$)",
    r"(?s)^(?!.*\R)(?=.{2,5}\z)",
    r"(?m)\A(?=.*$)(?!a$).",
    r"^(?=[()?!=ka])(?=(?:[kAa]|[!]){2}$)",
    r"(?m)^k$",
    r"(?m)^.$",
    r"(?m)^b$",
    r"(?m)^\w+$",
    r"(?m)a$",
    r"(?m)\A(?=k$)(?!k\z)",
    r"(?m)\A(?!.*\r$)\w",
    r"(?m)\r$",
    r"(?<=k)s",
    r"(?<=^k)s(?=k$)",
    r"(?<=猫)(?:\w|\d)",
    r"k(?=\s|$)",
    r"(?-i)k(?=(?i:s))",
    r"^a(?=\R)",
    r"(?<=\[red\])(?=\w)",
    r"^(?!\Q[red]\E).(?=k)",
    r"(?<=x|雪)\bblue",
    r"(?s)^(?!(?i:.*k.*))(?=.*\P{ASCII})(?!.*雪).+$",
];

const NAMES: &[&str] = &[
    "",
    "k",
    "K",
    "K\n",
    "K\r",
    "k\r\n",
    "k\u{85}",
    "K\u{2028}",
    "k\u{2029}",
    "K\n\n",
    "xx",
    "X1",
    "kx",
    "Kx",
    "kk",
    "kkk",
    "ks",
    "kS",
    "Ks",
    "KS",
    "KsX",
    "KSK",
    "Kx",
    "xK",
    "KK",
    "KK",
    "kſ",
    "kſx",
    "ſb",
    "İx",
    "ıx",
    "øK",
    "🎮K",
    "한K",
    "aå",
    "aÅ",
    "áB",
    "Áb",
    "áZ",
    "Áz",
    "Åx",
    "ÁK",
    "ä2",
    "Μµ",
    "Σb",
    "σb",
    "猫咪",
    "猫a",
    "猫1",
    "京２",
    "ßx",
    "ẞx",
    "५x",
    "９x",
    "９９",
    "99",
    "9a",
    "9.",
    "a1",
    "1a",
    "a!",
    ".!",
    " _",
    "\tx",
    "\rx",
    "\nx",
    "\u{b}x",
    "\u{c}x",
    "\u{85}x",
    " x",
    "\u{a0}x",
    "\u{2003}x",
    "\u{2028}x",
    "\u{2029}x",
    " 5",
    "\u{a0}5",
    "\t９",
    "a b",
    "a\nb",
    "a\rb",
    "a\r\nb",
    "a\u{b}b",
    "a\u{c}b",
    "a\u{85}b",
    "a\u{2028}b",
    "a\u{2029}b",
    "a😺b",
    "a\nc",
    "a b\n",
    "a\nb\r",
    "Blue",
    "éblue",
    "BLUE雪",
    "雪blue!",
    "[a-z].*",
    "[A-Z].*",
    "[C++]x",
    "[c++]雪",
    "[a].",
    "[A]x",
    "+*",
    "+**",
    r"\QK\E",
    "[RED]Alpha",
    "[red]１２",
    "[red]Å",
    "[red]K",
    "[red]K",
    "\u{1b}x",
    "\u{7}x",
    "\u{7f}x",
    "k K",
    "K\tk",
    "k\u{200a}K",
    "Ksk",
    "kSK",
    "９9",
    "9９",
    r"\W+x",
    r"\w+雪",
];

fn write_text(out: &mut Vec<u8>, input: &str) {
    out.extend((input.len() as u32).to_be_bytes());
    out.extend_from_slice(input.as_bytes());
}

#[test]
fn name_patterns_preserve_raw_spelling_and_ascii_case_in_unicode_classes() {
    assert_eq!((PATTERNS.len(), NAMES.len()), (108, 120));
    let path = super::super::tests::temp_file("name-classes");
    let admin = Administration::with_file(path.clone());
    let mut output = Vec::new();
    output.extend((NAMES.len() as u32).to_be_bytes());
    for name in NAMES {
        write_text(&mut output, name);
    }
    let mut matches = 0usize;
    for &pattern in PATTERNS {
        write_text(&mut output, pattern);
        assert!(admin.add_name_pattern(pattern).unwrap(), "{pattern}");
        assert!(!admin.add_name_pattern(pattern).unwrap());
        let observed = || {
            NAMES
                .iter()
                .map(|name| u8::from(admin.is_name_banned(name)))
                .collect::<Vec<_>>()
        };
        let flags = observed();
        admin.load();
        assert_eq!(admin.name_patterns(), [pattern]);
        assert_eq!(observed(), flags);
        matches += flags.iter().filter(|flag| **flag != 0).count();
        output.extend(flags);
        assert!(admin.remove_name_pattern(pattern));
        assert!(admin.name_patterns().is_empty());
    }
    assert_eq!(matches, 1923);
    std::fs::remove_file(&path).unwrap();
    if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("patterns.bin"), output).unwrap();
    }
}

#[test]
fn filter_conditions_must_be_independent_of_the_search_position() {
    let text = r"^(?!bot$)(?=.*bo)[a-z]+$";
    let filter = compile(text).unwrap();
    assert!(filter.is_match("Robot"));
    assert!(!filter.is_match("BOT"));
    assert!(!filter.is_match(" bot"));
    assert!(!filter.is_match("rock"));
    assert!(compile(r"(?<=\[red\])bot(?=!)")
        .unwrap()
        .is_match("[RED]Bot!"));
    assert!(compile(r"^\Q(?=rx)\E$").unwrap().is_match("(?=rx)"));
    for unsupported in [
        r"(?m)^(?!bot).+$",
        r"^(?!bot)|alpha",
        r"^(?=(?!bot))b",
        r"^(?!bot)(?<=x)bot",
        r"b(?!ot)",
        r"(?<!x)bot",
        r"b(?=o)t",
        r"(?:b(?=ot))+",
        r"^(?=a)+$",
        r"^(ab)\1$",
    ] {
        assert!(compile(unsupported).is_err(), "{unsupported}");
    }
}
