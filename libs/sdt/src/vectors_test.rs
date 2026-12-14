//! The test vectors of section 2.15 of the specification that apply to this cut: 1, 2, 3, 7, 8, 9, 10, 11,
//! 17 and 20 (14 to 16 are in `json_test.rs`; 4, 5, 6, 13, 18, 19 and 21 are about what the cut leaves
//! out, and `cut_test`-style refusals below say so). Each vector is a test whose name starts with its
//! number.

use crate::{
    error::Kind,
    fixtures::*,
    limits::Limits,
    prelude::{crc32c, decode_head, encode_head, Slot, SlotKind, SLOT_FOR_BRIDGE},
    reader::{OpenOptions, Verified},
    suite::Suite,
    text::{base64url, hex},
};

fn code(result: crate::Result<crate::Container<Vec<u8>>>) -> &'static str {
    result.expect_err("the container must be refused").code
}

fn stored_block(bytes: &[u8], block: usize) -> std::ops::Range<usize> {
    let (prelude, _) = decode_head(bytes).unwrap();
    let stride = prelude.stored_block_bytes() as usize;
    let start = prelude.data_off as usize + block * stride;
    start..start + stride
}

fn rewrite_head(bytes: &mut [u8], edit: impl FnOnce(&mut crate::prelude::Prelude, &mut Vec<Slot>)) {
    let (mut prelude, mut slots) = decode_head(bytes).unwrap();
    edit(&mut prelude, &mut slots);
    let head = encode_head(&prelude, &slots);
    bytes[..head.len()].copy_from_slice(&head);
}

// 1. Empty site

#[test]
fn vector_01_an_empty_site_is_a_head_one_meta_page_and_a_valid_root() {
    for keys in both() {
        let bytes = quick(&keys, &[]);
        let container = open_bridge(bytes.clone(), &keys).unwrap();
        let prelude = container.prelude();
        assert_eq!((prelude.block_count, prelude.tree_len), (0, 0));
        assert_eq!(container.manifest().files.len(), 0);
        assert_eq!(container.root(), Suite::V1.digest(&[]));
        assert_eq!(container.verify().unwrap(), Verified { blocks: 0, files: 0, bytes: 0 });
        assert_eq!(prelude.data_off % 4096, 0);
        assert_eq!(prelude.footer_off, prelude.data_off);
        assert_eq!(bytes.len() as u64, prelude.size_total);
        let manifest_len = manifest_text(&bytes, &keys).len();
        assert_eq!(prelude.meta_len as usize, 12 + 12 + manifest_len + 16, "one page: the frame, the nonce, the manifest, the tag");
    }
}

// 2. One file

#[test]
fn vector_02_one_file_is_one_shared_block_an_exact_range_and_an_etag() {
    for keys in both() {
        let page = b"<!doctype html><title>x</title><p>hello</p>\n".to_vec();
        let bytes = quick(&keys, &[("/index.html", page.clone())]);
        let container = open_bridge(bytes, &keys).unwrap();
        assert_eq!(container.prelude().block_count, 1);
        let row = container.find("/index.html").unwrap();
        let body = row.identity().unwrap();
        assert_eq!((body.block, body.offset, body.length), (0, 0, page.len() as u64));
        assert_eq!(container.read_body(body).unwrap(), page);
        assert_eq!(container.read_range(body, 5, 15).unwrap(), page[5..15]);
        assert_eq!(container.read_range(body, 0, 0).unwrap(), b"");
        assert_eq!(container.read_range(body, 0, page.len() as u64).unwrap(), page);
        assert!(container.read_range(body, 0, page.len() as u64 + 1).is_err());
        let sha = Suite::V1.digest(&[&page]);
        assert_eq!(row.etag, base64url(&sha[..16]));
        assert_eq!(row.etag.len(), 22);
        assert_eq!(row.content_type, "text/html; charset=utf-8");
        assert_eq!(container.manifest().entry.as_deref(), Some("/index.html"));
    }
}

// 3. A site of 2,000 files

fn site_of_2000(large_bytes: usize, large_files: usize) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for folder in 0..19 {
        for file in 0..100 {
            files.push((format!("/d{folder:02}/f{file:03}.txt"), pseudo(1000, (folder * 100 + file) as u64)));
        }
    }
    for file in 0..(2000 - 1900 - large_files) {
        files.push((format!("/z/f{file:03}.txt"), pseudo(1000, 5000 + file as u64)));
    }
    for file in 0..large_files {
        files.push((format!("/big/m{file:03}.bin"), pseudo(large_bytes, 9000 + file as u64)));
    }
    files
}

