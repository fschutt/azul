use std::cell::RefCell;

use azul_crypto::rng::testing::SeqRng;

use super::*;
use crate::{
    error::Kind,
    fixtures::*,
    keys::BridgeKey,
    limits::Limits,
    prelude::{decode_head, encode_head},
    writer::Recipient,
};

/// A container that logs every read, to show which bytes a reader asks for.
struct Counting {
    bytes: Vec<u8>,
    reads: RefCell<Vec<(u64, usize)>>,
}

impl ReadAt for Counting {
    fn len(&self) -> Result<u64> {
        Ok(self.bytes.len() as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.reads.borrow_mut().push((offset, buf.len()));
        self.bytes.read_at(offset, buf)
    }
}

fn refused(bytes: Vec<u8>, keys: &Keyset) -> &'static str {
    open_bridge(bytes, keys).expect_err("the container must be refused").code
}

fn with_prelude(bytes: &[u8], edit: impl FnOnce(&mut Prelude)) -> Vec<u8> {
    let (mut prelude, slots) = decode_head(bytes).unwrap();
    edit(&mut prelude);
    let mut out = bytes.to_vec();
    let head = encode_head(&prelude, &slots);
    out[..head.len()].copy_from_slice(&head);
    out
}

/// Keys of `count` proxies, one different from the other.
fn bridges(suite: Suite, count: u8) -> Vec<BridgeKey> {
    (0..count).map(|n| BridgeKey::generate(suite, &mut SeqRng::counting(150 + n, 32)).unwrap()).collect()
}

/// A container of `suite` sealed to these proxies and to the owner.
fn sealed_to(keys: &Keyset, proxies: &[BridgeKey]) -> Vec<u8> {
    let mut build = build(keys);
    build.recipients = proxies.iter().map(|proxy| Recipient { public: proxy.slot_public(), for_bridge: true }).chain([Recipient { public: keys.owner.slot_public(), for_bridge: false }]).collect();
    make(&build, keys, &inputs(&[("/index.html", b"x".to_vec())]), true, &Limits::default()).unwrap().0
}

fn sample(keys: &Keyset) -> Vec<u8> {
    quick(keys, &[("/index.html", pseudo(2000, 1)), ("/big.bin", pseudo(300_000, 2))])
}

#[test]
fn the_layout_rules_of_rule_3_are_checked_before_anything_is_read() {
    for keys in both() {
        let bytes = sample(&keys);
        let (prelude, _) = decode_head(&bytes).unwrap();
        assert_eq!(refused(with_prelude(&bytes, |p| p.size_total += 1), &keys), "sdt-reject-size");
        assert_eq!(refused(with_prelude(&bytes, |p| p.footer_off -= 1), &keys), "sdt-reject-size");
        assert_eq!(refused(with_prelude(&bytes, |p| p.data_off += 1), &keys), "sdt-reject-layout");
        assert_eq!(refused(with_prelude(&bytes, |p| p.tree_off = p.meta_off), &keys), "sdt-reject-layout");
        assert_eq!(refused(with_prelude(&bytes, |p| p.tree_len += 32), &keys), "sdt-reject-layout");
        assert_eq!(refused(with_prelude(&bytes, |p| p.meta_len = u32::MAX), &keys), "sdt-reject-layout");
        assert_eq!(refused(with_prelude(&bytes, |p| p.block_count += 1), &keys), "sdt-reject-layout");
        let past = prelude.footer_off - prelude.data_off + 4096;
        assert_eq!(refused(with_prelude(&bytes, |p| p.data_off += past - (past % 4096)), &keys), "sdt-reject-layout");
        assert_eq!(refused(with_prelude(&bytes, |p| p.meta_off = 100), &keys), "sdt-reject-layout");
        assert_eq!(refused(with_prelude(&bytes, |p| p.meta_off = u64::MAX - 2), &keys), "sdt-reject-layout");
    }
}

