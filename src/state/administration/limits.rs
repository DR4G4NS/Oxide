//! Headless server flood controls. Packet counters belong to a connection.
//! The ordinary and team chat filter follows a UUID across reconnects.
use super::Administration;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Limits {
    pub anti_spam: bool,
    pub uuid_change_limit: u32,
    pub uuid_change_time_period: u32,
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
            uuid_change_limit: 10,
            uuid_change_time_period: 3,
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
    pub(crate) fn entries(self) -> [(&'static str, String); 11] {
        [
            ("antiSpam", self.anti_spam.to_string()),
            ("uuidChangeLimit", self.uuid_change_limit.to_string()),
            (
                "uuidChangeTimePeriod",
                self.uuid_change_time_period.to_string(),
            ),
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

/// The address history is local to a process. Only a resulting ban persists.
#[derive(Default)]
pub(super) struct AddressWindows {
    clients: HashMap<String, (Instant, HashSet<String>)>,
    last_sweep: Option<Instant>,
}

impl Administration {
    pub(crate) fn check_uuid_changes(&self, ip: &str, uuid: &str, now: Instant) -> bool {
        let policy = self.limits();
        if policy.uuid_change_limit <= 1 {
            return false;
        }
        let period = Duration::from_secs(u64::from(policy.uuid_change_time_period) * 3600);
        let mut windows = self.address_windows.lock();
        if windows
            .last_sweep
            .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(60))
        {
            windows
                .clients
                .retain(|_, (first, _)| now.saturating_duration_since(*first) <= period);
            windows.last_sweep = Some(now);
        }
        let (start, ids) = windows
            .clients
            .entry(ip.into())
            .or_insert_with(|| (now, HashSet::new()));
        if now.saturating_duration_since(*start) > period {
            *start = now;
            ids.clear();
        }
        ids.insert(uuid.to_owned());
        let banned = ids.len() > policy.uuid_change_limit as usize;
        drop(windows);
        if banned {
            self.ban_ip(ip);
        }
        banned
    }

    pub(crate) fn limits(&self) -> Limits {
        *self.limits.read()
    }

    pub(crate) fn limits_default(key: &str) -> Option<String> {
        Limits::default()
            .entries()
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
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
            "uuidchangelimit" => limits.uuid_change_limit = number()?,
            "uuidchangetimeperiod" => limits.uuid_change_time_period = number()?,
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

#[test]
fn distinct_client_limit_counts_reconnects_once_and_expires_after_the_configured_hour() {
    let path = super::tests::temp_file("address-ids");
    let admin = Administration::with_file(path.clone());
    let now = Instant::now();
    let ip = "203.0.113.5";
    admin.set_limit("uuidChangeLimit", "2").unwrap();
    admin.set_limit("uuidChangeTimePeriod", "1").unwrap();
    for uuid in ["a", "b", "a", "b"] {
        assert!(!admin.check_uuid_changes(ip, uuid, now));
    }
    assert!(!admin.check_uuid_changes("203.0.113.6", "c", now));
    let after = now + Duration::from_secs(3601);
    assert!(!admin.check_uuid_changes(ip, "c", after));
    assert!(!admin.check_uuid_changes(ip, "d", after));
    assert!(admin.check_uuid_changes(ip, "e", after + Duration::from_secs(3600)));
    let restored = Administration::with_file(path.clone());
    assert!(restored.is_banned(ip, "other"));
    assert_eq!(restored.limits(), admin.limits());
    assert!(restored.pardon_ip(ip));
    assert!(!restored.check_uuid_changes(ip, "z", now));
    for limit in ["0", "1"] {
        restored.set_limit("uuidChangeLimit", limit).unwrap();
        for uuid in ["a", "b", "c"] {
            assert!(!restored.check_uuid_changes(ip, uuid, now));
        }
    }
    std::fs::remove_file(path).unwrap();
}