#[test]
fn vector_03_a_site_of_2000_files_follows_the_placement_rule_and_verifies() {
    let keys = keyset();
    let mut build = build(&keys);
    build.block_log2 = 18;
    let files = site_of_2000(100 * 1024, 10);
    assert_eq!(files.len(), 2000);
    let (bytes, written) = make(&build, &keys, &owned_inputs(files.clone()), true, &Limits::default()).unwrap();
    let container = open_bridge(bytes, &keys).unwrap();
    let manifest = container.manifest();
    assert_eq!(manifest.files.len(), 2000);
    assert_eq!(written.files, 2000);
    // The 1,990 files of 1000 bytes in /d00/ to /d18/ and /z/ share blocks whatever their folder: 262 files fill a
    // block of 262,144 bytes, so they take 8 blocks, the first ones of the container. /big/ holds 10 bodies of
    // 100 KiB, each over a quarter of a 256 KiB block: one block each, after the shared blocks.
    assert_eq!(manifest.block_count, 10 + 8);
    let block = 1u64 << 18;
    for row in &manifest.files {
        let body = row.identity().unwrap();
        if body.length <= block / 4 {
            assert!(body.offset + body.length <= block, "{}: a small body crosses a block boundary", row.path);
        } else {
            assert_eq!(body.offset, 0, "{}: a large body starts at a block boundary", row.path);
        }
    }
    let small_blocks: std::collections::BTreeSet<u64> = manifest.files.iter().filter(|row| row.identity().unwrap().length <= block / 4).map(|row| row.identity().unwrap().block).collect();
    assert_eq!(small_blocks.len(), 8, "the 1,990 small files share 8 blocks, whatever their folder");
    let first_folder: std::collections::BTreeSet<u64> = manifest.files.iter().filter(|row| row.path.starts_with("/d00/")).map(|row| row.identity().unwrap().block).collect();
    let second_folder: std::collections::BTreeSet<u64> = manifest.files.iter().filter(|row| row.path.starts_with("/d01/")).map(|row| row.identity().unwrap().block).collect();
    assert_eq!(first_folder, second_folder, "two folders of 100 small files each fit one block together");
    let verified = container.verify().unwrap();
    assert_eq!(verified.files, 2000);
    assert_eq!(verified.blocks, 18);
    assert_eq!(verified.bytes, files.iter().map(|(_, bytes)| bytes.len() as u64).sum::<u64>());
}

#[test]
#[cfg_attr(not(feature = "slow-tests"), ignore = "52 MiB; run in release: cargo test --release -p azlin-sdt --features slow-tests")]
fn vector_03_the_full_size_site_of_50_mb_and_2000_files() {
    let keys = keyset();
    let files = site_of_2000(512 * 1024, 100);
    let total: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
    assert!(total > 50 * 1024 * 1024);
    let (bytes, _) = make(&build(&keys), &keys, &owned_inputs(files), true, &Limits::default()).unwrap();
    let container = open_bridge(bytes, &keys).unwrap();
    assert_eq!(container.manifest().files.len(), 2000);
    // 1,900 small files of 1000 bytes take 2 shared blocks of 1 MiB, and 100 large bodies of 512 KiB (half a block)
    // take one block each.
    assert_eq!(container.prelude().block_count, 2 + 100);
    assert_eq!(container.verify().unwrap().bytes, total as u64);
}

// 3b. A folder for every page

#[test]
fn vector_03_a_site_with_a_folder_for_every_page_is_not_a_block_for_every_page() {
    let keys = keyset();
    let files: Vec<(String, Vec<u8>)> = (0..300).map(|number| (format!("/post-{number:03}/index.html"), pseudo(1000, 7000 + number as u64))).collect();
    let (bytes, written) = make(&build(&keys), &keys, &owned_inputs(files.clone()), true, &Limits::default()).unwrap();
    assert!(written.size_total < 10 * 1024 * 1024, "300 pages of 1000 bytes made a file of {} bytes", written.size_total);
    assert_eq!(written.block_count, 1);
    let container = open_bridge(bytes, &keys).unwrap();
    assert_eq!(container.verify().unwrap().files, 300);
    // Every read opens the whole block, which is slow without optimisation: six files are read back, not 300.
    for (path, body) in files.iter().step_by(60).chain(files.last()) {
        let row = container.find(path).unwrap();
        assert_eq!(&container.read_body(row.identity().unwrap()).unwrap(), body, "{path}");
    }
}