#[test]
fn a_footer_with_a_byte_set_that_must_be_zero_or_an_unknown_signature_type_is_refused() {
    for keys in both() {
        let bytes = sample(&keys);
        let footer = decode_head(&bytes).unwrap().0.footer_off as usize;
        let set = |at: usize, value: u8| {
            let mut bad = bytes.clone();
            bad[footer + at] = value;
            refused(bad, &keys)
        };
        assert_eq!(set(250, 1), "sdt-reject-footer");
        assert_eq!(set(114, 1), "sdt-reject-footer");
        assert_eq!(set(112, 7), "sdt-reject-signature-type");
    }
}

#[test]
fn a_signature_is_checked_and_a_pinned_publisher_is_required() {
    for keys in both() {
        let signed = sample(&keys);
        let (unsigned, _) = make(&build(&keys), &keys, &inputs(&[("/index.html", b"x".to_vec())]), false, &Limits::default()).unwrap();
        let publisher = keys.owner.publisher();
        let pinned = |key: [u8; 32]| OpenOptions { publisher: Some(key), ..OpenOptions::default() };
        let open = |bytes: &[u8], options: &OpenOptions| open_with(bytes.to_vec(), &keys.bridge.slot_secret, options);

        let container = open(&signed, &pinned(publisher)).unwrap();
        assert_eq!(container.signed_by(), Some(publisher));
        assert_eq!(open(&signed, &pinned([7; 32])).err().unwrap().code, "sdt-reject-signer");
        assert_eq!(open(&unsigned, &pinned(publisher)).err().unwrap().code, "sdt-reject-unsigned");
        assert!(open(&unsigned, &OpenOptions::default()).is_ok());
        assert_eq!(open(&unsigned, &OpenOptions::default()).unwrap().signed_by(), None);
        assert_eq!(open(&signed, &pinned(publisher)).unwrap().version(), 1);

        // The slots are not signed: a slot may change and the signature stays valid (section 2.9).
        let mut slot_changed = signed.clone();
        let (prelude, mut slots) = decode_head(&slot_changed).unwrap();
        slots[0].kid[0] ^= 1;
        let head = encode_head(&prelude, &slots);
        slot_changed[..head.len()].copy_from_slice(&head);
        assert!(open_with(slot_changed, &keys.owner.slot_secret, &pinned(publisher)).is_ok());
    }
}

#[test]
fn a_container_over_its_cap_is_refused_before_it_is_read() {
    for keys in both() {
        let bytes = sample(&keys);
        let options = OpenOptions { limits: Limits { container_bytes: 1000, ..Limits::default() }, publisher: None };
        let source = Counting { bytes, reads: RefCell::new(Vec::new()) };
        let error = Container::open(source, &keys.bridge.slot_secret, &options).unwrap_err();
        assert_eq!((error.kind, error.code), (Kind::TooLarge, "sdt-too-large"));
        assert!(error.detail.contains("container-bytes"), "{error}");
    }
}

#[test]
fn a_manifest_over_its_cap_is_refused() {
    for keys in both() {
        let options = OpenOptions { limits: Limits { manifest_bytes: 100, ..Limits::default() }, publisher: None };
        let error = open_with(sample(&keys), &keys.bridge.slot_secret, &options).unwrap_err();
        assert_eq!(error.kind, Kind::TooLarge);
        assert!(error.detail.contains("manifest-bytes"), "{error}");
    }
}

#[test]
fn opening_reads_the_head_the_footer_meta_and_the_tree_and_no_block() {
    for keys in both() {
        let bytes = sample(&keys);
        let (prelude, _) = decode_head(&bytes).unwrap();
        let source = Counting { bytes, reads: RefCell::new(Vec::new()) };
        let container = Container::open(source, &keys.bridge.slot_secret, &OpenOptions::default()).unwrap();
        for (offset, length) in container.source.reads.borrow().iter() {
            let end = offset + *length as u64;
            assert!(end <= prelude.data_off || *offset >= prelude.footer_off, "a read of {length} bytes at {offset} touches DATA");
        }
        assert!(container.source.reads.borrow().len() <= 5);
    }
}

