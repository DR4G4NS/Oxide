use super::*;
use crate::network::codec::{Writes, FRAMEWORK_MESSAGE_ID};
use crate::network::listener::valid_client_noop_payload;

#[test]
fn only_confirmation_snapshots_and_diagnostics_cross_world_transfers() {
    let allowed: Vec<_> = (0..=u8::MAX)
        .filter(|&id| may_dispatch_packet(id, true) && during_transfer(id))
        .collect();
    let mut expected = [
        CLIENT_SNAPSHOT_PACKET_ID,
        CONNECT_CONFIRM_PACKET_ID,
        PING_PACKET_ID,
        REQUEST_DEBUG_STATUS_PACKET_ID,
    ];
    expected.sort_unstable();
    assert_eq!(allowed, expected);
    assert!(!may_dispatch_packet(REQUEST_DEBUG_STATUS_PACKET_ID, false));
}

#[test]
fn endpoint_checks_precede_body_decoding_and_isolate_datagrams() {
    for bytes in [
        &[ENTITY_SNAPSHOT_PACKET_ID, 0, 0, 0][..],
        &[0, 0, 0, 0],
        &[UNIT_SPAWN_PACKET_ID],
        &[SEND_CHAT_PACKET_ID, 0, 3, 0, 1, 2],
    ] {
        assert!(unpack(bytes, false, |_| false).is_err());
        assert_eq!(unpack(bytes, true, |_| false).unwrap(), None);
    }
    let framework = [FRAMEWORK_MESSAGE_ID as u8, 2];
    assert_eq!(
        unpack(&framework, true, |_| false).unwrap().unwrap(),
        framework
    );
    for id in [
        200,
        CONNECT_CONFIRM_PACKET_ID,
        REQUEST_DEBUG_STATUS_PACKET_ID,
    ] {
        assert_eq!(
            unpack(&[id, 0, 0, 0], false, |_| true).unwrap(),
            Some(vec![id])
        );
    }
    assert!(may_dispatch_packet(200, false));
    assert!(!may_dispatch_packet(REQUEST_DEBUG_STATUS_PACKET_ID, false));
    assert!(may_dispatch_packet(REQUEST_DEBUG_STATUS_PACKET_ID, true));
}

fn form(result: Option<&str>, count: u16) -> Vec<u8> {
    let mut data = Vec::new();
    data.write_i(-11).unwrap();
    data.write_l(i64::MIN + 345).unwrap();
    data.write_typeio_string(result).unwrap();
    data.write_us(count).unwrap();
    data
}

fn string_entry(out: &mut Vec<u8>, key: &str, text: &str) {
    out.write_utf(key).unwrap();
    out.write_b(2).unwrap();
    out.write_utf(text).unwrap();
}

fn callbacks() -> Vec<(u8, bool, Vec<u8>)> {
    let mut cases = Vec::new();
    let mut menu = |valid, bytes| cases.push((MENU_BUILDER_CHOOSE_PACKET_ID, valid, bytes));
    let mut multi = form(Some("a\0雪"), 3);
    multi.write_utf("scale").unwrap();
    multi.write_b(0).unwrap();
    multi.write_f(0.125).unwrap();
    multi.write_utf("flag").unwrap();
    multi.write_b(1).unwrap();
    multi.write_bool(true).unwrap();
    string_entry(&mut multi, "name", "🪐");
    for prefix in 0..multi.len() {
        menu(false, multi[..prefix].to_vec());
    }
    menu(true, multi.clone());
    multi.push(0);
    menu(false, multi);
    menu(true, form(None, 0));
    menu(true, form(Some(""), 0));
    for size in [499, 500, 501] {
        menu(size <= 500, form(Some(&"x".repeat(size)), 0));
        let mut bytes = form(None, size as u16);
        for _ in 0..size {
            string_entry(&mut bytes, "", "");
        }
        menu(size <= 500, bytes);
    }
    for len in [250, 251] {
        menu(len == 250, form(Some(&"é".repeat(len)), 0));
    }
    for len in [999, 1000, 1001] {
        let text = "a".repeat(len);
        for (k, v) in [(text.as_str(), ""), ("", text.as_str())] {
            let mut bytes = form(None, 1);
            string_entry(&mut bytes, k, v);
            menu(len <= 1000, bytes);
        }
    }
    for tag in [3, 127, 255] {
        let mut bytes = form(None, 1);
        bytes.extend_from_slice(&[0, 0, tag]);
        menu(false, bytes);
    }
    for (value, len, ok) in [
        ("", 1000, true),
        ("a", 1000, false),
        ("🪐", 998, true),
        ("🪐", 999, false),
    ] {
        let mut bytes = form(Some(value), 3);
        let full = "k".repeat(1000);
        for _ in 0..2 {
            string_entry(&mut bytes, &full, &full);
        }
        string_entry(&mut bytes, &full, &"v".repeat(len));
        menu(ok, bytes);
    }
    for count in [3, 4] {
        let mut bytes = form(None, count);
        for _ in 0..3 {
            string_entry(&mut bytes, &"k".repeat(1000), &"v".repeat(1000));
        }
        if count == 4 {
            string_entry(&mut bytes, "", "");
        }
        menu(count == 3, bytes);
    }
    for (expected, text) in [
        (true, &[0xc0, 0x80][..]),
        (true, &[0xed, 0xa0, 0x80]),
        (false, &[0xc3, 0x41]),
        (false, &[0xe3, 0x80]),
        (false, &[0xf0, 0x9f, 0x92, 0xa1]),
    ] {
        let mut bytes = vec![0, 0, 0, 1, 1, 0, text.len() as u8];
        bytes.extend_from_slice(text);
        cases.push((TEXT_INPUT_RESULT_PACKET_ID, expected, bytes));
    }
    for (valid, data) in [
        (true, vec![0, 0]),
        (true, vec![0, 2, 0, 3, 255, 255]),
        (false, vec![255, 255]),
        (false, vec![0, 1, 0]),
        (false, vec![0, 0, 0]),
    ] {
        cases.push((REQUEST_ASSETS_PACKET_ID, valid, data));
    }
    cases.push((REQUEST_WORLD_PACKET_ID, true, vec![]));
    // The vanilla event receivers need a valid payload even if there is
    // no registered game handler. Include every truncation and a tail.
    for (id, mut payload) in [
        (
            TILE_TAP_PACKET_ID,
            (12i32 << 16 | 14).to_be_bytes().to_vec(),
        ),
        (MENU_CHOOSE_PACKET_ID, vec![0, 0, 0, 0, 0, 0, 0, 3]),
    ] {
        for end in 0..payload.len() {
            cases.push((id, false, payload[..end].to_vec()));
        }
        cases.push((id, true, payload.clone()));
        payload.push(0);
        cases.push((id, false, payload));
    }
    cases
}