// 10b. What a changed file costs when folders share blocks

#[test]
fn vector_10_a_file_that_grows_moves_the_small_files_after_it_and_no_large_body() {
    for keys in both() {
        let mut build = build(&keys);
        build.block_log2 = 18;
        // 600 files of 1000 bytes in 6 folders: 262 files fill a block of 262,144 bytes, so blocks 0 to 2 hold them
        // (262, 262 and 76 files). The two large bodies of 300,000 bytes come after them, 2 blocks each: blocks 3 and 4
        // for /0big.bin and blocks 5 and 6 for /zz/big.bin.
        let mut base: Vec<(String, Vec<u8>)> = Vec::new();
        for folder in 0..6 {
            for file in 0..100 {
                base.push((format!("/d{folder}/f{file:03}.txt"), pseudo(1000, (folder * 100 + file) as u64)));
            }
        }
        base.push(("/0big.bin".to_string(), pseudo(300_000, 1)));
        base.push(("/zz/big.bin".to_string(), pseudo(300_000, 2)));
        let make_with = |files: &[(String, Vec<u8>)]| make(&build, &keys, &owned_inputs(files.to_vec()), true, &Limits::default()).unwrap().0;
        let first = make_with(&base);
        let (prelude, _) = decode_head(&first).unwrap();
        let count = prelude.block_count as usize;
        assert_eq!(count, 3 + 2 + 2, "three shared blocks, two blocks for /0big.bin, two for /zz/big.bin");
        let differing = |changed: &[(String, Vec<u8>)]| -> Vec<usize> {
            let other = make_with(changed);
            assert_eq!(decode_head(&other).unwrap().0.block_count as usize, count);
            (0..count).filter(|block| first[stored_block(&first, *block)] != other[stored_block(&other, *block)]).collect()
        };
        let at = base.iter().position(|(path, _)| path == "/d0/f000.txt").unwrap();
        // One byte more fits the slack of the block (262,000 bytes of 262,144): only that block changes.
        let mut one_byte = base.clone();
        one_byte[at].1.push(b'!');
        assert_eq!(differing(&one_byte), vec![0]);
        // 200 bytes more do not fit: the last file of the block moves on, and so does every shared block after it.
        let mut more = base.clone();
        more[at].1.extend_from_slice(&[b'!'; 200]);
        assert_eq!(differing(&more), vec![0, 1, 2], "the shared blocks from the changed one to the last; the large bodies stay");
    }
}

#[test]
#[cfg_attr(not(feature = "slow-tests"), ignore = "prints the size of a container for shapes of site; run in release: cargo test --release -p azlin-sdt --features slow-tests -- --nocapture sizes_of_shapes")]
fn sizes_of_shapes_of_site_are_printed() {
    let keys = keyset();
    let flat = |files: usize| -> Vec<(String, Vec<u8>)> { (0..files).map(|file| (format!("/f{file}.html"), vec![b'a'; 1000])).collect() };
    let tree = |folders: usize, files: usize| -> Vec<(String, Vec<u8>)> {
        (0..folders).flat_map(|folder| (0..files).map(move |file| (format!("/d{folder}/f{file}.html"), vec![b'a'; 1000]))).collect()
    };
    // A page of 5000 bytes with an image of 300,000 bytes in its folder, for every one of 300 folders.
    let pages_with_images = || -> Vec<(String, Vec<u8>)> {
        (0..300)
            .flat_map(|page| {
                [(format!("/post-{page:03}/cover.jpg"), pseudo(300_000, 100 + page as u64)), (format!("/post-{page:03}/index.html"), vec![b'h'; 5000])]
            })
            .collect()
    };
    type Shape<'a> = (&'a str, u8, Vec<(String, Vec<u8>)>);
    let shapes: Vec<Shape<'_>> = vec![
        ("3 files in one folder", 20, flat(3)),
        ("3 files in 3 folders", 20, tree(3, 1)),
        ("300 files in one folder", 20, flat(300)),
        ("300 files in 30 folders", 20, tree(30, 10)),
        ("300 files in 300 folders", 20, tree(300, 1)),
        ("600 files in 600 folders", 20, tree(600, 1)),
        ("one file of 64 MiB", 20, vec![("/big.bin".to_string(), pseudo(64 << 20, 1))]),
        ("300 pages of 5000 bytes, each with an image of 300000 bytes", 20, pages_with_images()),
        ("300 pages of 5000 bytes, each with an image of 300000 bytes, blocks of 2^18", 18, pages_with_images()),
        ("3 files in 3 folders, blocks of 2^18", 18, tree(3, 1)),
    ];
    for (label, block_log2, files) in shapes {
        let plain: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
        let started = std::time::Instant::now();
        let mut build = build(&keys);
        build.block_log2 = block_log2;
        match make(&build, &keys, &owned_inputs(files), true, &Limits::default()) {
            Ok((bytes, written)) => println!("SIZE {label}: plain bytes {plain}, file bytes {}, blocks {}, {} ms", bytes.len(), written.block_count, started.elapsed().as_millis()),
            Err(error) => println!("SIZE {label}: plain bytes {plain}, refused: {error}"),
        }
    }
}