#[test]
fn a_range_read_reads_one_stored_block_and_exactly_the_bytes_asked_for() {
    for keys in both() {
        let bytes = sample(&keys);
        let (prelude, _) = decode_head(&bytes).unwrap();
        let source = Counting { bytes, reads: RefCell::new(Vec::new()) };
        let container = Container::open(source, &keys.bridge.slot_secret, &OpenOptions::default()).unwrap();
        let big = container.find("/big.bin").unwrap().identity().unwrap().clone();
        let whole = pseudo(300_000, 2);
        container.source.reads.borrow_mut().clear();
        assert_eq!(container.read_range(&big, 1000, 2000).unwrap(), whole[1000..2000]);
        let reads = container.source.reads.borrow().clone();
        assert_eq!(reads, vec![(prelude.data_off + big.block * prelude.stored_block_bytes(), prelude.stored_block_bytes() as usize)]);
        // A range over a block boundary reads two blocks, and nothing else.
        let mut build = build(&keys);
        build.block_log2 = 18;
        let (bytes, _) = make(&build, &keys, &inputs(&[("/a.bin", pseudo(300_000, 3))]), true, &Limits::default()).unwrap();
        let container = open_bridge(bytes, &keys).unwrap();
        let body = container.find("/a.bin").unwrap().identity().unwrap().clone();
        let edge = 1u64 << 18;
        assert_eq!(container.read_range(&body, edge - 10, edge + 10).unwrap(), pseudo(300_000, 3)[(edge - 10) as usize..(edge + 10) as usize]);
        assert_eq!(container.read_range(&body, 5, 5).unwrap(), b"");
    }
}

#[test]
fn a_range_outside_the_body_and_a_block_outside_the_container_are_errors_not_panics() {
    for keys in both() {
        let container = open_bridge(sample(&keys), &keys).unwrap();
        let body = container.find("/index.html").unwrap().identity().unwrap().clone();
        for (start, end) in [(10, 5), (0, 2001), (u64::MAX, u64::MAX), (0, u64::MAX)] {
            assert_eq!(container.read_range(&body, start, end).unwrap_err().code, "sdt-range", "{start}..{end}");
        }
        assert_eq!(container.read_block(99).unwrap_err().code, "sdt-reject-block");
        assert_eq!(container.read_block(u64::MAX).unwrap_err().code, "sdt-reject-block");
    }
}

#[test]
fn every_file_is_visited_in_order_and_its_bytes_are_the_bytes_that_went_in() {
    for keys in both() {
        let files = vec![("/a.txt", b"alpha".to_vec()), ("/b/c.txt", b"gamma".to_vec()), ("/b/d.txt", pseudo(100_000, 9)), ("/z.bin", pseudo(400_000, 10))];
        let container = open_bridge(quick(&keys, &files), &keys).unwrap();
        let mut seen = Vec::new();
        container
            .for_each_file(|row, bytes| {
                seen.push((row.path.clone(), bytes));
                Ok(())
            })
            .unwrap();
        let expected: Vec<(String, Vec<u8>)> = files.iter().map(|(path, bytes)| ((*path).to_string(), bytes.clone())).collect();
        assert_eq!(seen, expected);
        let mut stop = 0;
        let error = container
            .for_each_file(|_, _| {
                stop += 1;
                Err(SdtError::input("test-stop", "stop"))
            })
            .unwrap_err();
        assert_eq!((stop, error.code), (1, "test-stop"));
    }
}

#[test]
fn verify_counts_what_it_checked() {
    for keys in both() {
        let container = open_bridge(sample(&keys), &keys).unwrap();
        assert_eq!(container.verify().unwrap(), Verified { blocks: 2, files: 2, bytes: 302_000 });
    }
}

#[test]
fn verify_checks_a_block_that_no_file_names() {
    for keys in both() {
        // The second file is a large body, so it has a block of its own whatever the folders are.
        let bytes = quick(&keys, &[("/a/one.txt", b"one".to_vec()), ("/b/two.txt", pseudo(300_000, 3))]);
        let text = manifest_text(&bytes, &keys);
        let cut = text.find(",{\"path\":\"/b/two.txt\"").unwrap();
        let forged = forge(&bytes, &keys, |_| format!("{}]}}}}", &text[..cut]).replace("\"counts\":{\"files\":2", "\"counts\":{\"files\":1"));
        let container = open_bridge(forged.clone(), &keys).unwrap();
        assert_eq!(container.manifest().files.len(), 1);
        assert_eq!(container.verify().unwrap(), Verified { blocks: 2, files: 1, bytes: 3 });
        let mut bad = forged;
        let (prelude, _) = decode_head(&bad).unwrap();
        let at = (prelude.data_off + prelude.stored_block_bytes()) as usize + 5;
        bad[at] ^= 1;
        let error = open_bridge(bad, &keys).unwrap().verify().unwrap_err();
        assert_eq!((error.rule, error.code), (6, "sdt-reject-leaf"));
    }
}

