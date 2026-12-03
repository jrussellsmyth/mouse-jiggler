//! The protocol's wire framing, independent of any board.
//!
//! These live in `firmware-core` because the constraint they pin is a property
//! of the *protocol*, not of one USB stack: `usbd-serial`'s `write` handles
//! long buffers, but `embassy-usb`'s `CdcAcmClass::write_packet` rejects
//! anything longer than `max_packet_size` (64) with `BufferOverflow`. A board
//! that writes a STATUS line in one call silently sends nothing.

use common::{Command, JiggleConfig, JiggleMode, Response};

/// The packet size both board crates use for the CDC endpoint.
const MAX_PACKET_SIZE: usize = 64;

/// How a board must send a protocol line: chunked to the endpoint limit, with a
/// zero-length packet when the total is an exact multiple of the packet size.
fn frame(line: &[u8]) -> Vec<Vec<u8>> {
    let mut packets: Vec<Vec<u8>> = line
        .chunks(MAX_PACKET_SIZE)
        .map(|chunk| chunk.to_vec())
        .collect();
    if !line.is_empty() && line.len().is_multiple_of(MAX_PACKET_SIZE) {
        packets.push(Vec::new());
    }
    packets
}

fn status_response() -> Response {
    Response::Status {
        config: JiggleConfig {
            enabled: true,
            mode: JiggleMode::Circle,
            period_ms: 250,
            scale_px: 200,
            return_to_home: true,
            rth_period_secs: 45,
            click_home: true,
        },
        total_jiggles: 12_345,
        uptime_secs: 67_890,
        paused: true,
        testing: true,
    }
}

#[test]
fn a_status_line_does_not_fit_one_packet() {
    // The premise of the bug: this must be too long for a single write_packet.
    let line = common::serialize_response(&status_response());
    assert!(
        line.len() > MAX_PACKET_SIZE,
        "if this ever becomes <= 64 the framing test is no longer meaningful"
    );
}

#[test]
fn framing_reassembles_into_the_original_line() {
    let line = common::serialize_response(&status_response());
    let packets = frame(line.as_bytes());

    assert!(packets.len() > 1, "a long line needs several packets");
    assert!(
        packets.iter().all(|p| p.len() <= MAX_PACKET_SIZE),
        "no packet may exceed the endpoint limit"
    );

    let reassembled: Vec<u8> = packets.concat();
    assert_eq!(reassembled, line.as_bytes());
}

#[test]
fn a_short_line_is_one_packet_with_no_zlp() {
    let line = common::serialize_response(&Response::Ok);
    let packets = frame(line.as_bytes());
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0], b"OK\r\n");
    assert!(!packets.iter().any(|p| p.is_empty()), "no ZLP needed");
}

#[test]
fn an_exact_multiple_needs_a_zero_length_packet() {
    let mut line = vec![b'x'; MAX_PACKET_SIZE * 2];
    // Terminate like a real line so `< 64` reasoning stays intuitive.
    line.push(b'\n');
    let packets = frame(&line);
    assert!(packets.len() > 1);

    let exact = vec![b'x'; MAX_PACKET_SIZE];
    let trailing = frame(&exact);
    assert_eq!(trailing.len(), 2);
    assert!(trailing[1].is_empty(), "a ZLP terminates the transfer");
}

#[test]
fn every_command_reply_round_trips_through_framing() {
    // Parse the reassembled line back, so framing cannot corrupt the protocol.
    let responses = [
        status_response(),
        Response::Ok,
        Response::Error(common::make_string("flash write failed")),
    ];
    for response in &responses {
        let line = common::serialize_response(response);
        let reassembled = frame(line.as_bytes()).concat();
        let text = core::str::from_utf8(&reassembled).expect("framing keeps the text");
        assert_eq!(text, line.as_str());
    }

    // And a command in, so the other direction is covered too.
    assert_eq!(
        common::parse_command("TEST 10"),
        Ok(Command::StartTest { duration_secs: 10 })
    );
}