// 7. Three slots

#[test]
fn vector_07_the_bridge_and_the_owner_open_the_same_container_and_a_wrong_key_fails_closed() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", b"<p>one</p>".to_vec())]);
        let by_bridge = open_with(bytes.clone(), &keys.bridge.slot_secret, &OpenOptions::default()).unwrap();
        let by_owner = open_with(bytes.clone(), &keys.owner.slot_secret, &OpenOptions::default()).unwrap();
        assert_eq!((by_bridge.opened_by(), by_owner.opened_by()), (0, 1));
        assert_eq!(by_bridge.slots()[0].flags & SLOT_FOR_BRIDGE, SLOT_FOR_BRIDGE);
        assert_eq!(by_owner.slots()[1].flags & SLOT_FOR_BRIDGE, 0);
        assert_eq!(by_bridge.manifest(), by_owner.manifest());
        let body = by_bridge.find("/index.html").unwrap().identity().unwrap().clone();
        assert_eq!(by_bridge.read_body(&body).unwrap(), by_owner.read_body(&body).unwrap());

        let stranger = [0x5a; 32];
        let error = open_with(bytes.clone(), &stranger, &OpenOptions::default()).err().unwrap();
        assert_eq!((error.kind, error.code), (Kind::Key, "sdt-key-no-slot"));

        // The bridge's wrap is damaged: the bridge fails closed, the owner's slot still opens.
        let mut damaged = bytes.clone();
        rewrite_head(&mut damaged, |_, slots| slots[0].wrap[40] ^= 1);
        assert_eq!(code(open_with(damaged.clone(), &keys.bridge.slot_secret, &OpenOptions::default())), "sdt-key-unwrap");
        assert!(open_with(damaged, &keys.owner.slot_secret, &OpenOptions::default()).is_ok());

        // A slot of the type `sym` (for a browser) is not in this cut: it is skipped, never opened.
        let mut browser = bytes.clone();
        rewrite_head(&mut browser, |_, slots| slots[0].kind = SlotKind::Sym);
        assert_eq!(code(open_with(browser.clone(), &keys.bridge.slot_secret, &OpenOptions::default())), "sdt-key-no-slot");
        assert!(open_with(browser, &keys.owner.slot_secret, &OpenOptions::default()).is_ok());

        // A slot type nobody knows is refused outright (rule 2).
        let mut unknown = bytes;
        unknown[256] = 9;
        unknown[52..56].fill(0);
        let crc = crc32c(&unknown[..4096]);
        unknown[52..56].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(code(open_bridge(unknown, &keys)), "sdt-reject-slot-type");
    }
}

// 8. Fixed inputs, fixed container id: the same bytes on every platform

fn fixed_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("/index.html", b"<!doctype html><title>fixed</title><link rel=stylesheet href=/style.css>\n".to_vec()),
        ("/style.css", b"body{margin:0}\n".to_vec()),
        ("/img/logo.bin", pseudo(300_000, 42)),
        ("/img/small.bin", pseudo(1000, 43)),
        ("/404.html", b"<p>nothing here</p>\n".to_vec()),
    ]
}

