use azul_crypto::rng::testing::SeqRng;

use super::*;

const SUITE: Suite = Suite::V1;
const CID: [u8; 16] = [7; 16];
const KEY: [u8; 32] = [9; 32];

fn hashes(n: usize) -> Vec<[u8; 32]> {
    (0..n).map(|k| SUITE.digest(&[&(k as u64).to_le_bytes()])).collect()
}

fn region(manifest: &[u8], table: &[[u8; 32]]) -> Vec<u8> {
    let mut rng = SeqRng::counting(0, 100_000);
    let mut out = seal_page(SUITE, &KEY, &CID, KIND_MANIFEST, 0, manifest, &mut rng).unwrap();
    for (n, body) in table_pages(table).iter().enumerate() {
        out.extend(seal_page(SUITE, &KEY, &CID, KIND_BLOCK_TABLE, n as u32 + 1, body, &mut rng).unwrap());
    }
    out
}

fn open(region: &[u8], blocks: u32) -> Result<Opened> {
    open_region(SUITE, &KEY, &CID, region, blocks, 1 << 20)
}

#[test]
fn a_manifest_and_a_table_of_a_few_blocks_round_trip() {
    let table = hashes(5);
    let opened = open(&region(b"{\"manifest\":1}", &table), 5).unwrap();
    assert_eq!(opened.manifest, b"{\"manifest\":1}");
    assert_eq!(opened.block_hashes, table);
}

#[test]
fn a_site_without_blocks_has_the_manifest_page_only() {
    let opened = open(&region(b"{}", &[]), 0).unwrap();
    assert!(opened.block_hashes.is_empty());
}

#[test]
fn a_table_of_more_than_one_page_round_trips() {
    let table = hashes(HASHES_PER_PAGE * 2 + 17);
    assert_eq!(table_pages(&table).len(), 3);
    let opened = open(&region(b"{}", &table), table.len() as u32).unwrap();
    assert_eq!(opened.block_hashes, table);
}

#[test]
fn the_frame_header_is_version_kind_suite_flags_number_length() {
    let frame = region(b"{}", &[]);
    assert_eq!(&frame[..8], &[1, 0, 1, 0, 0, 0, 0, 0]);
    let length = u32::from_le_bytes([frame[8], frame[9], frame[10], frame[11]]) as usize;
    assert_eq!(length, 12 + 2 + 16);
    assert_eq!(frame.len(), FRAME_HEADER_BYTES + length);
}

#[test]
fn a_wrong_key_a_wrong_container_and_an_altered_byte_fail_the_tag() {
    let good = region(b"{\"a\":1}", &hashes(3));
    let wrong_key = open_region(SUITE, &[1; 32], &CID, &good, 3, 1 << 20).unwrap_err();
    assert_eq!((wrong_key.code, wrong_key.rule), ("sdt-reject-meta-tag", 5));
    let other_container = open_region(SUITE, &KEY, &[8; 16], &good, 3, 1 << 20).unwrap_err();
    assert_eq!(other_container.code, "sdt-reject-meta-tag");
    for at in [FRAME_HEADER_BYTES + 3, FRAME_HEADER_BYTES + 20, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert_eq!(open(&bad, 3).unwrap_err().code, "sdt-reject-meta-tag", "byte {at}");
    }
}

#[test]
fn a_page_moved_to_another_number_or_kind_does_not_open() {
    let mut rng = SeqRng::counting(0, 1000);
    let frame = seal_page(SUITE, &KEY, &CID, KIND_BLOCK_TABLE, 1, &table_body(&hashes(1)), &mut rng).unwrap();
    // the same bytes, said to be page 2 of the table (the header is not signed, the associated data is)
    let mut moved = frame.clone();
    moved[4] = 2;
    let mut at = 0;
    let (kind, number, sealed) = frame_at(&moved, &mut at, SUITE).unwrap();
    assert!(open_one(SUITE, &KEY, &CID, kind, number, sealed).is_err());
    let (kind, number, sealed) = frame_at(&frame, &mut 0, SUITE).unwrap();
    assert!(open_one(SUITE, &KEY, &CID, kind, number, sealed).is_ok());
    assert!(open_one(SUITE, &KEY, &CID, KIND_MANIFEST, number, sealed).is_err());
}

#[test]
fn an_unknown_version_kind_suite_or_flag_is_refused_and_never_skipped() {
    let good = region(b"{}", &[]);
    let mut bad = good.clone();
    bad[0] = 2;
    assert_eq!(open(&bad, 0).unwrap_err().code, "sdt-reject-meta-version");
    let mut bad = good.clone();
    bad[1] = 5;
    assert_eq!(open(&bad, 0).unwrap_err().code, "sdt-reject-meta-kind");
    let mut bad = good.clone();
    bad[2] = 9;
    assert_eq!(open(&bad, 0).unwrap_err().code, "sdt-reject-meta-suite");
    let mut bad = good;
    bad[3] = 1;
    let e = open(&bad, 0).unwrap_err();
    assert_eq!(e.code, "sdt-meta-flags");
    assert_eq!(e.kind, crate::error::Kind::NotInCut);
}

#[test]
fn a_cut_off_region_and_a_region_with_more_are_refused() {
    let good = region(b"{}", &hashes(2));
    assert_eq!(open(&good[..good.len() - 5], 2).unwrap_err().code, "sdt-reject-meta-length");
    assert_eq!(open(&good[..6], 2).unwrap_err().code, "sdt-reject-meta-length");
    let mut more = good.clone();
    more.extend_from_slice(&[0u8; 40]);
    assert_eq!(open(&more, 2).unwrap_err().code, "sdt-reject-meta-length");
    // the table says 2 blocks, the prelude says 3
    assert_eq!(open(&good, 3).unwrap_err().code, "sdt-reject-meta-length");
    // the table says 2 blocks, the prelude says 1
    assert_eq!(open(&good, 1).unwrap_err().code, "sdt-reject-meta-pages");
}

#[test]
fn the_pages_must_come_in_order_starting_with_the_manifest() {
    let mut rng = SeqRng::counting(0, 10_000);
    let table = seal_page(SUITE, &KEY, &CID, KIND_BLOCK_TABLE, 0, &table_body(&hashes(1)), &mut rng).unwrap();
    assert_eq!(open(&table, 1).unwrap_err().code, "sdt-reject-meta-pages");
}

#[test]
fn a_manifest_over_its_cap_is_refused_with_the_setting_to_raise() {
    let big = vec![b' '; 5000];
    let frame = region(&big, &[]);
    let e = open_region(SUITE, &KEY, &CID, &frame, 0, 1000).unwrap_err();
    assert_eq!(e.code, "sdt-too-large");
    assert!(e.detail.contains("manifest-bytes"));
    assert!(open_region(SUITE, &KEY, &CID, &frame, 0, 5000).is_ok());
}
