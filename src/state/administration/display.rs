//! Headless connection names have a raw UTF-16 limit for admission and a
//! separate UTF-8 limit for display. Color markup is significant to both.

const COLOR_NAMES: &[&str] = &[
    "CLEAR",
    "BLACK",
    "WHITE",
    "LIGHT_GRAY",
    "GRAY",
    "DARK_GRAY",
    "LIGHT_GREY",
    "GREY",
    "DARK_GREY",
    "BLUE",
    "NAVY",
    "ROYAL",
    "SLATE",
    "SKY",
    "CYAN",
    "TEAL",
    "GREEN",
    "ACID",
    "LIME",
    "FOREST",
    "OLIVE",
    "YELLOW",
    "GOLD",
    "GOLDENROD",
    "ORANGE",
    "BROWN",
    "TAN",
    "BRICK",
    "RED",
    "SCARLET",
    "CRIMSON",
    "CORAL",
    "SALMON",
    "PINK",
    "MAGENTA",
    "PURPLE",
    "VIOLET",
    "MAROON",
];

fn is_named_color(tag: &str) -> bool {
    tag.len() <= 10
        && COLOR_NAMES.iter().any(|&name| {
            tag == name
                || name
                    .bytes()
                    .filter(|&c| c != b'_')
                    .map(|c| c.to_ascii_lowercase())
                    .eq(tag.bytes())
        })
}

// The longest Arc tag is shorter than this window, including an
// eight-character full-width code. Bound repeated scans of unmatched '['.
fn split_tag(text: &str) -> Option<(&str, &str)> {
    let index = text.bytes().take(26).position(|c| c == b']')?;
    Some((&text[..index], &text[index + 1..]))
}

fn color_markup(tag: &str) -> bool {
    tag.is_empty()
        || tag.strip_prefix('#').is_some_and(|digits| {
            (1..=8).contains(&digits.len()) && digits.bytes().all(|ch| ch.is_ascii_hexdigit())
        })
        || is_named_color(tag)
}

/// Match the headless Arc color table, preserving unknown tags and the first
/// bracket of an escaped tag such as `[[red]`.
pub(crate) fn strip_colors(input: &str) -> String {
    let mut plain = String::with_capacity(input.len());
    let mut text = input;
    while let Some((before, after)) = text.split_once('[') {
        plain.push_str(before);
        if let Some((tag, tail)) = split_tag(after) {
            if color_markup(tag) {
                text = tail;
                continue;
            }
        }
        plain.push('[');
        text = after;
    }
    plain.push_str(text);
    plain
}

pub(crate) fn raw_name(input: &str, limited: bool) -> String {
    if !limited || input.len() <= 256 {
        return input.to_owned();
    }
    char::decode_utf16(input.encode_utf16().take(256))
        .map(|c| c.unwrap_or('?'))
        .collect()
}

fn transparent(tag: &str) -> bool {
    if tag.eq_ignore_ascii_case("clear") {
        return true;
    }
    if is_named_color(&tag.to_ascii_lowercase()) || is_named_color(&tag.to_ascii_uppercase()) {
        return false;
    }
    // Arc reads alpha only for eight code units. It also accepts unprefixed
    // values and treats invalid hex digits as negative channel values.
    let digits = tag.strip_prefix('#').unwrap_or(tag);
    digits.encode_utf16().count() == 8
        && !digits
            .encode_utf16()
            .skip(6)
            .all(|c| matches!(c, 70 | 102 | 0xff26 | 0xff46))
}

