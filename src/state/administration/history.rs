//! Administrative join records. The live roster is separate, so refreshes,
//! team switches and changes of controlled unit never count as new joins.
use super::{display::strip_colors, Administration};
use crate::compat_target::SimulationVersion;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PlayerRecord {
    pub last_name: String,
    pub last_ip: String,
    pub names: Vec<String>,
    pub ips: Vec<String>,
    pub times_joined: i32,
    pub times_kicked: i32,
    #[serde(skip)]
    pub locale: String,
    #[serde(skip)]
    pub mobile: bool,
    #[serde(skip)]
    pub custom: bool,
}

impl PlayerRecord {
    fn joined(&mut self, ip: &str, name: &str, version: SimulationVersion) {
        self.last_name = name.to_owned();
        self.last_ip = ip.to_owned();
        self.times_joined = self.times_joined.saturating_add(1);
        if !self.names.contains(&self.last_name) {
            self.names.push(self.last_name.clone());
        }
        if version == SimulationVersion::Current && self.names.len() > 100 {
            self.names.drain(..self.names.len() - 100);
        }
        if !self.ips.contains(&self.last_ip) {
            self.ips.push(self.last_ip.clone());
        }
    }

    pub fn plain_name(&self) -> String {
        strip_colors(&self.last_name)
    }

    fn lookup(&self, id: &str, query: &str) -> bool {
        id == query
            || self.ips.iter().any(|x| x == query)
            || crate::engine::arc_text::same_name(&self.last_name, query)
            || self.names.iter().any(|name| name == query)
            || strip_colors(&self.plain_name()) == query
    }

    fn search(&self, query: &str, lowercase: &str) -> bool {
        self.names.iter().any(|name| {
            name.to_lowercase().contains(lowercase)
                || strip_colors(name)
                    .trim_matches(|c| c <= ' ')
                    .to_lowercase()
                    .contains(query)
        })
    }
}

pub(crate) struct Platform<'a> {
    pub locale: &'a str,
    pub mobile: bool,
    pub custom: bool,
}

impl Administration {
    pub(crate) fn remember_request(&self, uuid: &str, name: &str) {
        let mut history = self.player_info.write();
        let record = history.entry(uuid.to_owned()).or_default();
        if record.last_name != name {
            record.last_name = name.to_owned();
            drop(history);
            self.persist_quiet();
        }
    }

    #[cfg(test)]
    pub(crate) fn player_joined(
        &self,
        uuid: &str,
        ip: &str,
        name: &str,
        locale: &str,
        mobile: bool,
        version: SimulationVersion,
    ) {
        self.record_handshake(
            uuid,
            ip,
            name,
            version,
            Some(Platform {
                locale,
                mobile,
                custom: false,
            }),
        );
    }

    pub(crate) fn record_handshake(
        &self,
        uuid: &str,
        ip: &str,
        name: &str,
        version: SimulationVersion,
        platform: Option<Platform<'_>>,
    ) {
        {
            let mut history = self.player_info.write();
            let record = history.entry(uuid.to_owned()).or_default();
            record.joined(ip, name, version);
            if let Some(platform) = platform {
                record.locale = platform.locale.to_owned();
                record.mobile = platform.mobile;
                record.custom = platform.custom;
            }
        }
        self.persist_quiet();
    }

    pub(crate) fn player_record(&self, uuid: &str) -> Option<PlayerRecord> {
        self.player_info.read().get(uuid).cloned()
    }

    pub(crate) fn player_lookup(&self, query: &str, partial: bool) -> Vec<(String, PlayerRecord)> {
        let lowercase = query.to_lowercase();
        self.player_info
            .read()
            .iter()
            .filter(|(id, record)| {
                if partial {
                    record.search(query, &lowercase)
                } else {
                    record.lookup(id, query)
                }
            })
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect()
    }