#[test]
fn server_ingress_and_menu_limits_match_the_packet_registry() {
    let mut bytes = Vec::new();
    for confirmed in [false, true] {
        let mut allowed = 0;
        for id in 0..=WORLD_DATA_BEGIN_PACKET_ID {
            let accept = may_dispatch_packet(id, confirmed);
            allowed += usize::from(accept);
            bytes.write_bool(accept).unwrap();
        }
        assert_eq!(allowed, if confirmed { 39 } else { 6 });
    }
    let cases = callbacks();
    bytes.write_us(cases.len() as u16).unwrap();
    for (n, (id, expected, payload)) in cases.into_iter().enumerate() {
        let accepted = valid_client_noop_payload(id, &payload);
        assert_eq!(accepted, expected, "callback {n} packet {id}");
        bytes.write_b(id).unwrap();
        bytes.write_bool(accepted).unwrap();
        bytes.write_us(payload.len() as u16).unwrap();
        bytes.extend_from_slice(&payload);
    }
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("ingress.bin"), bytes).unwrap();
    }
}

/// The vanilla registry leaves one high byte for ArcNet itself. Exhaust
/// the remaining ID space separately from the framework's own type byte.
#[test]
fn registry_boundary_and_framework_lengths_match_the_arcnet_reader() {
    let framework = FRAMEWORK_MESSAGE_ID as u8;
    let mut bytes = Vec::new();
    let mut unknown = 0;
    for id in WORLD_DATA_BEGIN_PACKET_ID + 1..=u8::MAX {
        if id == framework {
            continue;
        }
        let frame = [id, 0, 0, 0];
        assert!(unpack(&frame, false, |_| false).is_err());
        assert!(unpack(&frame, true, |_| false).unwrap().is_none());
        assert_eq!(unpack(&frame, false, |_| true).unwrap(), Some(vec![id]));
        unknown += 1;
        bytes.write_b(id).unwrap();
    }
    assert_eq!(unknown, 82);
    let mut accepted = 0;
    for ty in 0..=u8::MAX {
        for size in 0..=7 {
            let mut frame = vec![framework, ty];
            frame.resize(2 + size, 0);
            let valid = unpack(&frame, false, |_| panic!("reserved ID")).is_ok();
            assert_eq!(valid, unpack(&frame, true, |_| false).unwrap().is_some());
            bytes.write_bool(valid).unwrap();
            accepted += usize::from(valid);
        }
    }
    assert_eq!(accepted, 5);
    for flag in 0..=u8::MAX {
        let mut ping = crate::network::session::framework_ping(-103);
        ping[8] = flag;
        let (id, reply) = crate::network::listener::parse_framework_ping(&ping[2..]).unwrap();
        assert_eq!((id, reply), (-103, flag == 1));
        bytes.write_bool(reply).unwrap();
    }
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("registry.bin"), bytes).unwrap();
    }
}

#[test]
fn repeated_world_transfers_use_distinct_headers_and_matching_chunks() {
    use crate::network::{codec::read_tcp_packet, session::world_stream_frames};
    let sizes = [
        1usize, 31, 35, 36, 250, 1023, 1024, 1025, 2048, 4096, 14037, 100001,
    ];
    let mut trace = (sizes.len() as i32).to_be_bytes().to_vec();
    let mut previous: Option<i32> = None;
    for size in sizes {
        let source: Vec<u8> = (0..size).map(|i| (i % 131) as u8).collect();
        let frames = world_stream_frames(&source).unwrap();
        let begin = read_tcp_packet(frames[0].as_slice()).unwrap();
        assert_eq!(begin[0], 0);
        assert_eq!(begin[9], 2);
        let id = i32::from_be_bytes(begin[1..5].try_into().unwrap());
        if let Some(old) = previous {
            assert_eq!(id, old.wrapping_add(1));
        }
        previous = Some(id);
        assert_eq!(
            i32::from_be_bytes(begin[5..9].try_into().unwrap()),
            size as i32
        );
        assert_eq!(frames.len(), 1 + size.div_ceil(1024));
        for (frame, expected) in frames[1..].iter().zip(source.chunks(1024)) {
            let chunk = read_tcp_packet(frame.as_slice()).unwrap();
            assert_eq!(chunk[0], 1);
            assert_eq!(chunk[1..5], id.to_be_bytes());
            assert_eq!(chunk[5..7], (expected.len() as u16).to_be_bytes());
            assert_eq!(&chunk[7..], expected);
        }
        trace.extend((size as i32).to_be_bytes());
        trace.extend(source);
        trace.extend(frames.into_iter().flatten());
    }
    if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("streams.bin"), trace).unwrap();
    }
}
