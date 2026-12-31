//! Vanilla login order following the player limit and mod compatibility
//! checks. Custom client builds still have to speak this server's protocol.
use super::{Administration, ClientKey, DynamicWorld, KickReason};
use crate::{
    compat_target::CURRENT_PROTOCOL_BUILD,
    network::packets::ConnectPacket,
    state::administration::{
        display::{display_name, strip_colors},
        Platform,
    },
};

/// Evaluate the unformatted name after the address and UUID checks.
/// Reaching a search limit rejects just this login without imposing
/// the ban cooldown on other users at the same address.
pub(super) fn ban_reason(
    admin: &Administration,
    ip: &str,
    connect: &ConnectPacket,
) -> Option<KickReason> {
    if !admin.is_banned(ip, &connect.uuid)
        && !admin.check_uuid_changes(ip, &connect.uuid, std::time::Instant::now())
    {
        match admin.check_name_ban(&connect.name) {
            Ok(false) => return None,
            Ok(true) => (),
            Err(message) => return Some(KickReason::Custom(message.into())),
        }
    }
    let reason = KickReason::Banned;
    admin.kick_address(ip, reason.cooldown());
    Some(reason)
}

fn duplicate_name_key(name: &str) -> String {
    crate::engine::arc_text::case_key(strip_colors(name).trim_matches(|ch| ch <= ' '))
}

/// A version mismatch reaches updatePlayerJoined. Earlier failures do not.
/// Keep live trace metadata separate when accounting for a rejected build.
pub(super) fn validate_login(
    world: &DynamicWorld,
    admin: &Administration,
    ip: &str,
    connect: &mut ConnectPacket,
    key: ClientKey,
    has_type: bool,
) -> Result<(), KickReason> {
    if !admin.allowed_client(&connect.uuid, key) {
        admin.remember_request(&connect.uuid, &connect.name);
        return Err(KickReason::Whitelist);
    }
    if !has_type {
        return Err(KickReason::TypeMismatch);
    }
    if !admin.allow_custom_clients() {
        if connect.version_type != "official" {
            return Err(KickReason::TypeMismatch);
        }
        if connect.version == -1 {
            return Err(KickReason::CustomClient);
        }
    }
    if admin.strict_connections() {
        let wanted = duplicate_name_key(&connect.name);
        if world
            .player_sessions
            .iter()
            .any(|s| duplicate_name_key(&s.name) == wanted)
        {
            return Err(KickReason::NameInUse);
        }
        if world.player_sessions.iter().any(|s| s.uuid == connect.uuid)
            || admin.login_reserved(&connect.uuid, key)
        {
            return Err(KickReason::IdInUse);
        }
    }
    connect.name = display_name(&connect.name);
    if connect.name.trim_matches(|ch| ch <= ' ').is_empty() {
        return Err(KickReason::NameEmpty);
    }
    if connect.version != CURRENT_PROTOCOL_BUILD && connect.version != -1 {
        admin.record_handshake(
            &connect.uuid,
            ip,
            &connect.name,
            world.game_state.simulation_version,
            None,
        );
        return Err(if connect.version > CURRENT_PROTOCOL_BUILD {
            KickReason::ServerOutdated
        } else {
            KickReason::ClientOutdated
        });
    }
    Ok(())
}

pub(super) fn admission_notice(reason: &KickReason) -> std::io::Result<Option<Vec<u8>>> {
    if *reason == KickReason::Whitelist {
        return crate::network::wire::encode::encode_info_message_frame(
            "You are not whitelisted here.",
        )
        .map(Some);
    }
    Ok(None)
}

pub(super) fn record_admitted_player(
    world: &DynamicWorld,
    admin: &Administration,
    ip: &str,
    c: &ConnectPacket,
) {
    admin.record_handshake(
        &c.uuid,
        ip,
        &c.name,
        world.game_state.simulation_version,
        Some(Platform {
            locale: &c.locale,
            mobile: c.mobile,
            custom: c.version == -1,
        }),
    );
}

#[cfg(test)]
mod tests;