pub(crate) fn display_name(raw: &str) -> String {
    let name = raw.trim_matches(|ch| ch <= ' ').replace(['\t', '\n'], "");
    if matches!(name.as_str(), "[" | "]") {
        return String::new();
    }
    // After a transparent tag is removed, the next visible character
    // is kept literally. This matters for adjacent tags and escaped '['.
    let mut cursor = name.as_str();
    let mut visible = String::with_capacity(42);
    while !cursor.is_empty() && visible.len() < 40 {
        if !visible.ends_with('[') && !cursor.starts_with("[[") {
            if let Some((tag, tail)) = cursor.strip_prefix('[').and_then(split_tag) {
                if transparent(tag) {
                    cursor = tail;
                }
            }
        }
        let Some(ch) = cursor.chars().next() else {
            break;
        };
        cursor = &cursor[ch.len_utf8()..];
        // The byte budget is tested before appending each UTF-16 code unit.
        // A lone high surrogate at the limit encodes as '?' in the UTF-8 stream.
        if visible.len() == 39 && ch.len_utf16() == 2 {
            visible.push('?');
        } else {
            visible.push(ch);
        }
    }
    visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn packet_names_keep_utf16_limits_and_color_markup_through_fix_and_lookup() {
        assert_eq!(display_name("[#ffffff10]B[clear]ot"), "Bot");
        assert_eq!(display_name("  [red]Bo\tt\n "), "[red]Bot");
        assert_eq!(strip_colors("[red]Bo[]t[foo]"), "Bot[foo]");
        assert_eq!(strip_colors("[[blue]bot"), "[bot");
        assert_eq!(
            display_name(&format!("{}😸", "a".repeat(39))),
            format!("{}?", "a".repeat(39))
        );
        assert_eq!(
            raw_name(&format!("{}😸", "a".repeat(255)), true),
            format!("{}?", "a".repeat(255))
        );
        let mut names: Vec<_> = [
            "",
            "\t",
            " \nA\tB\n ",
            "[",
            "]",
            "[]",
            "[[",
            "[[red]]",
            "[blue][[clear]ok",
            "[#12345670][#11223300]red",
            "[#abc4]hello",
            "[clear][CLEAR]hero",
            "[[[clear]hero",
            "[00000055]abc",
            "[1234abcd]",
            "[red][green]hero",
            "[ #]",
            "[foo[]bar]",
            "[player 1] ok",
            "[other]no",
            "[darkgray]a",
            "[dArkgrAy]b",
            "[accent]red",
            "🦊你好",
            "\u{a0} É \u{a0}",
            "trailing\r\r",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for &color in COLOR_NAMES {
            for tag in [
                color.to_string(),
                color.to_lowercase().replace('_', ""),
                color.to_lowercase(),
            ] {
                names.push(format!("[{tag}]User[]"));
                names.push(format!("[[{tag}]User[clear]"));
            }
        }
        for width in 0..=10 {
            for value in ['f', '8', 'g'] {
                names.push(format!("[#{}]X", value.to_string().repeat(width)));
            }
        }
        for width in (32..=44).chain(247..=258) {
            for prefix in ["x", " ", "[", "界", "😿"] {
                names.push(format!("{}🦊☺️水火", prefix.repeat(width)));
            }
        }
        for width in [215, 230, 253, 254, 255, 256, 257, 260] {
            names.push(format!("{}Test", " ".repeat(width)));
            names.push(format!("{}[clear]Ω", "\t".repeat(width)));
            names.push(format!("{}😸", " ".repeat(width)));
        }
        for limited in [true, false] {
            if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
                let mut out = std::io::BufWriter::new(
                    std::fs::File::create(std::path::PathBuf::from(dir).join(if limited {
                        "display-160.9.bin"
                    } else {
                        "display-160.5.bin"
                    }))
                    .unwrap(),
                );
                out.write_all(&(names.len() as i32).to_be_bytes()).unwrap();
                for input in &names {
                    let raw = raw_name(input, limited);
                    let visible = display_name(&raw);
                    let plain = strip_colors(&visible);
                    for text in [input, &raw, &visible, &plain, &strip_colors(&plain)] {
                        out.write_all(&(text.len() as i32).to_be_bytes()).unwrap();
                        out.write_all(text.as_bytes()).unwrap();
                    }
                }
            }
        }
        assert_eq!(names.len(), 436);
    }
}