#[test]
fn a_changed_epoch_of_a_slot_does_not_open() {
    for keys in both() {
        let mut bytes = sample(&keys);
        let (prelude, mut slots) = decode_head(&bytes).unwrap();
        slots[0].epoch = 1;
        let head = encode_head(&prelude, &slots);
        bytes[..head.len()].copy_from_slice(&head);
        assert_eq!(open_bridge(bytes, &keys).err().unwrap().code, "sdt-key-unwrap");
    }
}

#[test]
fn the_debug_text_of_a_container_has_no_key_in_it() {
    for keys in both() {
        let container = open_bridge(sample(&keys), &keys).unwrap();
        assert_eq!(format!("{container:?}"), "Container(version 1, 2 files, 2 blocks)");
    }
}

#[test]
fn a_container_of_suite_three_has_the_head_and_the_footer_that_its_keys_need() {
    let keys = keyset_v3();
    let signed = sample(&keys);
    let (prelude, slots) = decode_head(&signed).unwrap();
    assert_eq!((prelude.suite, prelude.nslots, slots.len(), prelude.meta_off), (3, 2, 2, 4096));
    assert_eq!(slots[0].wrap.len(), 1765);
    assert_eq!(signed.len() as u64 - prelude.footer_off, 7645, "the fixed part, the public key of 2,624 bytes and the signature of 4,765");
    let (unsigned, _) = make(&build(&keys), &keys, &inputs(&[("/index.html", b"x".to_vec())]), false, &Limits::default()).unwrap();
    let (prelude, _) = decode_head(&unsigned).unwrap();
    assert_eq!(unsigned.len() as u64 - prelude.footer_off, 256);
    // the same page under suite one: 4,096 bytes of head and 256 of footer
    let old = keyset();
    let bytes = sample(&old);
    let (prelude, _) = decode_head(&bytes).unwrap();
    assert_eq!((prelude.suite, prelude.meta_off, bytes.len() as u64 - prelude.footer_off), (1, 4096, 256));
}

#[test]
fn a_head_of_sixteen_key_slots_of_suite_three_is_32_kib_and_every_slot_opens_it() {
    let keys = keyset_v3();
    let proxies = bridges(Suite::V3, 15);
    let bytes = sealed_to(&keys, &proxies);
    let (prelude, slots) = decode_head(&bytes).unwrap();
    assert_eq!((prelude.nslots, slots.len(), prelude.meta_off), (16, 16, 32768));
    for (at, proxy) in proxies.iter().enumerate() {
        let container = open_with(bytes.clone(), &proxy.slot_secret, &OpenOptions::default()).unwrap();
        assert_eq!(container.opened_by(), at);
        assert_eq!(container.version(), 1);
    }
    let container = open_with(bytes.clone(), &keys.owner.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!(container.opened_by(), 15);
    assert_eq!(open_bridge(bytes, &keys).err().unwrap().code, "sdt-key-no-slot", "a proxy that is not among the sixteen");
}

#[test]
fn a_head_longer_than_the_first_page_is_read_in_a_second_read_and_nothing_else_is_read_twice() {
    let keys = keyset_v3();
    let proxies = bridges(Suite::V3, 2);
    let source = Counting { bytes: sealed_to(&keys, &proxies), reads: RefCell::new(Vec::new()) };
    let container = Container::open(source, &proxies[0].slot_secret, &OpenOptions::default()).unwrap();
    let reads = container.source.reads.borrow().clone();
    assert_eq!(reads[..2], [(0, 4096), (4096, 4096)], "three slots make a head of 8192 bytes");
    assert!(reads.len() <= 6, "{reads:?}");
}

#[test]
fn a_head_of_suite_three_that_is_cut_short_or_damaged_after_its_first_page_is_refused() {
    let keys = keyset_v3();
    let proxies = bridges(Suite::V3, 2);
    let bytes = sealed_to(&keys, &proxies);
    let open = |bytes: Vec<u8>| open_with(bytes, &proxies[0].slot_secret, &OpenOptions::default()).err().unwrap().code;
    assert_eq!(open(bytes[..5000].to_vec()), "sdt-reject-truncated");
    assert_eq!(open(bytes[..8000].to_vec()), "sdt-reject-truncated");
    assert_eq!(open(bytes[..4096].to_vec()), "sdt-reject-truncated");
    for at in [4100usize, 4500, 6000, 8191] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert_eq!(open(bad), "sdt-reject-head-crc", "byte {at}");
    }
    // a slot with a byte set after its wrap: the CRC is made again, so that the padding is what is refused
    let (prelude, mut slots) = decode_head(&bytes).unwrap();
    let mut padded = bytes.clone();
    let mut head = encode_head(&prelude, &slots);
    let slot_end = 256 + 1792;
    head[slot_end - 1] = 1;
    let crc = {
        let mut copy = head.clone();
        copy[52..56].fill(0);
        crate::prelude::crc32c(&copy)
    };
    head[52..56].copy_from_slice(&crc.to_le_bytes());
    padded[..head.len()].copy_from_slice(&head);
    assert_eq!(open(padded), "sdt-reject-slot-padding");
    slots[0].wrap.truncate(10);
    let short = encode_head(&prelude, &slots);
    let mut cut = bytes.clone();
    cut[..short.len()].copy_from_slice(&short);
    assert!(open_with(cut, &proxies[0].slot_secret, &OpenOptions::default()).is_err(), "a wrap that is cut is no wrap");
}

