//! Preserve the order of the live player group for console commands.
//! The public UUID registry still exposes one confirmed owner per UUID.
use super::{display, Administration, ConnectedPlayer};
use crate::engine::arc_text::same_name;
use std::collections::HashMap;

impl Administration {
    pub fn register_connection(&self, player: ConnectedPlayer) {
        let mut order = self.roster.write();
        let uuid = player.uuid.clone();
        let id = player.player_id;
        if let Some(old) = self.connected_players.insert(uuid.clone(), player) {
            if old.player_id == id {
                return;
            }
            remove(&mut order, &uuid);
        }
        order.push(uuid);
    }

    pub fn unregister_connection(&self, uuid: &str) {
        self.remove_from_roster(uuid, None);
    }

    pub(crate) fn unregister_session(&self, uuid: &str, id: i32) {
        self.remove_from_roster(uuid, Some(id));
    }

    fn remove_from_roster(&self, uuid: &str, id: Option<i32>) {
        let mut order = self.roster.write();
        if self
            .connected_players
            .remove_if(uuid, |_, player| id.is_none_or(|id| id == player.player_id))
            .is_some()
        {
            remove(&mut order, uuid);
        }
    }

    pub fn clear_connections(&self) {
        let mut order = self.roster.write();
        self.connected_players.clear();
        order.clear();
    }

    /// The console follows the group. Keep the public alphabetic snapshot
    /// for the dashboard and callers of connected_players_list.
    pub(crate) fn console_players(&self) -> Vec<ConnectedPlayer> {
        let order = self.roster.read();
        let slots: HashMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(i, uuid)| (uuid, i))
            .collect();
        let mut players: Vec<_> = self
            .connected_players
            .iter()
            .map(|entry| entry.value().clone())
            .collect();
        players.sort_by_key(|p| {
            (
                slots.get(&p.uuid).copied().unwrap_or(usize::MAX),
                p.player_id,
            )
        });
        players
    }

    pub fn find_connected_by_name(&self, name: &str) -> Option<ConnectedPlayer> {
        by_plain_name(self.console_players(), name)
    }

    pub(crate) fn named_ban(&self, name: &str) -> Option<ConnectedPlayer> {
        let players = self.console_players();
        if let Some(actor) = players.iter().find(|p| same_name(&p.name, name)) {
            return Some(actor.clone());
        }
        // Preserve the previous spelling without a color prefix.
        by_plain_name(players, name)
    }
}

fn by_plain_name(players: Vec<ConnectedPlayer>, name: &str) -> Option<ConnectedPlayer> {
    let wanted = display::strip_colors(name);
    players
        .into_iter()
        .find(|p| same_name(&display::strip_colors(&p.name), &wanted))
}

fn remove(order: &mut Vec<String>, uuid: &str) {
    if let Some(index) = order.iter().position(|id| id == uuid) {
        order.swap_remove(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_targets_follow_confirmation_swap_removal_and_device_handoff() {
        let admin = Administration::new();
        let enter = |id: i32, name: &str, uuid: &str| {
            admin.register_connection(ConnectedPlayer {
                uuid: uuid.into(),
                name: name.into(),
                ip: "127.0.0.1".into(),
                player_id: id,
                unit_id: id + 10,
            });
        };
        let ids = || {
            admin
                .console_players()
                .iter()
                .map(|p| p.player_id)
                .collect::<Vec<_>>()
        };
        let ban = |name| admin.named_ban(name).unwrap().player_id;
        enter(5, "[red]Iris", "first");
        enter(4, "Iris", "second");
        enter(3, "iris", "third");
        enter(1, "IrIs", "last");
        enter(4, "Iris", "second");
        assert_eq!(ids(), [5, 4, 3, 1]);
        assert_eq!(admin.find_connected_by_name("ırİs").unwrap().player_id, 5);
        assert_eq!(ban("ırİs"), 4);
        assert_eq!(ban("[red]iris"), 5);
        admin.unregister_session("second", 4);
        assert_eq!(ids(), [5, 1, 3]);
        assert_eq!(ban("ırİs"), 1);
        enter(7, "Iris", "last");
        admin.unregister_session("last", 1);
        assert_eq!(ids(), [5, 3, 7]);
        assert_eq!(ban("ırİs"), 3);
        admin.unregister_connection("last");
        admin.unregister_connection("third");
        assert_eq!(ban("iris"), 5);
        admin.clear_connections();
        assert!(admin.named_ban("iris").is_none());
    }
}
