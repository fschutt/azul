//! The vector file parses, and every block says where it comes from.

use super::*;

#[test]
fn every_block_has_a_name_a_source_and_hex_fields() {
    let all = all();
    assert!(all.len() >= 37);
    for kat in &all {
        assert!(!kat.name.is_empty() && kat.source.len() > 8, "{}", kat.name);
        assert!(!kat.fields.is_empty(), "{}", kat.name);
    }
    let mut names: Vec<&str> = all.iter().map(|k| k.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all.len(), "names are unique");
}

#[test]
fn hex_round_trips() {
    assert_eq!(decode_hex("00ff7A"), Some(vec![0, 255, 0x7a]));
    assert_eq!(decode_hex("0"), None);
    assert_eq!(decode_hex("zz"), None);
    assert_eq!(encode_hex(&[0, 255, 0x7a]), "00ff7a");
    assert_eq!(decode_hex(""), Some(Vec::new()));
}

#[test]
fn the_parser_reads_a_small_block() {
    let blocks = parse("[a] first\nx=00ff\n\n[b] second\ny=zz\n");
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].bytes("x"), Some(vec![0, 255]));
    assert_eq!(blocks[1].bytes("y"), None);
    assert_eq!(blocks[1].text("y"), Some("zz"));
}
