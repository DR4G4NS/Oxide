//! Console name bans use a finite automaton compiled on installation. A
//! connection never compiles an operator expression or runs a backtracker.

use super::Administration;
use regex::{Regex, RegexBuilder};

fn compile(pattern: &str) -> Result<Regex, String> {
    if pattern.is_empty() {
        return Err("the pattern is empty".into());
    }
    let mut builder = RegexBuilder::new(pattern);
    builder.case_insensitive(true).size_limit(2 << 20);
    // Pattern.CASE_INSENSITIVE folds ASCII by default. Retain UTF-8 matching
    // for wildcards, Unicode properties and negated classes.
    builder
        .unicode(false)
        .build()
        .or_else(|_| builder.unicode(true).build())
        .map_err(|error| error.to_string())
}

impl Administration {
    pub(super) fn load_name_patterns(&self, saved: Vec<String>) {
        *self.name_patterns.write() = saved
            .into_iter()
            .filter_map(|text| match compile(&text) {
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
            .map(|regex| regex.as_str().to_owned())
            .collect()
    }

    pub fn add_name_pattern(&self, text: &str) -> Result<bool, String> {
        let pattern = compile(text)?;
        {
            let mut saved = self.name_patterns.write();
            if saved.iter().any(|item| item.as_str() == text) {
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
            let Some(index) = saved.iter().position(|item| item.as_str() == text) else {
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