/// The SHA-256 of the whole file of `vector_08`, and its root. The first values came from run 48993005058 on
/// ubuntu-22.04 (x86_64) and were checked on macos-15 (aarch64). The placement rule changed, so these came from run
/// 49353721252 on ubuntu-22.04 (x86_64). They have not been run on another platform (CUT.md, "Tests").
const VECTOR_08_FILE_SHA256: &str = "e62aa496128c3d1dbe4e4e1d5ef1cd06a844888322c635b3da7bd79810385916";
const VECTOR_08_ROOT: &str = "ab48cada3056323fd9601a5211b69c7b7b570f24acf133e6e14cf8f3b47ba6a7";
/// The whole file of vector 8 under suite 3 (measured by run 49384352733, Linux x86-64): the slots and the footer differ from suite 1.
const VECTOR_08_V3_FILE_SHA256: &str = "aa0ffed101db6576902767f03e0e9074b768bd5774e0972741ccdeee88848cff";

#[test]
fn vector_08_fixed_inputs_give_the_same_bytes_on_every_platform() {
    let keys = keyset();
    let bytes = quick(&keys, &fixed_files());
    let again = quick(&keys, &fixed_files());
    assert_eq!(bytes, again, "the same inputs, the same keys and the same random stream make the same file");
    let file_hash = hex(&Suite::V1.digest(&[&bytes]));
    let container = open_bridge(bytes, &keys).unwrap();
    let root = hex(&container.root());
    assert_eq!((file_hash.as_str(), root.as_str()), (VECTOR_08_FILE_SHA256, VECTOR_08_ROOT), "pin these two values");
}

#[test]
fn vector_08_v3_fixed_inputs_give_the_same_bytes_under_suite_three_and_the_same_tree_as_under_suite_one() {
    let keys = keyset_v3();
    let bytes = quick(&keys, &fixed_files());
    let again = quick(&keys, &fixed_files());
    assert_eq!(bytes, again, "the same inputs, the same keys and the same random stream make the same file");
    let file_hash = hex(&Suite::V3.digest(&[&bytes]));
    let container = open_bridge(bytes, &keys).unwrap();
    let root = hex(&container.root());
    // The blocks are made of SHA-256 and AES-256-GCM in both suites, so the tree and its root are those of vector 8.
    assert_eq!((file_hash.as_str(), root.as_str()), (VECTOR_08_V3_FILE_SHA256, VECTOR_08_ROOT), "pin these two values");
}

// 9. The same tree with a new container id

#[test]
fn vector_09_a_new_container_id_changes_head_meta_and_footer_and_no_block() {
    for keys in both() {
        let files = fixed_files();
        let first = quick(&keys, &files);
        let mut other = build(&keys);
        other.container_id = [0xc2; 16];
        let (second, _) = make(&other, &keys, &inputs(&files), true, &Limits::default()).unwrap();
        let (a, _) = decode_head(&first).unwrap();
        let (b, _) = decode_head(&second).unwrap();
        assert_eq!((a.data_off, a.footer_off), (b.data_off, b.footer_off), "the grid is the same");
        let data = |bytes: &[u8], p: &crate::prelude::Prelude| bytes[p.data_off as usize..p.footer_off as usize].to_vec();
        assert_eq!(data(&first, &a), data(&second, &b), "every block is identical");
        let tree = |bytes: &[u8], p: &crate::prelude::Prelude| bytes[p.tree_off as usize..(p.tree_off + u64::from(p.tree_len)) as usize].to_vec();
        assert_eq!(tree(&first, &a), tree(&second, &b), "identical blocks make an identical tree, so an identical root");
        assert_ne!(first[..a.meta_off as usize], second[..b.meta_off as usize]);
        assert_ne!(first[a.meta_off as usize..a.tree_off as usize], second[b.meta_off as usize..b.tree_off as usize]);
        assert_ne!(first[a.footer_off as usize..], second[b.footer_off as usize..]);
    }
}

// 10. One file changed

