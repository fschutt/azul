//! The frame.

use super::*;

#[test]
fn a_frame_goes_on_and_comes_off() {
    let packet = frame(b"message");
    assert_eq!(packet, b"ROUGHTIM\x07\0\0\0message");
    assert_eq!(unframe(&packet), Ok(b"message".as_slice()));
    assert_eq!(unframe(&frame(b"")), Ok(b"".as_slice()));
}

#[test]
fn a_packet_is_as_long_as_it_says() {
    let packet = frame(b"message");
    assert_eq!(
        unframe(&packet[..packet.len() - 1]),
        Err(PacketFault::Length { says: 7, has: 6 })
    );
    assert_eq!(
        unframe(&[packet.as_slice(), b"!"].concat()),
        Err(PacketFault::Length { says: 7, has: 8 })
    );
}

#[test]
fn other_packets_are_named() {
    // The protocol before the RFC begins with the number of values.
    assert_eq!(
        unframe(b"\x05\0\0\0\x40\0\0\0\x40\0\0\0"),
        Err(PacketFault::NotRoughtime)
    );
    assert_eq!(unframe(b""), Err(PacketFault::NotRoughtime));
    assert_eq!(unframe(b"ROUGHTIM\x07\0\0"), Err(PacketFault::NotRoughtime));
}
