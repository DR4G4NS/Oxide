//! Compare the size of an actual SetRules call with the byte budgets at
//! both ends of the ArcNet connection. See CheckPacketSizes.java.
use crate::network::{
    codec::{read_tcp_packet, Writes, MAX_PACKET_SIZE},
    protocol::SET_RULES_PACKET_ID,
    wire::encode_set_rules_frame,
};

#[test]
fn large_rule_packets_check_serialized_and_decoded_lengths_separately() {
    let mut fixture = Vec::new();
    let mut accepted = Vec::new();
    for size in [
        24_995, 24_996, 24_997, 25_000, 27_500, 30_000, 32_766, 32_767, 32_768, 32_769,
    ] {
        // TypeIO.writeRules prefixes UTF-8 JSON with an i32 byte count.
        let mission = "a".repeat(size - 4 - r#"{"mission":""}"#.len());
        let json = serde_json::json!({"mission": mission}).to_string();
        assert_eq!(json.len() + 4, size);
        fixture.write_i(size as i32).unwrap();
        fixture.write_i(mission.len() as i32).unwrap();
        if let Ok(frame) = encode_set_rules_frame(&json) {
            assert!(frame.len() - 2 <= MAX_PACKET_SIZE);
            let payload = read_tcp_packet(frame.as_slice()).unwrap();
            assert_eq!(payload[0], SET_RULES_PACKET_ID);
            assert_eq!(&payload[5..], json.as_bytes());
            accepted.push(size);
            fixture.extend(frame);
        } else {
            fixture.write_s(0).unwrap();
        }
    }
    if let Some(path) = std::env::var_os("OXIDE_RULE_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(path).join("packet-sizes.bin"),
            fixture,
        )
        .unwrap();
    }
    assert_eq!(
        accepted,
        [24_995, 24_996, 24_997, 25_000, 27_500, 30_000, 32_766, 32_767]
    );
}