#[test]
fn vector_10_one_changed_file_changes_exactly_the_blocks_that_held_the_change() {
    for keys in both() {
        let mut build = build(&keys);
        build.block_log2 = 18;
        let block_bytes = 1u64 << 18;
        let base = vec![
            ("/a/one.txt", pseudo(500, 1)),
            ("/a/two.txt", pseudo(600, 2)),
            ("/b/three.txt", pseudo(700, 3)),
            ("/big.bin", pseudo(200_000, 4)),
            ("/huge.bin", pseudo(600_000, 5)),
        ];
        let make_with = |files: &[(&str, Vec<u8>)]| make(&build, &keys, &inputs(files), true, &Limits::default()).unwrap().0;
        let first = make_with(&base);
        let container = open_bridge(first.clone(), &keys).unwrap();
        let differing = |a: &[u8], b: &[u8]| -> Vec<usize> {
            let count = decode_head(a).unwrap().0.block_count as usize;
            assert_eq!(count, decode_head(b).unwrap().0.block_count as usize);
            (0..count).filter(|block| a[stored_block(a, *block)] != b[stored_block(b, *block)]).collect()
        };
        for path in ["/a/one.txt", "/a/two.txt", "/b/three.txt", "/big.bin", "/huge.bin"] {
            let index = base.iter().position(|(p, _)| *p == path).unwrap();
            let mut files = base.clone();
            let middle = files[index].1.len() / 2;
            files[index].1[middle] ^= 0x55;
            let body = container.find(path).unwrap().identity().unwrap();
            let held = (body.block + (body.offset + middle as u64) / block_bytes) as usize;
            assert_eq!(differing(&first, &make_with(&files)), vec![held], "{path}: exactly the block that held the changed byte differs");
        }
        // A file that grows by a byte moves the files after it inside the same shared block, and no other block.
        let mut grown = base.clone();
        grown[0].1.push(b'!');
        let one = container.find("/a/one.txt").unwrap().identity().unwrap().block as usize;
        assert_eq!(differing(&first, &make_with(&grown)), vec![one]);
    }
}

// 11. The tamper set

#[test]
fn vector_11_a_flipped_bit_in_a_block_is_refused_by_the_leaf_and_the_tag() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", pseudo(5000, 1)), ("/x/a.bin", pseudo(400_000, 2))]);
        let (prelude, _) = decode_head(&bytes).unwrap();
        for block in 0..prelude.block_count as usize {
            let mut bad = bytes.clone();
            let at = stored_block(&bad, block).start + 77;
            bad[at] ^= 1;
            let container = open_bridge(bad, &keys).unwrap();
            let error = container.verify().unwrap_err();
            assert_eq!((error.rule, error.code), (6, "sdt-reject-leaf"), "block {block}");
            assert!(container.read_block(block as u64).is_err());
        }
    }
}

#[test]
fn vector_11_a_flipped_bit_in_the_tag_of_a_block_is_refused_too() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", pseudo(5000, 1))]);
        let mut bad = bytes;
        let range = stored_block(&bad, 0);
        bad[range.end - 1] ^= 1;
        assert_eq!(open_bridge(bad, &keys).unwrap().verify().unwrap_err().code, "sdt-reject-leaf");
    }
}

#[test]
fn vector_11_a_swapped_pair_of_blocks_is_refused() {
    for keys in both() {
        let bytes = quick(&keys, &[("/a/x.bin", pseudo(400_000, 1)), ("/b/y.bin", pseudo(400_000, 2))]);
        let mut bad = bytes;
        let (first, second) = (stored_block(&bad, 0), stored_block(&bad, 1));
        let a = bad[first.clone()].to_vec();
        let b = bad[second.clone()].to_vec();
        bad[first].copy_from_slice(&b);
        bad[second].copy_from_slice(&a);
        let container = open_bridge(bad, &keys).unwrap();
        assert_eq!(container.verify().unwrap_err().code, "sdt-reject-leaf");
    }
}

#[test]
fn vector_11_a_truncation_and_an_addition_are_refused() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", pseudo(5000, 1))]);
        let mut short = bytes.clone();
        short.truncate(bytes.len() - 10);
        assert_eq!(code(open_bridge(short, &keys)), "sdt-reject-size");
        assert_eq!(code(open_bridge(bytes[..100].to_vec(), &keys)), "sdt-reject-truncated");
        let mut long = bytes.clone();
        long.push(0);
        assert_eq!(code(open_bridge(long, &keys)), "sdt-reject-size");
        assert_eq!(code(open_bridge(Vec::new(), &keys)), "sdt-reject-truncated");
    }
}

#[test]
fn vector_11_a_wrong_slot_is_refused() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", pseudo(50, 1))]);
        assert_eq!(code(open_with(bytes, &[1u8; 32], &OpenOptions::default())), "sdt-key-no-slot");
    }
}

