//! The text format instantiates a statement, then sets the supplied
//! fields. In particular, a missing reference is not always zero.
use std::{collections::HashMap, sync::LazyLock};

pub(super) struct Fields {
    pub world: bool,
    defaults: Vec<&'static str>,
}

pub(super) fn registered(name: &str) -> Option<&'static Fields> {
    static TYPES: LazyLock<HashMap<&str, Fields>> = LazyLock::new(|| {
        include_str!("statements.tsv")
            .lines()
            .filter(|row| !row.starts_with('#'))
            .map(|row| {
                let (scope, statement) = row.split_once('\t').unwrap();
                let mut tokens = statement.split_ascii_whitespace();
                let name = tokens.next().unwrap();
                let defaults = tokens
                    .map(|s| if s == "[empty]" { "" } else { s })
                    .collect();
                (
                    name,
                    Fields {
                        world: scope == "world",
                        defaults,
                    },
                )
            })
            .collect()
    });
    TYPES.get(name)
}

impl Fields {
    /// Index zero is the instruction name. Excess fields never create
    /// variables or participate in the instruction's expression.
    pub(super) fn complete(&self, tokens: &mut Vec<String>) {
        tokens.truncate(1 + self.defaults.len());
        tokens.extend(
            self.defaults
                .iter()
                .skip(tokens.len() - 1)
                .map(|s| (*s).to_owned()),
        );
    }
}
