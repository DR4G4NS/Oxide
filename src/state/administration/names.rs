//! Console name bans use a finite automaton compiled on installation. A
//! connection never compiles an operator expression or runs a backtracker.

use super::Administration;
use regex::{Regex, RegexBuilder};

mod case;
#[cfg(test)]
mod comparison;
mod look;
mod pattern;

pub(super) struct NameFilter {
    text: String,
    matcher: Matcher,
}

enum Matcher {
    Search(Regex),
    Positions(look::Filter),
}

impl Matcher {
    fn search(adjusted: &str) -> Result<Self, String> {
        RegexBuilder::new(adjusted)
            .size_limit(FILTER_SIZE_LIMIT)
            .build()
            .map(Self::Search)
            .map_err(|e| e.to_string())
    }
}

impl NameFilter {
    #[cfg(test)]
    fn is_match(&self, name: &str) -> bool {
        self.evaluate(name)
            .expect("name filter exceeded its execution budget")
    }

    pub(super) fn evaluate(&self, name: &str) -> Result<bool, &'static str> {
        match &self.matcher {
            Matcher::Search(regex) => Ok(regex.is_match(name)),
            Matcher::Positions(filter) => filter.is_match(name),
        }
    }
}

const FILTER_SIZE_LIMIT: usize = 2 << 20;

fn compile(text: &str) -> Result<NameFilter, String> {
    if text.is_empty() {
        return Err("the pattern is empty".into());
    }
    let expanded = pattern::escapes(text);
    let matcher = match pattern::adapt(&expanded) {
        Ok(_) if expanded.contains(r"\b") || expanded.contains(r"\B") => look::compile(&expanded)?,
        Ok(adjusted) => Matcher::search(&adjusted)?,
        Err(e)
            if matches!(
                e.kind(),
                regex_syntax::ast::ErrorKind::UnsupportedLookAround
                    | regex_syntax::ast::ErrorKind::UnsupportedBackreference
                    | regex_syntax::ast::ErrorKind::EscapeUnrecognized
            ) =>
        {
            look::compile(&expanded)?
        }
        Err(e) => return Err(e.to_string()),
    };
    Ok(NameFilter {
        text: text.to_owned(),
        matcher,
    })
}

/// A rewrite can push a valid saved filter over a parser or size limit.
/// Restore the pre-0.5 matcher in that case, keeping both its original
/// spelling and its compilation budget. New additions use compile().
fn restore(text: &str) -> Result<NameFilter, String> {
    compile(text).or_else(|error| {
        if text.is_empty() {
            return Err(error);
        }
        let mut builder = RegexBuilder::new(text);
        builder.case_insensitive(true).size_limit(FILTER_SIZE_LIMIT);
        let matcher = builder
            .unicode(false)
            .build()
            .or_else(|_| builder.unicode(true).build())
            .map_err(|_| error)?;
        tracing::warn!("Applying legacy matching to a stored name filter");
        Ok(NameFilter {
            text: text.to_owned(),
            matcher: Matcher::Search(matcher),
        })
    })
}

impl Administration {
    pub(super) fn load_name_patterns(&self, saved: Vec<String>) {
        *self.name_patterns.write() = saved
            .into_iter()
            .filter_map(|text| match restore(&text) {
                Ok(pattern) => Some(pattern),
                Err(error) => {
                    tracing::warn!("Ignoring invalid saved name regex: {error}");
                    None
                }
            })
            .collect();
    }

    pub fn name_patterns(&self) -> Vec<String> {
        self.name_patterns
            .read()
            .iter()
            .map(|regex| regex.text.clone())
            .collect()
    }

    pub fn add_name_pattern(&self, text: &str) -> Result<bool, String> {
        let pattern = compile(text)?;
        {
            let mut saved = self.name_patterns.write();
            if saved.iter().any(|item| item.text == text) {
                return Ok(false);
            }
            saved.push(pattern);
        }
        self.persist_quiet();
        Ok(true)
    }