#[test]
fn vector_11_a_duplicate_path_a_dotdot_path_and_a_case_twin_are_refused() {
    for keys in both() {
        let bytes = quick(&keys, &[("/a.txt", b"a".to_vec()), ("/b.txt", b"b".to_vec())]);
        assert!(open_bridge(forge_replace(&bytes, &keys, "\"path\":\"/b.txt\"", "\"path\":\"/b.txt\""), &keys).is_ok());
        let duplicate = open_bridge(forge_replace(&bytes, &keys, "\"path\":\"/b.txt\"", "\"path\":\"/a.txt\""), &keys);
        assert_eq!(code(duplicate), "sdt-reject-path-duplicate");
        let dotdot = open_bridge(forge_replace(&bytes, &keys, "\"path\":\"/b.txt\"", "\"path\":\"/x/../b.txt\""), &keys);
        assert_eq!(code(dotdot), "sdt-reject-path-segment");
        let twin = open_bridge(forge_replace(&bytes, &keys, "\"path\":\"/b.txt\"", "\"path\":\"/A.txt\""), &keys);
        assert_eq!(code(twin), "sdt-reject-path-case");
        let relative = open_bridge(forge_replace(&bytes, &keys, "\"path\":\"/b.txt\"", "\"path\":\"b.txt\""), &keys);
        assert_eq!(code(relative), "sdt-reject-path-form");
    }
}

#[test]
fn vector_11_an_unknown_critical_field_is_refused_and_an_unknown_ordinary_one_is_not() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", b"x".to_vec())]);
        let critical = open_bridge(forge_replace(&bytes, &keys, "\"format\":1,", "\"format\":1,\"crit\":[\"quantum\"],"), &keys);
        assert_eq!(code(critical), "sdt-reject-crit-name");
        assert!(open_bridge(forge_replace(&bytes, &keys, "\"format\":1,", "\"format\":1,\"future\":{\"a\":1},"), &keys).is_ok());
    }
}

#[test]
fn vector_11_a_header_outside_the_list_is_refused_because_this_cut_has_no_header_list() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", b"x".to_vec())]);
        let forged = forge_replace(&bytes, &keys, "\"kind\":\"file\"", "\"kind\":\"file\",\"headers\":{\"X-Evil\":\"1\"}");
        let error = open_bridge(forged, &keys).err().unwrap();
        assert_eq!((error.kind, error.code), (Kind::NotInCut, "sdt-not-in-cut"));
    }
}

#[test]
fn vector_11_the_head_the_footer_and_meta_are_checked() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", pseudo(100, 1)), ("/big.bin", pseudo(300_000, 2))]);
        let (prelude, _) = decode_head(&bytes).unwrap();
        assert_eq!(prelude.block_count, 2);
        let flip = |at: usize| {
            let mut bad = bytes.clone();
            bad[at] ^= 1;
            code(open_bridge(bad, &keys))
        };
        assert_eq!(flip(0), "sdt-reject-magic");
        assert_eq!(flip(16), "sdt-reject-head-crc");
        assert_eq!(flip(prelude.meta_off as usize + 20), "sdt-reject-meta-hash");
        assert_eq!(flip(prelude.footer_off as usize), "sdt-reject-footer");
        assert_eq!(flip(prelude.footer_off as usize + 96), "sdt-reject-ids");
        let signature_at = if keys.owner.suite == Suite::V3 { 256 + 2624 + 50 } else { 160 };
        assert_eq!(flip(prelude.footer_off as usize + signature_at), "sdt-reject-signature");
        assert_eq!(flip(prelude.tree_off as usize + 3), "sdt-reject-tree");
        let set = |at: usize, value: u8| {
            let mut bad = bytes.clone();
            bad[at] = value;
            code(open_bridge(bad, &keys))
        };
        assert_eq!(set(8, 2), "sdt-reject-major");
        assert_eq!(set(12, 1), "sdt-reject-crit");
        assert_eq!(set(48, 9), "sdt-reject-suite");
        assert_eq!(set(48, 2), "sdt-reject-suite");
        assert_eq!(set(48, 4), "sdt-reject-suite");
        assert_eq!(set(49, 17), "sdt-reject-block-log2");
        assert_eq!(set(49, 23), "sdt-reject-block-log2");
        assert_eq!(set(50, 0), "sdt-reject-slots");
        assert_eq!(set(51, 1), "sdt-reject-slots");
    }
}

// 17. Scope

