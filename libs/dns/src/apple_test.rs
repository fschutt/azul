//! What the call leaves behind, without a question to anybody.

use super::*;

#[test]
fn an_empty_place_is_no_answer_and_a_name_that_is_not_there_is_one() {
    let empty = vec![0u8; 64];
    assert_eq!(said(&empty, -1, Kind::Mx), Err(NoAnswer));
    // `a.b` is not there (code 3), and is there without the record (code 0).
    for (flags, exists) in [(0x83, false), (0x80, true)] {
        let mut packet = vec![0, 1, 0x81, flags, 0, 1, 0, 0, 0, 0, 0, 0, 1, b'a', 1, b'b', 0, 0, 15, 0, 1];
        packet.resize(64, 0);
        assert_eq!(said(&packet, -1, Kind::Mx), Ok(Answer { exists, records: Vec::new() }));
    }
}
