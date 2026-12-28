//! Dedicated server settings independent of admission, team and map rules.
use super::Administration;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Hosting {
    pub show_connect_messages: bool,
    pub motd: String,
}

impl Default for Hosting {
    fn default() -> Self {
        Self {
            show_connect_messages: true,
            motd: "off".to_owned(),
        }
    }
}

impl Hosting {
    pub(crate) fn entries(&self) -> [(&'static str, String); 2] {
        [
            (
                "showConnectMessages",
                self.show_connect_messages.to_string(),
            ),
            ("motd", self.motd.clone()),
        ]
    }
}

impl Administration {
    pub(crate) fn hosting(&self) -> Hosting {
        self.hosting.read().clone()
    }

    pub(crate) fn set_hosting(&self, key: &str, value: &str) -> Result<String, &'static str> {
        let mut options = self.hosting.write();
        let defaults = Hosting::default();
        let boolean = |initial| match value {
            "default" => initial,
            "on" | "true" => true,
            _ => false,
        };
        let result = match key {
            "showConnectMessages" => {
                options.show_connect_messages = boolean(defaults.show_connect_messages);
                options.show_connect_messages.to_string()
            }
            "motd" => {
                options.motd = if value == "default" {
                    defaults.motd
                } else {
                    value.replace("\\n", "\n")
                };
                options.motd.clone()
            }
            _ => return Err("unknown setting"),
        };
        drop(options);
        self.persist_quiet();
        Ok(result)
    }
}
