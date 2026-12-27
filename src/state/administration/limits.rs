//! Headless server flood controls. Packet counters belong to a connection.
//! The ordinary and team chat filter follows a UUID across reconnects.
use super::Administration;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Limits {
    pub anti_spam: bool,
    pub log_commands: bool,
    pub packet_spam_limit: u32,
    pub chat_spam_limit: u32,
    pub message_rate_limit: u32,
    pub message_spam_kick: u32,
    pub interact_rate_window: u32,
    pub interact_rate_limit: u32,
    pub interact_rate_kick: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            anti_spam: true,
            log_commands: true,
            packet_spam_limit: 300,
            chat_spam_limit: 20,
            message_rate_limit: 0,
            message_spam_kick: 3,
            interact_rate_window: 6,
            interact_rate_limit: 25,
            interact_rate_kick: 60,
        }
    }
}

#[derive(Debug)]
pub(super) struct LastMessage {
    sent: Instant,
    content: String,
    violations: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChatDecision {
    Allow,
    Suppress(String),
    Kick(String),
}

impl Limits {
    pub(crate) fn entries(self) -> [(&'static str, String); 9] {
        [
            ("antiSpam", self.anti_spam.to_string()),
            ("logCommands", self.log_commands.to_string()),
            ("packetSpamLimit", self.packet_spam_limit.to_string()),
            ("chatSpamLimit", self.chat_spam_limit.to_string()),
            ("messageRateLimit", self.message_rate_limit.to_string()),
            ("messageSpamKick", self.message_spam_kick.to_string()),
            ("interactRateWindow", self.interact_rate_window.to_string()),
            ("interactRateLimit", self.interact_rate_limit.to_string()),
            ("interactRateKick", self.interact_rate_kick.to_string()),
        ]
    }
}

impl Administration {
    pub(crate) fn limits(&self) -> Limits {
        *self.limits.read()
    }

    pub(crate) fn set_limit(&self, key: &str, value: &str) -> Result<(), &'static str> {
        let mut limits = self.limits.write();
        let number = || {
            value
                .parse::<u32>()
                .ok()
                .filter(|n| *n <= i32::MAX as u32)
                .ok_or("expected a nonnegative 32-bit integer")
        };
        let boolean = || match value.to_ascii_lowercase().as_str() {
            "on" | "1" | "true" | "yes" => Ok(true),
            "off" | "0" | "false" | "no" => Ok(false),
            _ => Err("expected a boolean"),
        };
        match key.to_ascii_lowercase().as_str() {
            "antispam" => limits.anti_spam = boolean()?,
            "logcommands" => limits.log_commands = boolean()?,
            "packetspamlimit" => limits.packet_spam_limit = number()?,
            "chatspamlimit" => limits.chat_spam_limit = number()?,
            "messageratelimit" => limits.message_rate_limit = number()?,
            "messagespamkick" => limits.message_spam_kick = number()?,
            "interactratewindow" => limits.interact_rate_window = number()?,
            "interactratelimit" => limits.interact_rate_limit = number()?,
            "interactratekick" => limits.interact_rate_kick = number()?,
            _ => return Err("unknown setting"),
        }
        drop(limits);
        self.persist_quiet();
        Ok(())
    }

    pub(crate) fn filter_chat(
        &self,
        uuid: &str,
        is_admin: bool,
        message: &str,
        now: Instant,
    ) -> ChatDecision {
        let limits = self.limits();
        if is_admin || !limits.anti_spam {
            return ChatDecision::Allow;
        }
        let interval = Duration::from_secs(limits.message_rate_limit.into());
        let duplicate = Duration::from_secs(10);
        let mut history = self.last_messages.write();
        history.retain(|_, v| now.saturating_duration_since(v.sent) < interval.max(duplicate));
        if let Some(previous) = history.get_mut(uuid) {
            let elapsed = now.saturating_duration_since(previous.sent);
            if elapsed < interval {
                previous.violations = previous.violations.saturating_add(1);
                let warning = format!(
                    "[scarlet]You may only send messages every {} seconds.",
                    limits.message_rate_limit
                );
                return if limits.message_spam_kick != 0
                    && previous.violations >= limits.message_spam_kick
                {
                    ChatDecision::Kick(warning)
                } else {
                    ChatDecision::Suppress(warning)
                };
            }
            previous.violations = 0;
            if elapsed < duplicate && previous.content == message {
                return ChatDecision::Suppress(
                    "[scarlet]You may not send the same message twice.".into(),
                );
            }
        }
        history.insert(
            uuid.to_owned(),
            LastMessage {
                sent: now,
                content: message.to_owned(),
                violations: 0,
            },
        );
        ChatDecision::Allow
    }

