use super::*;

#[test]
fn a_log_gets_smaller_and_comes_back_as_it_was() {
    let log: Vec<u8> = (0..4000).flat_map(|n| format!("test number_{n} ... ok\n").into_bytes()).take(PACKED_CHUNK).collect();
    let small = pack(&log).unwrap();
    assert!(small.len() * 4 < log.len(), "{} of {}", small.len(), log.len());
    assert_eq!(unpack(&small).unwrap(), log);
    assert!(pack(b"x").is_none(), "a byte does not get smaller");
}

#[test]
fn a_piece_that_grows_past_the_cap_is_refused() {
    let bomb = zstd::bulk::compress(&vec![0u8; PACKED_CHUNK * 8], 3).unwrap();
    assert!(bomb.len() < 4096);
    assert!(unpack(&bomb).is_err());
    assert!(unpack(b"no zstd").is_err());
}