#[test]
fn vector_17_a_start_url_a_file_or_a_scope_outside_the_scope_is_refused_and_the_edge_passes() {
    for keys in both() {
        let bytes = quick(&keys, &[("/docs/a.html", b"a".to_vec()), ("/docs/deeper/b.html", b"b".to_vec())]);
        let at_the_edge = forge(&bytes, &keys, |text| text.replace("\"start_url\":\"/\"", "\"start_url\":\"/docs/\"").replace("\"scope\":\"/\"", "\"scope\":\"/docs/\""));
        assert!(open_bridge(at_the_edge, &keys).is_ok());
        let start_outside = forge_replace(&bytes, &keys, "\"scope\":\"/\"", "\"scope\":\"/docs/\"");
        let error = open_bridge(start_outside, &keys).err().unwrap();
        assert_eq!((error.rule, error.code), (16, "sdt-reject-scope"));
        let file_outside = quick(&keys, &[("/docs/a.html", b"a".to_vec()), ("/other.html", b"b".to_vec())]);
        let forged = forge(&file_outside, &keys, |text| text.replace("\"start_url\":\"/\"", "\"start_url\":\"/docs/\"").replace("\"scope\":\"/\"", "\"scope\":\"/docs/\""));
        let error = open_bridge(forged, &keys).err().unwrap();
        assert_eq!((error.rule, error.code), (16, "sdt-reject-scope"));
        for member in ["routes", "urls"] {
            let forged = forge_replace(&bytes, &keys, "\"format\":1,", &format!("\"format\":1,\"{member}\":[{{\"path\":\"/elsewhere\"}}],"));
            assert_eq!(open_bridge(forged, &keys).err().unwrap().kind, Kind::NotInCut, "{member} are not in this cut");
        }
    }
}

// 20. Closure

#[test]
fn vector_20_a_missing_entry_page_or_icon_is_refused_and_a_present_one_passes() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", b"i".to_vec()), ("/404.html", b"n".to_vec()), ("/icon.png", b"p".to_vec())]);
        assert!(open_bridge(bytes.clone(), &keys).is_ok());
        let present = forge_replace(&bytes, &keys, "\"scope\":\"/\"", "\"scope\":\"/\",\"icons\":[{\"src\":\"/icon.png\"}]");
        assert!(open_bridge(present, &keys).is_ok());
        let cases = [
            ("\"entry\":\"/index.html\"", "\"entry\":\"/missing.html\""),
            ("\"not_found\":\"/404.html\"", "\"not_found\":\"/missing.html\""),
            ("\"scope\":\"/\"", "\"scope\":\"/\",\"icons\":[{\"src\":\"/missing.png\"}]"),
        ];
        for (from, to) in cases {
            let error = open_bridge(forge_replace(&bytes, &keys, from, to), &keys).err().unwrap();
            assert_eq!((error.rule, error.code), (17, "sdt-reject-closure"), "{to}");
        }
    }
}

// What the cut leaves out is refused, never guessed (vectors 4, 5, 6, 13, 18, 19, 21 and the rest)

#[test]
fn what_the_cut_leaves_out_is_refused_as_not_in_the_cut() {
    for keys in both() {
        let bytes = quick(&keys, &[("/index.html", b"i".to_vec())]);
        let cases = [
            ("variants (vector 4)", "\"enc\":\"identity\"", "\"enc\":\"gzip\""),
            ("an alias (vector 5)", "\"kind\":\"file\"", "\"kind\":\"alias\""),
            ("a redirect (vector 5)", "\"kind\":\"file\"", "\"kind\":\"redirect\""),
            ("a gone row (vector 5)", "\"kind\":\"file\"", "\"kind\":\"gone\""),
            ("a status (vector 5)", "\"kind\":\"file\"", "\"kind\":\"file\",\"status\":404"),
            ("a clean URL rule (vector 5)", "\"trailing_slash\":\"keep\"", "\"trailing_slash\":\"drop\""),
            ("negotiation (vector 6)", "\"format\":1,", "\"format\":1,\"negotiate\":{},"),
            ("routes (vector 18)", "\"format\":1,", "\"format\":1,\"routes\":[],"),
            ("requires", "\"format\":1,", "\"format\":1,\"requires\":[],"),
            ("a service worker", "\"format\":1,", "\"format\":1,\"serviceworker\":\"/sw.js\","),
            ("redirects", "\"format\":1,", "\"format\":1,\"redirects\":[],"),
            ("a manifest in pages", "\"files\":[{", "\"files\":{\"pages\":1},\"unused\":[{"),
        ];
        for (what, from, to) in cases {
            let error = open_bridge(forge_replace(&bytes, &keys, from, to), &keys).err().unwrap_or_else(|| panic!("{what} must be refused"));
            assert_eq!(error.kind, Kind::NotInCut, "{what}: {error}");
        }
    }
}
