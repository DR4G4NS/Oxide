//! Dedicated server settings independent of admission, team and map rules.
use super::Administration;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Hosting {
    pub port: u16,
    pub start_commands: String,
    pub show_connect_messages: bool,
    pub motd: String,
    pub allow_custom_clients: bool,
    #[serde(flatten)]
    pub policy: Policy,
}

impl Default for Hosting {
    fn default() -> Self {
        Self {
            port: 6567,
            start_commands: String::new(),
            show_connect_messages: true,
            motd: "off".to_owned(),
            allow_custom_clients: false,
            policy: Policy::default(),
        }
    }
}

/// The simulation reads only these four values, even with a long MOTD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Policy {
    pub auto_pause: bool,
    pub autosave: bool,
    pub autosave_amount: i32,
    pub autosave_spacing: i32,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            auto_pause: false,
            autosave: false,
            autosave_amount: 10,
            autosave_spacing: 300,
        }
    }
}

/// Transient server state, reset by each world load. An empty server
/// can resume its own pause, even when the setting changes during it.
#[derive(Debug, Default)]
pub(crate) struct Activity {
    pub empty_pause: bool,
    last_save: Option<f32>,
}

impl Activity {
    /// Trigger.update checks the save interval before changing the pause.
    /// Arc Interval.reset advances the first deadline to the loading frame.
    pub(crate) fn update(
        &mut self,
        policy: Policy,
        now: f32,
        empty: bool,
        paused: &mut bool,
    ) -> bool {
        let period = policy.autosave_spacing.wrapping_mul(60) as f32;
        let last = self.last_save.get_or_insert(now - period);
        let save = !*paused && policy.autosave && (now < *last || now - *last >= period);
        if save {
            *last = now;
        }
        if policy.auto_pause && empty {
            self.empty_pause = true;
            *paused = true;
        } else if self.empty_pause && (policy.auto_pause || *paused) {
            self.empty_pause = false;
            *paused = false;
        }
        save
    }
}

impl Hosting {
    pub(crate) fn entries(&self) -> [(&'static str, String); 9] {
        [
            ("port", self.port.to_string()),
            ("startCommands", self.start_commands.clone()),
            (
                "showConnectMessages",
                self.show_connect_messages.to_string(),
            ),
            ("motd", self.motd.clone()),
            ("allowCustomClients", self.allow_custom_clients.to_string()),
            ("autoPause", self.policy.auto_pause.to_string()),
            ("autosave", self.policy.autosave.to_string()),
            ("autosaveAmount", self.policy.autosave_amount.to_string()),
            ("autosaveSpacing", self.policy.autosave_spacing.to_string()),
        ]
    }
}

impl Administration {
    pub(crate) fn hosting(&self) -> Hosting {
        self.hosting.read().clone()
    }

    pub(crate) fn allow_custom_clients(&self) -> bool {
        self.hosting.read().allow_custom_clients
    }

    pub(crate) fn policy(&self) -> Policy {
        self.hosting.read().policy
    }

    pub(crate) fn set_hosting(&self, key: &str, value: &str) -> Result<String, &'static str> {
        let mut options = self.hosting.write();
        let defaults = Hosting::default();
        let boolean = |initial| match value {
            "default" => initial,
            "on" | "true" => true,
            _ => false,
        };
        let number = |initial| match value {
            "default" => Ok(initial),
            _ => value.parse::<i32>().map_err(|_| "expected an integer"),
        };
        let result = match key {
            "port" => {
                options.port = if value == "default" {
                    defaults.port
                } else {
                    value
                        .parse()
                        .map_err(|_| "expected a port from 0 to 65535")?
                };
                options.port.to_string()
            }
            "startCommands" => {
                options.start_commands = if value == "default" {
                    defaults.start_commands
                } else {
                    value.replace("\\n", "\n")
                };
                options.start_commands.clone()
            }
            "allowCustomClients" => {
                options.allow_custom_clients = boolean(defaults.allow_custom_clients);
                options.allow_custom_clients.to_string()
            }
            "autoPause" => {
                options.policy.auto_pause = boolean(defaults.policy.auto_pause);
                options.policy.auto_pause.to_string()
            }
            "autosave" => {
                options.policy.autosave = boolean(defaults.policy.autosave);
                options.policy.autosave.to_string()
            }
            "autosaveAmount" => {
                let count = number(defaults.policy.autosave_amount)?;
                if count < 1 {
                    return Err("keep at least one autosave");
                }
                options.policy.autosave_amount = count;
                count.to_string()
            }
            "autosaveSpacing" => {
                let spacing = number(defaults.policy.autosave_spacing)?;
                if !(0..=i32::MAX / 60).contains(&spacing) {
                    return Err("expected a non-negative interval in seconds");
                }
                options.policy.autosave_spacing = spacing;
                spacing.to_string()
            }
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
