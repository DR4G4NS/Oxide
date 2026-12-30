//! Read once so that jump labels and the execution pass see identical
//! statements. Coordinates in diagnostics are physical source lines.
use std::{collections::HashMap, iter::Peekable, str::Chars, sync::LazyLock};

type Input<'a> = Peekable<Chars<'a>>;

pub(super) struct Statement {
    pub line: usize,
    pub tokens: Vec<String>,
}

fn quoted(input: &mut Input<'_>) -> Result<String, &'static str> {
    let mut words = Vec::<u16>::new();
    let mut bytes = 0usize;
    loop {
        let c = match input.next() {
            None | Some('\r' | '\n') => return Err("unterminated string"),
            Some('"') => break,
            Some('\\') => match input.peek() {
                Some('n') => {
                    input.next();
                    '\n'
                }
                Some('"' | '\\') => input.next().unwrap(),
                Some('u') => {
                    input.next();
                    let mut word = 0u16;
                    for _ in 0..4 {
                        let digit = input
                            .next()
                            .and_then(|ch| crate::engine::arc_number::digit(ch, 16))
                            .ok_or("invalid Unicode escape")?;
                        word = (word << 4) | digit as u16;
                    }
                    bytes += encoded(word);
                    words.push(word);
                    if bytes > 65535 {
                        return Err("string exceeds the modified UTF limit");
                    }
                    continue;
                }
                _ => '\\',
            },
            Some(c) => c,
        };
        for &word in c.encode_utf16(&mut [0; 2]).iter() {
            bytes += encoded(word);
            words.push(word);
        }
        if bytes > 65535 {
            return Err("string exceeds the modified UTF limit");
        }
    }
    if input.peek().is_some_and(|&c| !separator(c)) {
        return Err("expected space after string");
    }
    Ok(format!("\"{}\"", String::from_utf16_lossy(&words)))
}

fn encoded(word: u16) -> usize {
    match word {
        1..=127 => 1,
        0 | 128..=2047 => 2,
        _ => 3,
    }
}

fn separator(c: char) -> bool {
    matches!(c, ' ' | '\t' | '#' | '\n' | '\r' | ';')
}

fn word(first: char, input: &mut Input<'_>) -> Result<String, &'static str> {
    if first == '"' {
        return quoted(input);
    }
    let mut token = first.to_string();
    while let Some(&c) = input.peek() {
        if separator(c) {
            break;
        }
        if c == '"' {
            return Err("expected space before string");
        }
        token.push(c);
        input.next();
    }
    Ok(token)
}

fn aliases(tokens: &mut [String]) {
    if tokens[0] == "op" {
        if let Some(op) = tokens.get_mut(1) {
            match op.as_str() {
                "atan2" => *op = "angle".into(),
                "dst" => *op = "len".into(),
                _ => {}
            }
        }
    }
    for name in &mut tokens[1..] {
        match name.as_str() {
            "configure" => *name = "config".into(),
            "@configure" => *name = "@config".into(),
            _ => {}
        }
    }
}

pub(super) fn read(
    text: &str,
    labels: &mut HashMap<String, i32>,
) -> Result<Vec<Statement>, String> {
    let mut input = text.chars().peekable();
    let mut line = 0;
    let mut result = vec![];
    let mut tokens = Vec::new();
    let mut named = 0;
    while result.len() < 1000 {
        let current = input.next();
        match current {
            Some(' ' | '\t') => continue,
            Some('#') => {
                while input.peek().is_some_and(|&c| c != '\n' && c != '\r') {
                    input.next();
                }
            }
            Some(';' | '\n' | '\r') | None => {}
            Some(c) => {
                let token =
                    word(c, &mut input).map_err(|why| format!("{} at line {}", why, line + 1))?;
                tokens.push(token);
                if tokens.len() >= 16 && input.peek().is_some() {
                    return Err(format!("too many fields at line {}", line + 1));
                }
                continue;
            }
        }
        if !tokens.is_empty() {
            if tokens.len() == 1 && tokens[0].ends_with(':') {
                let mut label = tokens.pop().unwrap();
                label.pop();
                named += 1;
                if named > 500 || labels.insert(label, result.len() as i32).is_some() {
                    return Err(format!("invalid or duplicate label at line {}", line + 1));
                }
            } else {
                aliases(&mut tokens);
                // Older Oxide saves used an explicit instruction for a label.
                if tokens[0] == "label" && tokens.len() > 1 {
                    labels.insert(tokens[1].clone(), result.len() as i32);
                }
                result.push(Statement {
                    line,
                    tokens: std::mem::take(&mut tokens),
                });
            }
        }
        match current {
            None => break,
            Some('\r') => {
                if input.peek() == Some(&'\n') {
                    input.next();
                }
                line += 1;
            }
            Some('\n') => line += 1,
            _ => {}
        }
    }
    for statement in &result {
        let words = &statement.tokens;
        if words[0] == "jump"
            && words.len() >= 2
            && crate::engine::arc_number::index(&words[1]).is_none()
            && !labels.contains_key(&words[1])
        {
            return Err(format!(
                "undefined jump label '{}' at line {}",
                words[1],
                statement.line + 1
            ));
        }
    }
    Ok(result)
}

pub(super) fn color(name: &str) -> Option<f64> {
    static COLORS: LazyLock<HashMap<&str, f64>> = LazyLock::new(|| {
        include_str!("../../game/logic_colors.tsv")
            .lines()
            .skip(1)
            .map(|row| {
                let (name, bits) = row.split_once('\t').expect("palette row");
                (name, f64::from_bits(bits.parse().expect("palette RGBA")))
            })
            .collect()
    });
    COLORS.get(name).copied()
}
