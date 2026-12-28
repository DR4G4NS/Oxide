use super::*;
use crate::network::{
    codec::Writes,
    outbound::forward_call,
    wire::encode::{player_call, request_item_call},
};

#[test]
fn generated_forwarders_preserve_arguments_and_select_connections_not_players() {
    const POS: i32 = (6 << 16) | 8;
    let mut actor = player();
    let sender = -998_958;
    actor.id = player_id_for_connection(sender);
    let clients = DashMap::new();
    // A second socket ID collides with the entity ID on purpose.
    let mut peers = [sender, actor.id, 789].map(|id| {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        clients.insert(
            id,
            handshake_pending("127.0.0.1", tx, tokio::sync::mpsc::unbounded_channel().0),
        );
        rx
    });
    let ids = [45, 402];
    let mut refs = Vec::new();
    refs.write_s(2).unwrap();
    for id in ids {
        refs.write_i(id).unwrap();
    }
    let mut cmd = refs.clone();
    cmd.write_i(POS).unwrap();
    cmd.write_b(2).unwrap();
    cmd.write_i(402).unwrap();
    cmd.write_f(-7.25).unwrap();
    cmd.write_f(66.75).unwrap();
    cmd.write_bool(true).unwrap();
    cmd.write_bool(false).unwrap();
    let mut order = refs.clone();
    order.write_b(0).unwrap();
    let mut stance = order.clone();
    stance.write_bool(true).unwrap();
    let mut bytes = actor.id.to_be_bytes().to_vec();
    let mut count = 0;
    for (mask, call) in [
        (7, encode_command_building_frame(&actor, &ids, -7.25, 66.75)),
        (7, encode_command_units_frame(&actor, &cmd)),
        (6, encode_delete_plans_forward(actor.id, &ids)),
        (
            7,
            encode_ping_location_forward(actor.id, -7.25, 66.75, Some("café")),
        ),
        (7, request_item_call(actor.id, POS, 1, 17)),
        (7, encode_rotate_block_frame(&actor, POS, true)),
        (
            6,
            player_call(SET_PLAYER_TEAM_EDITOR_PACKET_ID, actor.id, &[255]),
        ),
        (7, encode_set_unit_command_frame(&actor, &order)),
        (7, encode_set_unit_stance_frame(&actor, &stance)),
        (6, encode_tile_config_frame(&actor, POS, &[5, 0, 0, 1])),
        (
            7,
            player_call(TRANSFER_INVENTORY_PACKET_ID, actor.id, &POS.to_be_bytes()),
        ),
        (7, player_call(UNIT_CLEAR_PACKET_ID, actor.id, &[])),
        (6, encode_unit_control_forward(actor.id, 2, 402)),
    ] {
        let frame = call.unwrap();
        forward_call(&clients, sender, frame.clone());
        let mut observed = 0;
        for (index, receiver) in peers.iter_mut().enumerate() {
            if let Ok(packet) = receiver.try_recv() {
                assert_eq!(packet, frame);
                assert!(receiver.try_recv().is_err());
                observed |= 1 << index;
                count += 1;
            }
        }
        assert_eq!(observed, mask, "wrong recipients for {}", frame[2]);
        bytes.write_b(observed).unwrap();
        bytes.write_bool(!packet_unreliable(frame[2])).unwrap();
        bytes.extend_from_slice(&frame);
    }
    assert_eq!(count, 35);
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        std::fs::write(Path::new(&dir).join("forwarding.bin"), bytes).unwrap();
    }
}
