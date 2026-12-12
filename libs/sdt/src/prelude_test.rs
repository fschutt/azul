use super::*;

fn prelude() -> Prelude {
    Prelude {
        major: MAJOR,
        minor: MINOR,
        crit: 0,
        site_id: [1; 16],
        container_id: [2; 16],
        suite: 1,
        block_log2: DEFAULT_BLOCK_LOG2,
        nslots: 2,
        meta_off: 4096,
        meta_len: 300,
        tree_off: 4396,
        tree_len: 64,
        data_off: 8192,
        block_count: 2,
        size_total: 8192 + 2 * ((1 << 20) + 16) + 256,
        footer_off: 8192 + 2 * ((1 << 20) + 16),
    }
}

fn slot(seed: u8) -> Slot {
    Slot { kind: SlotKind::Hpke, flags: SLOT_FOR_BRIDGE, kid: [seed; 8], epoch: 3, wrap: [seed; WRAP_BYTES] }
}

fn code(bytes: &[u8]) -> (&'static str, u8) {
    let e = decode_head(bytes).unwrap_err();
    (e.code, e.rule)
}

#[test]
fn crc32c_matches_the_check_value_of_the_standard() {
    assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    assert_eq!(crc32c(b""), 0);
}

#[test]
fn the_head_round_trips_with_its_slots() {
    let head = encode_head(&prelude(), &[slot(7), slot(9)]);
    assert_eq!(head.len(), HEAD_BYTES);
    assert_eq!(head[0..8], MAGIC);
    let (back, slots) = decode_head(&head).unwrap();
    assert_eq!(back, prelude());
    assert_eq!(slots, vec![slot(7), slot(9)]);
}

#[test]
fn the_fields_sit_where_the_table_of_section_2_4_puts_them() {
    let head = encode_head(&prelude(), &[slot(7), slot(9)]);
    assert_eq!(&head[8..10], &1u16.to_le_bytes());
    assert_eq!(&head[16..32], &[1u8; 16]);
    assert_eq!(&head[32..48], &[2u8; 16]);
    assert_eq!((head[48], head[49]), (1, 20));
    assert_eq!(&head[50..52], &2u16.to_le_bytes());
    assert_eq!(&head[56..64], &4096u64.to_le_bytes());
    assert_eq!(&head[88..96], &8192u64.to_le_bytes());
    // the slots start at 256, each 128 bytes
    assert_eq!(head[256], 2);
    assert_eq!(head[256 + 128], 2);
    assert_eq!(head[256 + 2 * 128], 0);
}

#[test]
fn a_wrong_magic_major_or_crit_is_refused_by_rule_1() {
    let good = encode_head(&prelude(), &[slot(1), slot(2)]);
    let mut bad = good.clone();
    bad[0] = 0;
    assert_eq!(code(&bad), ("sdt-reject-magic", 1));
    let mut text_mode = good.clone();
    text_mode[4] = b'\n'; // the 0D 0A pair of a text-mode copy
    assert_eq!(code(&text_mode), ("sdt-reject-magic", 1));
    let mut bad = good.clone();
    bad[8] = 2;
    assert_eq!(code(&bad), ("sdt-reject-major", 1));
    let mut bad = good.clone();
    bad[12] = 1;
    assert_eq!(code(&bad), ("sdt-reject-crit", 1));
}

#[test]
fn a_higher_minor_is_read() {
    let mut p = prelude();
    p.minor = 9;
    let head = encode_head(&p, &[slot(1), slot(2)]);
    assert_eq!(decode_head(&head).unwrap().0.minor, 9);
}