    pub fn remove_name_pattern(&self, text: &str) -> bool {
        {
            let mut saved = self.name_patterns.write();
            let Some(index) = saved.iter().position(|item| item.text == text) else {
                return false;
            };
            saved.remove(index);
        }
        self.persist_quiet();
        true
    }

    pub fn clear_name_bans(&self) {
        self.name_patterns.write().clear();
        self.banned_names.clear();
        self.persist_quiet();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn deeply_nested_saved_name_filter_survives_limits_on_expansion() {
        let text = format!("{}^a${}", "(?:".repeat(248), ")".repeat(248));
        let path = super::super::tests::temp_file("name-legacy");
        let file = serde_json::json!({"name_patterns": [text, "[", ""]});
        std::fs::write(&path, file.to_string()).unwrap();
        let admin = Administration::with_file(path.clone());
        assert!(compile(&text).is_err());
        assert_eq!(admin.name_patterns(), std::slice::from_ref(&text));
        assert!(admin.is_name_banned("A"));
        assert!(!admin.is_name_banned("a1"));
        assert!(admin.remove_name_pattern(&text));
        admin.load();
        assert!(admin.name_patterns().is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn name_filters_match_raw_packet_names_across_reload() {
        let path = super::super::tests::temp_file("name-compat");
        std::fs::write(
            &path,
            br#"{"banned_names":["b.d"],"name_patterns":["[", "^bot$"]}"#,
        )
        .unwrap();
        let admin = Administration::with_file(path.clone());
        assert_eq!(admin.name_patterns(), ["^bot$"]);
        assert!(admin.is_name_banned("BOT"));
        assert!(admin.is_name_banned(" B.D "));
        assert!(!admin.is_name_banned("bad"));
        assert!(admin.add_name_pattern("[").is_err());
        assert!(admin.add_name_pattern("").is_err());
        assert!(!admin.add_name_pattern("^bot$").unwrap());
        let mut fixture = std::env::var_os("OXIDE_ADMIN_FIXTURES").map(|dir| {
            std::fs::File::create(std::path::PathBuf::from(dir).join("names.tsv")).unwrap()
        });
        let (mut checks, mut matches) = (0, 0);
        for pattern in [
            r"bot",
            r"^bot$",
            r"^s*bots*$",
            r"^b.t$",
            r"b\.d",
            r"^\[red\]([a-z]{2,4}|[0-9]+)$",
            r"^\w+$",
            r"^\d+$",
            r"(?-i:Bot)",
            r"\p{IsHan}+",
            r"^.$",
            r"^(Alpha|Beta)\s+[0-9]{2}$",
            r"^[^a-z]+$",
            r"^á$",
            r"^ +",
            r"\bblue\b",
            r"^\[\[",
            r"(a+)+!",
            r"^team#[0-9]+$",
        ] {
            admin.clear_name_bans();
            assert!(admin.add_name_pattern(pattern).unwrap());
            admin.load();
            for name in [
                "",
                "bot",
                "BOT",
                "BoT",
                " bOt ",
                "robot",
                "bót",
                "b.d",
                "bxd",
                "[red]BOT",
                "[RED]1",
                "[[blue]",
                "Blue sky",
                "blue2",
                "1",
                "01",
                "９",
                "á",
                "Á",
                "雪",
                "😺",
                "猫咪",
                "[red]猫",
                "alpha 03",
                "BETA  14",
                "beta  234",
                "aaaaaaaaaaaaaaaaa!",
                "aaaaaaaaaaaaaaaaa",
                "team#223",
                "🦊Bot🦊",
            ] {
                let banned = admin.is_name_banned(name);
                if let Some(out) = fixture.as_mut() {
                    writeln!(out, "{pattern}\t{name}\t{banned}").unwrap();
                }
                checks += 1;
                matches += usize::from(banned);
            }
        }
        assert_eq!((checks, matches), (570, 58));
        let _ = std::fs::remove_file(path);
    }
}