    /// Console pardon affects only the latest address and the UUID clock.
    pub(crate) fn pardon_kick(&self, uuid: &str) -> bool {
        let Some(record) = self.player_record(uuid) else {
            return false;
        };
        self.last_kicked.remove(uuid);
        self.kicked_ips.remove(&record.last_ip);
        self.persist_quiet();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{codec::Writes, decoders::write_trace_info};
    use std::time::Duration;

    fn strings(out: &mut Vec<u8>, items: &[String]) {
        out.write_i(items.len() as i32).unwrap();
        for item in items {
            out.write_utf(item).unwrap();
        }
    }

    #[test]
    fn player_history_queries_and_privileged_trace_match_across_renames_and_restarts() {
        for version in [SimulationVersion::Current, SimulationVersion::Previous] {
            let path = super::super::tests::temp_file("join-records");
            let admin = Administration::with_file(path.clone());
            let mut fixture = Vec::new();
            let mut joins = Vec::new();
            for step in 0..118 {
                joins.push((
                    "pilot",
                    format!("192.0.2.{}", step % 17 + 1),
                    format!("Pilot {step}"),
                ));
            }
            for (id, ip, name) in [
                ("pilot", "192.0.2.1", "Pilot 117"),
                ("builder", "192.0.2.1", "High Road"),
                ("builder", "192.0.2.5", "[green]Alpha βeta"),
                ("builder", "192.0.2.6", "High Road"),
                ("trader", "198.51.100.1", "[[red]blue]Nova"),
                ("trader", "198.51.100.1", "[BLUE]Ámbar😸"),
                ("trader", "198.51.100.2", "[red]North[] Star"),
                ("pilot", "192.0.2.18", "North Star"),
                ("miner", "203.0.113.1", "[red]North[] Star"),
            ] {
                joins.push((id, ip.to_owned(), name.to_owned()));
            }
            fixture.write_i(joins.len() as i32).unwrap();
            for (id, ip, name) in joins {
                for s in [id, &ip, &name] {
                    fixture.write_utf(s).unwrap();
                }
                admin.player_joined(id, &ip, &name, "es", id != "miner", version);
            }
            let kicks = [
                ("pilot", 300),
                ("builder", 40),
                ("pilot", 2),
                ("builder", 1),
            ];
            fixture.write_i(kicks.len() as i32).unwrap();
            for (id, seconds) in kicks {
                let record = admin.player_record(id).unwrap();
                fixture.write_utf(id).unwrap();
                fixture.write_i(seconds as i32).unwrap();
                admin.handle_kicked(id, &record.last_ip, Duration::from_secs(seconds));
            }
            let ids = ["pilot", "builder", "trader", "miner"];
            fixture.write_i(ids.len() as i32).unwrap();
            for id in ids {
                let record = admin.player_record(id).unwrap();
                for value in [id, &record.last_ip, &record.last_name, &record.plain_name()] {
                    fixture.write_utf(value).unwrap();
                }
                strings(&mut fixture, &record.ips);
                strings(&mut fixture, &record.names);
                let mut trace = Vec::new();
                write_trace_info(&mut trace, &record.last_ip, id, &record).unwrap();
                fixture.write_i(trace.len() as i32).unwrap();
                fixture.extend(trace);
            }
            let reloaded = Administration::with_file(path.clone());
            let pilot = reloaded.player_record("pilot").unwrap();
            assert_eq!(
                pilot.names.len(),
                if version == SimulationVersion::Current {
                    100
                } else {
                    119
                }
            );
            assert_eq!(
                (pilot.times_joined, pilot.times_kicked, pilot.ips.len()),
                (120, 2, 18)
            );
            assert!(!pilot.mobile && pilot.locale.is_empty());
            assert!(reloaded
                .kick_time("pilot", "192.0.2.30")
                .is_some_and(|t| t.saturating_duration_since(std::time::Instant::now())
                    > Duration::from_secs(200)));
            let queries = [
                "pilot",
                "Pilot 0",
                "PILOT 0",
                "Pilot 12",
                "Pilot 19",
                "Pilot 50",
                "Pilot 117",
                "192.0.2.1",
                "192.0.2.17",
                "198.51.100.2",
                "192.0.2.55",
                "builder",
                "High Road",
                "hIgH rOaD",
                "road",
                "Green",
                "Alpha βeta",
                "alpha βETA",
                "α",
                "star",
                "north star",
                "North Star",
                "[red]North[] Star",
                "north",
                "novA",
                "Ámbar",
                "😸",
                "Unknown",
                "miner",
                "[BLUE]Ámbar😸",
            ];
            fixture.write_i(queries.len() as i32).unwrap();
            for query in queries {
                fixture.write_utf(query).unwrap();
                for partial in [false, true] {
                    let found = reloaded
                        .player_lookup(query, partial)
                        .into_iter()
                        .map(|(id, _)| id)
                        .collect::<Vec<_>>();
                    strings(&mut fixture, &found);
                }
            }
            assert_eq!(reloaded.player_lookup("North Star", false).len(), 3);
            assert_eq!(reloaded.player_lookup("192.0.2.1", false).len(), 2);
            assert_eq!(reloaded.player_lookup("ROAD", true).len(), 1);
            assert!(
                reloaded.player_lookup("Pilot 0", false).is_empty()
                    == (version == SimulationVersion::Current)
            );
            // Address bans follow every previous holder. Undoing an ID
            // ban clears the addresses used by that player only.
            let actions = [
                (0, "192.0.2.1"),
                (0, "192.0.2.2"),
                (1, "pilot"),
                (2, "trader"),
                (3, "198.51.100.1"),
                (3, "192.0.2.1"),
                (0, "2001:db8::1"),
                (3, "2001:db8::1"),
            ];
            fixture.write_i(actions.len() as i32).unwrap();
            for (action, target) in actions {
                fixture.write_b(action).unwrap();
                fixture.write_utf(target).unwrap();
                match action {
                    0 => reloaded.ban_ip(target),
                    1 => assert!(reloaded.pardon_uuid(target)),
                    2 => reloaded.ban_uuid(target),
                    _ => assert!(reloaded.pardon_ip(target)),
                }
                let saved = Administration::with_file(path.clone());
                strings(&mut fixture, &saved.banned_uuids_list());
                strings(&mut fixture, &saved.banned_ips_list());
                for ip in ["192.0.2.18", "198.51.100.2", "203.0.113.1", "2001:db8::1"] {
                    fixture.write_bool(saved.is_banned(ip, "other")).unwrap();
                }
            }
            assert!(
                reloaded.banned_uuids_list().is_empty() && reloaded.banned_ips_list().is_empty()
            );
            let now = std::time::Instant::now();
            for i in 0..12 {
                let id = format!("peer-{i}");
                fixture
                    .write_bool(reloaded.check_uuid_changes("198.51.100.23", &id, now))
                    .unwrap();
            }
            if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
                std::fs::write(
                    std::path::PathBuf::from(dir).join(format!("players-{}.bin", version.name())),
                    fixture,
                )
                .unwrap();
            }
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn early_ban_holds_address_only_and_cannot_shorten_a_voted_kick() {
        let path = super::super::tests::temp_file("address-only");
        let ip = "192.0.2.7";
        let admin = Administration::with_file(path.clone());
        admin.kick_address(ip, Duration::from_secs(35));
        assert!(admin.player_record("candidate").is_none());
        assert!(admin.kick_time("candidate", ip).is_some());
        assert!(admin.kick_time("candidate", "192.0.2.8").is_none());
        admin.handle_kicked("voted", ip, Duration::from_secs(3600));
        admin.kick_address(ip, Duration::from_secs(30));
        let admin = Administration::with_file(path.clone());
        assert!(
            admin
                .kick_time("candidate", ip)
                .unwrap()
                .saturating_duration_since(std::time::Instant::now())
                > Duration::from_secs(3500)
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn concurrent_registrations_survive_restart_and_shorter_kicks_keep_both_clocks() {
        let path = super::super::tests::temp_file("shared-joins");
        let admin = Administration::with_file(path.clone());
        std::thread::scope(|scope| {
            for index in 0..12 {
                let admin = admin.clone();
                scope.spawn(move || {
                    let id = format!("player{index}");
                    admin.player_joined(
                        &id,
                        "192.0.2.44",
                        "Test",
                        "en",
                        false,
                        SimulationVersion::Current,
                    );
                    admin.handle_kicked(&id, "192.0.2.44", Duration::from_secs(60 + index));
                });
            }
        });
        let stored = Administration::with_file(path.clone());
        assert_eq!(stored.player_lookup("Test", false).len(), 12);
        for index in 0..12 {
            let id = format!("player{index}");
            assert_eq!(stored.player_record(&id).unwrap().times_kicked, 1);
            assert!(stored.kick_time(&id, "192.0.2.55").is_some());
        }
        assert!(stored.pardon_kick("player0"));
        assert!(stored.kick_time("player0", "192.0.2.44").is_none());
        assert!(stored.kick_time("player1", "192.0.2.44").is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        std::fs::remove_file(path).unwrap();
    }
}
