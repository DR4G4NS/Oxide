//! Bind administrative grants and allowlist entries to the client identifier
//! used on this server. Persist only its fingerprint. Neither player searches
//! nor the admin trace packet expose this identifier.

use super::Administration;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ClientKey([u8; 32]);

impl ClientKey {
    pub(crate) fn new(usid: &str) -> Self {
        Self(Sha256::digest(usid.as_bytes()).into())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Identities {
    last: BTreeMap<String, ClientKey>,
    admin: BTreeMap<String, ClientKey>,
    allowed: BTreeMap<String, ClientKey>,
    relaxed: bool,
    #[serde(skip)]
    online: BTreeMap<i32, (String, ClientKey)>,
}

impl Identities {
    pub(super) fn restore(&mut self, mut stored: Self) {
        stored.online = std::mem::take(&mut self.online);
        *self = stored;
    }

    // Connection IDs are arbitrary. During a relaxed reconnect the old TCP
    // task can retain a reservation after its replacement has confirmed.
    fn current(&self, uuid: &str, confirmed: Option<i32>) -> Option<ClientKey> {
        if let Some(id) = confirmed {
            return self
                .online
                .get(&id)
                .filter(|(name, _)| name == uuid)
                .map(|(_, key)| *key);
        }
        self.online
            .values()
            .find(|(id, _)| id == uuid)
            .map(|(_, key)| *key)
    }

    fn grant(&mut self, uuid: &str, admin: bool, confirmed: Option<i32>) -> bool {
        let Some(key) = self
            .current(uuid, confirmed)
            .or_else(|| self.last.get(uuid).copied())
        else {
            return false;
        };
        let grants = if admin {
            &mut self.admin
        } else {
            &mut self.allowed
        };
        grants.insert(uuid.to_owned(), key) != Some(key)
    }
}

/// Holds a slot from the start of world streaming until the socket is gone.
/// In particular a disconnect before ConnectConfirm must free the slot.
pub(crate) struct ClientLogin {
    admin: Administration,
    id: i32,
    uuid: String,
    key: ClientKey,
    joined: bool,
    confirmed: Option<Arc<AtomicU32>>,
}

impl ClientLogin {
    /// Discovery, the console and the dashboard count players after
    /// ConnectConfirm. A world refresh may confirm the same player again.
    pub(crate) fn confirm(
        &mut self,
        count: &Arc<AtomicU32>,
        name: &str,
        ip: &str,
        unit_id: i32,
    ) -> bool {
        let first = !self.joined;
        self.joined = true;
        if self.confirmed.is_none() {
            count.fetch_add(1, Ordering::Relaxed);
            self.confirmed = Some(count.clone());
        }
        self.admin.register_connection(super::ConnectedPlayer {
            uuid: self.uuid.clone(),
            name: name.to_owned(),
            ip: ip.to_owned(),
            player_id: self.id,
            unit_id,
        });
        first
    }

    /// Leave the old roster while retaining the same authenticated socket.
    /// Confirming a new map must not repeat the login announcement.
    pub(crate) fn begin_reload(&mut self) {
        if let Some(count) = self.confirmed.take() {
            count.fetch_sub(1, Ordering::Relaxed);
            self.admin.unregister_session(&self.uuid, self.id);
        }
    }

    pub(crate) fn is_admin(&self) -> bool {
        self.admin.admin_for_client(&self.uuid, self.key)
    }
}

impl Drop for ClientLogin {
    fn drop(&mut self) {
        if let Some(count) = self.confirmed.take() {
            count.fetch_sub(1, Ordering::Relaxed);
        }
        self.admin.identities.write().online.remove(&self.id);
        self.admin.unregister_session(&self.uuid, self.id);
    }
}

impl Administration {
    pub(crate) fn unregister_session(&self, uuid: &str, id: i32) {
        self.connected_players
            .remove_if(uuid, |_, player| player.player_id == id);
    }

    pub fn strict_connections(&self) -> bool {
        !self.identities.read().relaxed
    }

    pub fn set_strict_connections(&self, strict: bool) {
        self.identities.write().relaxed = !strict;
        self.persist_quiet();
    }

    pub(crate) fn admin_for_client(&self, uuid: &str, key: ClientKey) -> bool {
        let identities = self.identities.read();
        self.is_admin(uuid) && identities.admin.get(uuid).is_none_or(|id| *id == key)
    }

    /// Admin requests address a live entity. Two admitted connections can
    /// share a UUID when strict mode is off. Check the named session.
    pub(crate) fn session_admin(&self, id: i32, uuid: &str) -> bool {
        let identities = self.identities.read();
        identities.online.get(&id).is_some_and(|(name, key)| {
            name == uuid
                && self.is_admin(uuid)
                && identities
                    .admin
                    .get(uuid)
                    .is_none_or(|granted| granted == key)
        })
    }

    fn confirmed_id(&self, uuid: &str) -> Option<i32> {
        self.connected_players.get(uuid).map(|p| p.player_id)
    }

    pub fn connected_admin(&self, uuid: &str) -> bool {
        let identities = self.identities.read();
        self.is_admin(uuid)
            && identities
                .current(uuid, self.confirmed_id(uuid))
                .is_none_or(|key| identities.admin.get(uuid).is_none_or(|id| *id == key))
    }

    pub(crate) fn client_at_limit(&self, current: u32, uuid: &str, key: ClientKey) -> bool {
        let limit = self.get_player_limit();
        limit > 0 && current >= limit && !self.admin_for_client(uuid, key)
    }

    pub(crate) fn allowed_client(&self, uuid: &str, key: ClientKey) -> bool {
        if !self.is_whitelist_enabled() {
            return true;
        }
        let mut identities = self.identities.write();
        if self.whitelist.contains(uuid) {
            return identities.allowed.get(uuid).is_none_or(|id| *id == key);
        }
        // Remember a pending request for a subsequent 'whitelist add' by
        // UUID. A failed request cannot replace an existing role binding.
        if identities.last.insert(uuid.to_string(), key) != Some(key) {
            drop(identities);
            self.persist_quiet();
        }
        false
    }

    /// Strict names and IDs are checked before validating the protocol
    /// build. Repeat the reservation atomically when admitting the player.
    pub(crate) fn login_reserved(&self, uuid: &str, key: ClientKey) -> bool {
        self.identities
            .read()
            .online
            .values()
            .any(|(other, token)| other == uuid || *token == key)
    }

    pub(crate) fn begin_login(&self, id: i32, uuid: &str, key: ClientKey) -> Option<ClientLogin> {
        let mut identities = self.identities.write();
        if identities.online.contains_key(&id)
            || (!identities.relaxed
                && identities
                    .online
                    .values()
                    .any(|(other, token)| other == uuid || *token == key))
        {
            return None;
        }
        // Old Oxide files and grants issued before the first connection have
        // UUIDs only. Bind them on the first successful admission.
        if self.is_admin(uuid) {
            identities.admin.entry(uuid.to_owned()).or_insert(key);
        }
        if self.whitelist.contains(uuid) {
            let saved = identities.allowed.entry(uuid.to_owned()).or_insert(key);
            if self.is_whitelist_enabled() && *saved != key {
                return None;
            }
        }
        identities.last.insert(uuid.to_string(), key);
        identities.online.insert(id, (uuid.to_string(), key));
        Some(ClientLogin {
            admin: self.clone(),
            id,
            uuid: uuid.to_string(),
            key,
            joined: false,
            confirmed: None,
        })
    }

    pub(super) fn update_membership(&self, uuid: &str, admin: bool, add: bool) -> bool {
        let ids = if admin { &self.admins } else { &self.whitelist };
        let mut identities = self.identities.write();
        if add {
            let rebound = identities.grant(uuid, admin, self.confirmed_id(uuid));
            ids.insert(uuid.to_owned()) || rebound
        } else {
            if admin {
                identities.admin.remove(uuid);
            } else {
                identities.allowed.remove(uuid);
            }
            ids.remove(uuid).is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::temp_file;
    use super::*;

    #[test]
    fn pending_world_loads_and_repeated_confirms_do_not_inflate_the_roster() {
        let path = temp_file("confirmed");
        let admin = Administration::with_file(path.clone());
        let count = Arc::new(AtomicU32::new(0));
        let key = ClientKey::new("device");
        let blocked = admin.begin_login(1, "A", key).unwrap();
        drop(blocked);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        let mut a = admin.begin_login(2, "A", key).unwrap();
        let mut b = admin.begin_login(3, "B", ClientKey::new("second")).unwrap();
        assert!(admin.connected_players_list().is_empty());
        assert!(a.confirm(&count, "Alpha", "127.0.0.1", 1));
        assert!(!a.confirm(&count, "Alpha", "127.0.0.1", 3));
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(admin.find_connected_by_uuid("A").unwrap().unit_id, 3);
        a.begin_reload();
        a.begin_reload();
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert!(admin.connected_players_list().is_empty());
        assert!(!a.confirm(&count, "Alpha", "127.0.0.1", 4));
        assert_eq!(admin.find_connected_by_uuid("A").unwrap().unit_id, 4);
        b.confirm(&count, "Beta", "127.0.0.2", 2);
        assert_eq!(count.load(Ordering::Relaxed), 2);
        drop(b);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(admin.find_connected_by_uuid("B").is_none());
        drop(a);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert!(admin.connected_players_list().is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn delayed_logout_cannot_unregister_the_replacement_client() {
        let path = temp_file("rejoin");
        let admin = Administration::with_file(path.clone());
        admin.set_strict_connections(false);
        let count = Arc::new(AtomicU32::new(0));
        let key = ClientKey::new("device");
        let mut old = admin.begin_login(12, "A", key).unwrap();
        old.confirm(&count, "Old", "127.0.0.1", 7);
        let mut new = admin.begin_login(34, "A", key).unwrap();
        new.confirm(&count, "New", "127.0.0.1", 9);
        admin.unregister_session("A", 12);
        drop(old);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(admin.find_connected_by_uuid("A").unwrap().player_id, 34);
        drop(new);
        assert!(admin.connected_players_list().is_empty());
        assert_eq!(count.load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reconnect_grants_use_the_confirmed_session_even_before_the_old_socket_exits() {
        let path = temp_file("handoff-grants");
        let admin = Administration::with_file(path.clone());
        admin.set_strict_connections(false);
        let count = Arc::new(AtomicU32::new(0));
        let first = ClientKey::new("first");
        let second = ClientKey::new("second");
        let mut transitions = Vec::new();
        for (old_id, new_id) in [(6, 13), (15, 1)] {
            let mut old = admin.begin_login(old_id, "A", first).unwrap();
            old.confirm(&count, "Old", "127.0.0.1", 7);
            assert!(admin.add_admin("A"));
            let mut replacement = admin.begin_login(new_id, "A", second).unwrap();
            assert!(admin.connected_admin("A"));
            admin.unregister_session("A", old_id);
            replacement.confirm(&count, "New", "127.0.0.1", 9);
            assert!(!admin.connected_admin("A"));
            assert!(!admin.session_admin(new_id, "A"));
            for id in [old_id, new_id] {
                transitions.push(u8::from(admin.session_admin(id, "A")));
            }
            assert!(admin.add_admin("A"));
            assert!(admin.whitelist_add("A"));
            assert!(admin.connected_admin("A"));
            assert!(admin.session_admin(new_id, "A"));
            assert!(!admin.session_admin(new_id, "B"));
            assert!(!admin.session_admin(old_id, "A"));
            assert!(!admin.session_admin(999, "A"));
            admin.set_whitelist_enabled(true);
            drop(old);
            assert_eq!(count.load(Ordering::Relaxed), 1);
            assert!(admin.connected_admin("A"));
            assert!(admin.allowed_client("A", second));
            assert!(!admin.allowed_client("A", first));
            drop(replacement);
            assert!(!admin.session_admin(new_id, "A"));
            let restored = Administration::with_file(path.clone());
            assert!(restored.admin_for_client("A", second));
            assert!(!restored.admin_for_client("A", first));
            assert!(restored.allowed_client("A", second));
            assert!(!restored.allowed_client("A", first));
            for client in [first, second] {
                transitions.push(u8::from(restored.admin_for_client("A", client)));
                transitions.push(u8::from(restored.allowed_client("A", client)));
            }
            admin.set_whitelist_enabled(false);
            assert!(admin.whitelist_remove("A"));
            assert!(admin.remove_admin("A"));
        }
        if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
            std::fs::write(
                std::path::PathBuf::from(dir).join("handoff.bin"),
                transitions,
            )
            .unwrap();
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn membership_changes_bind_to_the_admitted_client_after_reload() {
        let path = temp_file("role-trace");
        let admin = Administration::with_file(path.clone());
        assert!(admin.strict_connections());
        for i in 0..12 {
            let uuid = format!("user-{i}");
            let key = ClientKey::new(&format!("example-device-{i}"));
            let login = admin.begin_login(500 + i, &uuid, key).unwrap();
            assert!(!login.is_admin());
            if i % 2 == 0 {
                assert!(admin.add_admin(&uuid));
            }
            if i % 3 != 0 {
                assert!(admin.whitelist_add(&uuid));
            }
            assert_eq!(login.is_admin(), i % 2 == 0);
        }
        admin.set_player_limit(10);
        let admin = Administration::with_file(path.clone());
        let mut bytes = Vec::new();
        for step in 0..4 {
            admin.set_whitelist_enabled(step == 1 || step == 2);
            for i in 0..12 {
                let uuid = format!("user-{i}");
                if step == 2 && i % 4 == 0 {
                    admin.remove_admin(&uuid);
                }
                if step == 2 && i % 4 == 1 {
                    admin.whitelist_remove(&uuid);
                }
                let authorized = i % 2 == 0 && !(step >= 2 && i % 4 == 0);
                for device in [i, 12 + i] {
                    let key = ClientKey::new(&format!("example-device-{device}"));
                    let granted = admin.admin_for_client(&uuid, key);
                    let allowed = admin.allowed_client(&uuid, key);
                    let capped = admin.client_at_limit(10, &uuid, key);
                    assert_eq!(granted, device == i && authorized);
                    assert_eq!(capped, !granted);
                    assert!(!admin.client_at_limit(9, &uuid, key));
                    assert_eq!(
                        allowed,
                        !admin.is_whitelist_enabled()
                            || (device == i && i % 3 != 0 && !(step == 2 && i % 4 == 1))
                    );
                    bytes.extend([u8::from(granted), u8::from(allowed), u8::from(capped)]);
                }
            }
        }
        assert_eq!(bytes.len(), 288);
        if let Some(dir) = std::env::var_os("OXIDE_ADMIN_FIXTURES") {
            std::fs::write(std::path::PathBuf::from(dir).join("roles.bin"), bytes).unwrap();
        }
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("example-device-"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_grants_bind_once_and_login_reservations_release_on_drop() {
        let path = temp_file("legacy-grant");
        std::fs::write(
            &path,
            br#"{"admins":["staff"],"whitelist":["staff"],"whitelist_enabled":true}"#,
        )
        .unwrap();
        let admin = Administration::with_file(path.clone());
        let original = ClientKey::new("original-test-client");
        let second = ClientKey::new("second-test-client");
        assert!(admin.allowed_client("staff", original));
        let first = admin.begin_login(500, "staff", original).unwrap();
        assert!(first.is_admin());
        assert!(admin.begin_login(501, "staff", original).is_none());
        assert!(admin.begin_login(501, "friend", original).is_none());
        assert!(admin.begin_login(502, "staff", second).is_none());
        admin.persist().unwrap();
        admin.load();
        assert!(admin.begin_login(501, "staff", original).is_none());
        drop(first);
        let admin = Administration::with_file(path.clone());
        assert!(admin.admin_for_client("staff", original));
        assert!(!admin.admin_for_client("staff", second));
        assert!(!admin.allowed_client("staff", second));
        assert!(!admin.allowed_client("friend", second));
        assert!(admin.whitelist_add("friend"));
        assert!(admin.allowed_client("friend", second));
        assert!(!admin.allowed_client("friend", original));
        let joined = admin.begin_login(503, "staff", original).unwrap();
        assert!(joined.is_admin());
        assert!(admin.remove_admin("staff"));
        assert!(!joined.is_admin());
        assert!(admin.add_admin("staff"));
        assert!(joined.is_admin());
        admin.set_strict_connections(false);
        let colleague = admin.begin_login(504, "friend", second).unwrap();
        assert!(!colleague.is_admin());
        assert!(!Administration::with_file(path.clone()).strict_connections());
        std::fs::remove_file(path).unwrap();
    }
}