#[test]
fn the_signature_set_and_the_public_key_of_a_footer_of_suite_three_are_each_checked() {
    let keys = keyset_v3();
    let bytes = sample(&keys);
    let footer = decode_head(&bytes).unwrap().0.footer_off as usize;
    let open = |bytes: Vec<u8>| open_bridge(bytes, &keys).err().unwrap().code;
    assert!(open_bridge(bytes.clone(), &keys).is_ok());
    // the public key follows the fixed part, the signature follows the key
    for at in [footer + 256, footer + 256 + 1000, footer + 256 + 2623, footer + 256 + 2624, footer + 256 + 2624 + 100, footer + 256 + 2624 + 4764] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert_eq!(open(bad), "sdt-reject-signature", "byte {at}");
    }
    // the lengths in the fixed part are the ones of suite three and no other
    for (at, value) in [(120usize, 1u8), (121, 1), (124, 1), (125, 1)] {
        let mut bad = bytes.clone();
        bad[footer + at] ^= value;
        assert_eq!(open(bad), "sdt-reject-footer", "byte {at}");
    }
    // a footer of suite three that says type 1 is not read as one of suite one, and one that says type 0 is no unsigned footer
    let mut bad = bytes.clone();
    bad[footer + 112] = 1;
    assert_eq!(open(bad), "sdt-reject-signature-type");
    let mut bad = bytes.clone();
    bad[footer + 112] = 0;
    assert_eq!(open(bad), "sdt-reject-footer");
}

#[test]
fn the_suite_is_the_containers_so_a_secret_of_32_bytes_opens_a_container_of_either_suite() {
    let v1 = keyset();
    let v3 = keyset_v3();
    assert_eq!(*v1.bridge.slot_secret, *v3.bridge.slot_secret, "the fixtures hold the same secrets under both suites");
    assert_ne!(v1.bridge.slot_public(), v3.bridge.slot_public());
    // the slot is found by the id of the public key that the suite of the container makes from the secret
    assert!(open_bridge(sample(&v3), &v1).is_ok());
    assert!(open_bridge(sample(&v1), &v3).is_ok());
    let stranger = BridgeKey::generate(Suite::V3, &mut SeqRng::counting(200, 32)).unwrap();
    assert_eq!(open_with(sample(&v3), &stranger.slot_secret, &OpenOptions::default()).err().unwrap().code, "sdt-key-no-slot");
    assert_eq!(open_with(sample(&v1), &stranger.slot_secret, &OpenOptions::default()).err().unwrap().code, "sdt-key-no-slot");
}