#[test]
fn a_bad_suite_block_size_or_slot_count_is_refused_by_rule_2() {
    let mut p = prelude();
    p.suite = 2;
    assert_eq!(code(&encode_head(&p, &[slot(1), slot(2)])), ("sdt-reject-suite", 2));
    for log2 in [17u8, 23] {
        let mut p = prelude();
        p.block_log2 = log2;
        assert_eq!(code(&encode_head(&p, &[slot(1), slot(2)])), ("sdt-reject-block-log2", 2));
    }
    for n in [0u16, 17] {
        let mut p = prelude();
        p.nslots = n;
        assert_eq!(code(&encode_head(&p, &[slot(1), slot(2)])), ("sdt-reject-slots", 2));
    }
    for log2 in [18u8, 22] {
        let mut p = prelude();
        p.block_log2 = log2;
        assert!(decode_head(&encode_head(&p, &[slot(1), slot(2)])).is_ok());
    }
}

#[test]
fn damage_in_the_head_is_found_by_the_crc() {
    let good = encode_head(&prelude(), &[slot(1), slot(2)]);
    for at in [20usize, 60, 300, 4000] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert_eq!(code(&bad).0, "sdt-reject-head-crc", "byte {at}");
    }
}

#[test]
fn an_unknown_slot_type_and_a_short_head_are_refused() {
    let mut p = prelude();
    p.nslots = 1;
    let mut head = encode_head(&p, &[slot(1)]);
    head[256] = 9;
    let crc = crc32c(&{
        let mut copy = head.clone();
        copy[52..56].fill(0);
        copy
    });
    head[52..56].copy_from_slice(&crc.to_le_bytes());
    assert_eq!(code(&head), ("sdt-reject-slot-type", 2));
    assert_eq!(code(&head[..100]).0, "sdt-reject-truncated");
}

fn footer(signed: bool) -> Footer {
    Footer { root: [3; 32], meta_hash: [4; 32], version: 41, container_id: [2; 16], site_id: [1; 16], signature: signed.then_some(([5; 32], [6; 64])) }
}

#[test]
fn the_footer_round_trips_signed_and_unsigned() {
    for signed in [false, true] {
        let bytes = footer(signed).to_bytes();
        assert_eq!(bytes.len(), FOOTER_BYTES);
        assert_eq!(Footer::from_bytes(&bytes).unwrap(), footer(signed));
    }
}

#[test]
fn the_footer_refuses_a_wrong_magic_a_set_reserved_byte_and_an_unknown_signature_type() {
    let good = footer(true).to_bytes();
    let mut bad = good.clone();
    bad[0] = 0;
    assert_eq!(Footer::from_bytes(&bad).unwrap_err().code, "sdt-reject-footer");
    let mut bad = good.clone();
    bad[230] = 1;
    assert_eq!(Footer::from_bytes(&bad).unwrap_err().code, "sdt-reject-footer");
    let mut bad = good.clone();
    bad[113] = 1;
    assert_eq!(Footer::from_bytes(&bad).unwrap_err().code, "sdt-reject-footer");
    let mut bad = good;
    bad[112] = 2;
    let e = Footer::from_bytes(&bad).unwrap_err();
    assert_eq!((e.code, e.rule), ("sdt-reject-signature-type", 7));
    let mut unsigned = footer(false).to_bytes();
    unsigned[130] = 1;
    assert_eq!(Footer::from_bytes(&unsigned).unwrap_err().code, "sdt-reject-footer");
    assert_eq!(Footer::from_bytes(&good_len()).unwrap_err().code, "sdt-reject-footer");
}

fn good_len() -> Vec<u8> {
    vec![0u8; 100]
}

#[test]
fn the_signed_message_is_the_one_of_section_2_9() {
    let message = footer(true).signed_message();
    assert_eq!(&message[..9], b"sdt1-root");
    assert_eq!(&message[9..25], &[1u8; 16]);
    assert_eq!(&message[25..41], &[2u8; 16]);
    assert_eq!(&message[41..49], &41u64.to_le_bytes());
    assert_eq!(&message[49..81], &[3u8; 32]);
    assert_eq!(&message[81..113], &[4u8; 32]);
    assert_eq!(message.len(), 113);
}

#[test]
fn a_key_id_is_the_first_eight_bytes_of_the_hash_of_the_public_key() {
    let public = [8u8; 32];
    let kid = Slot::kid_of(Suite::V1, &public);
    assert_eq!(kid[..], Suite::V1.digest(&[&public])[..8]);
}