    /// Automatic flood bans last until removed or the process exits. Keep
    /// durable bans explicitly added by an operator in their existing file.
    pub(crate) fn blacklist_flood(&self, ip: &str) {
        self.flood_ips.insert(ip.to_owned());
    }
}

#[test]
fn flood_bans_are_process_local_but_rate_settings_and_operator_bans_persist() {
    use super::{ActionType, PlayerAction};
    let path = std::env::temp_dir().join(format!("oxide-limits-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let admin = Administration::with_file(path.clone());
    admin.add_dos_ban("10.1.0.1");
    admin.blacklist_flood("10.1.0.2");
    assert_eq!(admin.dos_banned_ips_list(), ["10.1.0.1", "10.1.0.2"]);
    assert!(admin.is_banned("10.1.0.2", "u"));
    assert!(admin.set_limit("antiSpam", "perhaps").is_err());
    assert!(admin.set_limit("chatSpamLimit", "2147483648").is_err());
    assert!(admin.set_limit("messageRateLimit", "-5").is_err());
    assert_eq!(admin.limits(), Limits::default());
    for (name, value) in [
        ("interactRateWindow", "12"),
        ("interactRateLimit", "1"),
        ("interactRateKick", "2"),
        ("packetSpamLimit", "0"),
        ("messageRateLimit", "3"),
        ("messageSpamKick", "0"),
        ("chatSpamLimit", "5"),
        ("logCommands", "off"),
    ] {
        admin.set_limit(name, value).unwrap();
    }
    let reloaded = Administration::with_file(path.clone());
    assert_eq!(reloaded.dos_banned_ips_list(), ["10.1.0.1"]);
    assert_eq!(reloaded.limits(), admin.limits());
    assert!(admin.remove_dos_ban("10.1.0.2"));
    let action = PlayerAction::new("u".into(), false, ActionType::Configure);
    assert!(reloaded.allow_action(&action));
    assert!(!reloaded.allow_action(&action));
    assert!(reloaded.take_pending_warning("u"));
    assert!(!reloaded.allow_action(&action));
    assert!(reloaded.take_pending_kick("u").is_some());
    reloaded.set_limit("ANTISPAM", "off").unwrap();
    assert!(reloaded.allow_action(&action));
    let _ = std::fs::remove_file(path);
}

#[test]
fn messages_reset_at_the_cooldown_boundary_and_duplicate_detection_lasts_ten_seconds() {
    let path = std::env::temp_dir().join(format!("oxide-filter-{}.json", std::process::id()));
    let admin = Administration::with_file(path.clone());
    admin.set_limit("messageRateLimit", "3").unwrap();
    let then = Instant::now();
    let check =
        |millis, msg| admin.filter_chat("device", false, msg, then + Duration::from_millis(millis));
    assert_eq!(check(0, "first"), ChatDecision::Allow);
    assert!(matches!(check(2999, "second"), ChatDecision::Suppress(s) if s.contains("3 seconds")));
    assert_eq!(check(3000, "second"), ChatDecision::Allow);
    assert!(matches!(check(12999, "second"), ChatDecision::Suppress(s) if s.contains("twice")));
    assert_eq!(check(13000, "second"), ChatDecision::Allow);
    assert_eq!(
        admin.filter_chat("another", false, "second", then),
        ChatDecision::Allow
    );
    let _ = std::fs::remove_file(path);
}
