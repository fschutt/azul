use std::cell::Cell;

use super::*;
use crate::{error::Kind, fixtures::*, source::Content};

/// The path, the block, the offset in it and the length of one body.
type Placement = (String, u64, u64, u64);

fn placements(files: &[(&str, Vec<u8>)], block_log2: u8) -> (Vec<Placement>, Vec<Vec<u8>>) {
    let list = inputs(files);
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|a, b| list[*a].path.cmp(&list[*b].path));
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let placed = pack(&list, &order, Suite::V1, block_log2, &Limits::default(), &mut |index, plain| {
        assert_eq!(index as usize, blocks.len(), "the blocks come in order");
        blocks.push(plain.to_vec());
        Ok(())
    })
    .unwrap();
    let rows = placed.iter().map(|place| (list[place.input].path.clone(), place.block, place.offset, place.length)).collect();
    (rows, blocks)
}

#[test]
fn small_bodies_share_a_block_in_path_order_whatever_their_folder() {
    let (rows, blocks) = placements(&[("/b/1", vec![2; 300]), ("/a/2", vec![1; 200]), ("/a/1", vec![9; 100])], 18);
    assert_eq!(rows, vec![("/a/1".to_string(), 0, 0, 100), ("/a/2".to_string(), 0, 100, 200), ("/b/1".to_string(), 0, 300, 300)]);
    assert_eq!(blocks.len(), 1);
    assert_eq!(&blocks[0][..100], &[9u8; 100][..]);
    assert_eq!(&blocks[0][100..300], &[1u8; 200][..]);
    assert_eq!(&blocks[0][300..600], &[2u8; 300][..]);
    assert!(blocks[0][600..].iter().all(|byte| *byte == 0), "the rest of a shared block is zeros");
    assert!(blocks.iter().all(|block| block.len() == 1 << 18));
}

#[test]
fn three_hundred_folders_of_one_small_file_each_need_one_block_not_three_hundred() {
    // The usual layout of a site that has a folder for every page: /post-000/index.html, /post-001/index.html, ...
    let files: Vec<(String, Vec<u8>)> = (0..300).map(|number| (format!("/post-{number:03}/index.html"), vec![b'a'; 1000])).collect();
    let borrowed: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.clone())).collect();
    let list = inputs(&borrowed);
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|a, b| list[*a].path.cmp(&list[*b].path));
    let mut blocks = 0u64;
    let placed = pack(&list, &order, Suite::V1, DEFAULT_BLOCK_LOG2, &Limits::default(), &mut |index, plain| {
        assert_eq!(index, blocks, "the blocks come in order");
        assert_eq!(plain.len(), 1 << DEFAULT_BLOCK_LOG2);
        blocks += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(placed.len(), 300);
    assert!(blocks << DEFAULT_BLOCK_LOG2 <= 10 * 1024 * 1024, "{blocks} blocks of 1 MiB for 300,000 bytes of files");
    assert_eq!(blocks, 1, "300,000 bytes fit one block of 1 MiB");
}

#[test]
fn a_small_body_that_does_not_fit_starts_the_next_block_in_another_folder_too() {
    let files: Vec<(String, Vec<u8>)> = (1..=5).map(|index| (format!("/f{index}/page"), vec![index as u8; 60_000])).collect();
    let borrowed: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.clone())).collect();
    let (rows, blocks) = placements(&borrowed, 18);
    let places: Vec<(u64, u64)> = rows.iter().map(|row| (row.1, row.2)).collect();
    assert_eq!(places, vec![(0, 0), (0, 60_000), (0, 120_000), (0, 180_000), (1, 0)]);
    assert_eq!(blocks.len(), 2);
}

#[test]
fn a_large_body_between_two_folders_of_small_bodies_does_not_end_the_shared_block() {
    let quarter = (1usize << 18) / 4;
    let (rows, blocks) = placements(&[("/a/small", vec![1; 10]), ("/b/large", vec![2; quarter + 1]), ("/c/small", vec![3; 10])], 18);
    assert_eq!(rows[0], ("/a/small".to_string(), 0, 0, 10));
    assert_eq!(rows[1], ("/b/large".to_string(), 1, 0, quarter as u64 + 1), "the large bodies come after the shared blocks");
    assert_eq!(rows[2], ("/c/small".to_string(), 0, 10, 10), "the small body after a large one goes on in the shared block");
    assert_eq!(blocks.len(), 2);
    assert_eq!(&blocks[0][..10], &[1u8; 10][..]);
    assert_eq!(&blocks[0][10..20], &[3u8; 10][..]);
}

#[test]
fn a_page_with_an_image_in_every_folder_costs_a_block_for_the_image_and_none_for_the_page() {
    // /post-000/cover.jpg of 300,000 bytes (a large body: over a quarter of 1 MiB) and /post-000/index.html of 5000 bytes.
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for number in 0..300 {
        files.push((format!("/post-{number:03}/cover.jpg"), vec![b'j'; 300_000]));
        files.push((format!("/post-{number:03}/index.html"), vec![b'h'; 5000]));
    }
    let borrowed: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.clone())).collect();
    let list = inputs(&borrowed);
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|a, b| list[*a].path.cmp(&list[*b].path));
    let mut blocks = 0u64;
    let placed = pack(&list, &order, Suite::V1, DEFAULT_BLOCK_LOG2, &Limits::default(), &mut |index, plain| {
        assert_eq!(index, blocks, "the blocks come in order");
        assert_eq!(plain.len(), 1 << DEFAULT_BLOCK_LOG2);
        blocks += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(placed.len(), 600);
    // 300 pages of 5000 bytes fill 209 to a block: 2 shared blocks. Each image takes a block of its own.
    assert_eq!(blocks, 2 + 300, "the pages share two blocks; with a block ended at every image it would be 600");
    let paths: Vec<&str> = placed.iter().map(|place| list[place.input].path.as_str()).collect();
    let mut sorted = paths.clone();
    sorted.sort_unstable();
    assert_eq!(paths, sorted, "the rows stay in path order");
}

#[test]
fn a_small_body_that_does_not_fit_starts_the_next_block() {
    let files: Vec<(String, Vec<u8>)> = (1..=5).map(|index| (format!("/a/{index}"), vec![index as u8; 60_000])).collect();
    let borrowed: Vec<(&str, Vec<u8>)> = files.iter().map(|(path, bytes)| (path.as_str(), bytes.clone())).collect();
    let (rows, blocks) = placements(&borrowed, 18);
    let places: Vec<(u64, u64)> = rows.iter().map(|row| (row.1, row.2)).collect();
    assert_eq!(places, vec![(0, 0), (0, 60_000), (0, 120_000), (0, 180_000), (1, 0)]);
    assert_eq!(blocks.len(), 2);
}

#[test]
fn a_body_of_a_quarter_block_is_small_and_one_byte_more_is_large() {
    let quarter = (1usize << 18) / 4;
    let (rows, blocks) = placements(&[("/a/quarter", vec![1; quarter]), ("/b/more", vec![2; quarter + 1]), ("/c/after", vec![3; 10])], 18);
    assert_eq!(rows[0], ("/a/quarter".to_string(), 0, 0, quarter as u64));
    assert_eq!(rows[1], ("/b/more".to_string(), 1, 0, quarter as u64 + 1), "a large body starts at a block boundary, after the shared blocks");
    assert_eq!(rows[2], ("/c/after".to_string(), 0, quarter as u64, 10), "a small body after a large one goes on in the shared block");
    assert_eq!(blocks.len(), 2);
    assert!(blocks[1][quarter + 1..].iter().all(|byte| *byte == 0), "the last block of a large body is padded with zeros");
}

#[test]
fn a_large_body_fills_whole_blocks_and_the_last_is_padded() {
    let (rows, blocks) = placements(&[("/a/big", pseudo(600_000, 1)), ("/a/small", vec![7; 10])], 18);
    assert_eq!(rows[0], ("/a/big".to_string(), 1, 0, 600_000), "the shared block comes first, so the large body starts at block 1");
    assert_eq!(rows[1], ("/a/small".to_string(), 0, 0, 10));
    assert_eq!(blocks.len(), 4, "600,000 bytes take 3 blocks of 262,144, and the small body one");
    let whole: Vec<u8> = blocks[1..4].concat();
    assert_eq!(&whole[..600_000], &pseudo(600_000, 1)[..]);
    assert!(whole[600_000..].iter().all(|byte| *byte == 0));
}

#[test]
fn an_empty_file_takes_no_block_and_is_at_block_0_offset_0() {
    let (rows, blocks) = placements(&[("/empty", Vec::new())], 18);
    assert_eq!(rows, vec![("/empty".to_string(), 0, 0, 0)]);
    assert!(blocks.is_empty());
}

#[test]
fn the_same_files_in_any_order_make_the_same_container() {
    for keys in both() {
        let files = vec![("/index.html", b"<p>i</p>".to_vec()), ("/a/b.css", b"b{}".to_vec()), ("/a/a.css", b"a{}".to_vec()), ("/z.bin", pseudo(300_000, 4))];
        let mut reversed = files.clone();
        reversed.reverse();
        assert_eq!(quick(&keys, &files), quick(&keys, &reversed));
    }
}

#[test]
fn the_summary_is_what_the_file_says() {
    for keys in both() {
        let build = build(&keys);
        let files = [("/index.html", b"<p>i</p>".to_vec()), ("/x.bin", pseudo(300_000, 4))];
        let (bytes, written) = make(&build, &keys, &inputs(&files), true, &Limits::default()).unwrap();
        assert_eq!(written.size_total, bytes.len() as u64);
        assert_eq!((written.block_count, written.files, written.version), (2, 2, 1));
        assert_eq!((written.site_id, written.container_id), (SITE_ID, CONTAINER_ID));
        assert_eq!(written.signer, Some(keys.owner.publisher()));
        let container = open_bridge(bytes, &keys).unwrap();
        assert_eq!(container.root(), written.root);
        assert_eq!(container.footer().meta_hash, written.meta_hash);
        let (_, unsigned) = make(&build, &keys, &inputs(&files), false, &Limits::default()).unwrap();
        assert_eq!(unsigned.signer, None);
    }
}

#[test]
fn the_front_page_and_the_404_page_are_found_by_name_or_named() {
    for keys in both() {
        let with = open_bridge(quick(&keys, &[("/index.html", b"i".to_vec()), ("/404.html", b"n".to_vec())]), &keys).unwrap();
        assert_eq!((with.manifest().entry.as_deref(), with.manifest().not_found.as_deref()), (Some("/index.html"), Some("/404.html")));
        let without = open_bridge(quick(&keys, &[("/other.html", b"i".to_vec())]), &keys).unwrap();
        assert_eq!((without.manifest().entry.as_deref(), without.manifest().not_found.as_deref()), (None, None));
        let mut named = build(&keys);
        named.entry = Some("/other.html".to_string());
        let (bytes, _) = make(&named, &keys, &inputs(&[("/other.html", b"i".to_vec())]), true, &Limits::default()).unwrap();
        assert_eq!(open_bridge(bytes, &keys).unwrap().manifest().entry.as_deref(), Some("/other.html"));
        named.entry = Some("/missing.html".to_string());
        let error = make(&named, &keys, &inputs(&[("/other.html", b"i".to_vec())]), true, &Limits::default()).unwrap_err();
        assert_eq!((error.rule, error.code), (17, "sdt-reject-closure"));
    }
}

#[test]
fn a_name_and_a_path_that_are_not_ascii_or_hold_quotes_round_trip() {
    for keys in both() {
        let mut named = build(&keys);
        named.name = "Größe \"des\" Hauses \\ 家".to_string();
        named.lang = Some("de".to_string());
        let (bytes, _) = make(&named, &keys, &inputs(&[("/größe/ü ö.html", b"x".to_vec()), ("/家.txt", b"y".to_vec())]), true, &Limits::default()).unwrap();
        let container = open_bridge(bytes, &keys).unwrap();
        assert_eq!(container.manifest().name, named.name);
        assert_eq!(container.manifest().lang.as_deref(), Some("de"));
        assert_eq!(container.read_body(container.find("/größe/ü ö.html").unwrap().identity().unwrap()).unwrap(), b"x");
        assert!(container.find("/家.txt").is_some());
    }
}

#[test]
fn a_name_that_looks_like_a_secret_is_refused_unless_the_owner_names_it() {
    let keys = keyset();
    for path in ["/.env", "/app/.env", "/key.pem", "/ssh/id_rsa", "/.git/config", "/a/.git/HEAD"] {
        let error = make(&build(&keys), &keys, &inputs(&[(path, b"secret".to_vec())]), true, &Limits::default()).unwrap_err();
        assert_eq!((error.kind, error.code), (Kind::SecretName, "sdt-secret-name"), "{path}");
        assert!(error.detail.contains(path), "{error}");
        let mut named = build(&keys);
        named.allow = vec![path.to_string()];
        assert!(make(&named, &keys, &inputs(&[(path, b"secret".to_vec())]), true, &Limits::default()).is_ok(), "{path} named by the owner");
    }
    for path in ["/environment.txt", "/envelope/pem.html", "/identity.html", "/gitignore"] {
        assert!(make(&build(&keys), &keys, &inputs(&[(path, b"fine".to_vec())]), true, &Limits::default()).is_ok(), "{path}");
    }
}

#[test]
fn the_caps_are_refused_with_the_setting_that_raises_them() {
    let keys = keyset();
    let one = inputs(&[("/index.html", b"hello".to_vec())]);
    let two = inputs(&[("/a.html", b"hello".to_vec()), ("/b.html", b"hello".to_vec())]);
    let go = |files: &[Input], limits: &Limits| make(&build(&keys), &keys, files, true, limits).unwrap_err();

    let error = go(&two, &Limits { entries: 1, ..Limits::default() });
    assert_eq!((error.kind, error.code), (Kind::TooLarge, "sdt-too-large"));
    assert!(error.detail.contains("the setting entries"), "{error}");

    let error = go(&one, &Limits { entry_bytes: 4, ..Limits::default() });
    assert!(error.detail.contains("the setting entry-bytes") && error.detail.contains("/index.html"), "{error}");

    let error = go(&two, &Limits { container_bytes: 9, ..Limits::default() });
    assert!(error.detail.contains("the files together") && error.detail.contains("the setting container-bytes"), "{error}");

    let error = go(&one, &Limits { container_bytes: 5000, ..Limits::default() });
    assert!(error.detail.contains("the container is") && error.detail.contains("the setting container-bytes"), "{error}");

    let error = go(&one, &Limits { manifest_bytes: 100, ..Limits::default() });
    assert!(error.detail.contains("the setting manifest-bytes"), "{error}");

    let error = go(&one, &Limits { path_bytes: 5, ..Limits::default() });
    assert_eq!(error.code, "sdt-reject-path-length");
}

#[test]
fn a_manifest_over_the_most_one_page_holds_is_not_in_the_cut_and_says_so() {
    let keys = keyset();
    let files: Vec<(String, Vec<u8>)> = (0..6000).map(|index| (format!("/f{index:05}.txt"), vec![b'x'])).collect();
    let error = make(&build(&keys), &keys, &owned_inputs(files), true, &Limits::default()).unwrap_err();
    assert_eq!((error.kind, error.code), (Kind::NotInCut, "sdt-not-in-cut"));
    assert!(error.detail.contains("6000 files") && error.detail.contains("several sealed pages"), "{error}");
}

#[test]
fn a_build_that_cannot_be_made_is_refused_with_a_code() {
    for keys in both() {
        let files = inputs(&[("/index.html", b"x".to_vec())]);
        let go = |change: &dyn Fn(&mut Build)| {
            let mut build = build(&keys);
            change(&mut build);
            make(&build, &keys, &files, true, &Limits::default()).unwrap_err().code
        };
        assert_eq!(go(&|b| b.recipients.clear()), "sdt-input-recipients");
        assert_eq!(go(&|b| b.recipients = vec![b.recipients[0].clone(); 17]), "sdt-input-recipients");
        assert_eq!(go(&|b| b.block_log2 = 17), "sdt-input-block-log2");
        assert_eq!(go(&|b| b.block_log2 = 23), "sdt-input-block-log2");
        assert_eq!(go(&|b| b.name.clear()), "sdt-input-name");
    }
}

#[test]
fn bad_paths_and_twin_paths_are_refused_before_a_file_is_read() {
    let keys = keyset();
    let go = |paths: &[&str]| {
        let list: Vec<(&str, Vec<u8>)> = paths.iter().map(|path| (*path, b"x".to_vec())).collect();
        make(&build(&keys), &keys, &inputs(&list), true, &Limits::default()).unwrap_err().code
    };
    assert_eq!(go(&["/a/../b"]), "sdt-reject-path-segment");
    assert_eq!(go(&["a.html"]), "sdt-reject-path-form");
    assert_eq!(go(&["/a\\b"]), "sdt-reject-path-char");
    assert_eq!(go(&["/a//b"]), "sdt-reject-path-segment");
    assert_eq!(go(&["/a.html", "/a.html"]), "sdt-reject-path-duplicate");
    assert_eq!(go(&["/a.html", "/A.HTML"]), "sdt-reject-path-case");
}

/// A file that reads one way the first time and another the second.
struct Shifty {
    calls: Cell<u32>,
}

impl Content for Shifty {
    fn len(&self) -> Result<u64> {
        Ok(5)
    }

    fn read(&self) -> Result<Vec<u8>> {
        self.calls.set(self.calls.get() + 1);
        Ok(if self.calls.get() == 1 { b"aaaaa".to_vec() } else { b"bbbbb".to_vec() })
    }
}

#[test]
fn a_file_that_changes_between_the_two_passes_is_refused() {
    let keys = keyset();
    let files = vec![Input { path: "/index.html".to_string(), content: Box::new(Shifty { calls: Cell::new(0) }) }];
    let error = make(&build(&keys), &keys, &files, true, &Limits::default()).unwrap_err();
    assert_eq!((error.kind, error.code), (Kind::Input, "sdt-input-changed"));
}

/// A file that is larger than it said.
struct Liar;

impl Content for Liar {
    fn len(&self) -> Result<u64> {
        Ok(3)
    }

    fn read(&self) -> Result<Vec<u8>> {
        Ok(vec![0; 10])
    }
}

#[test]
fn a_file_larger_than_its_size_is_held_to_the_cap_when_it_is_read() {
    let keys = keyset();
    let files = vec![Input { path: "/index.html".to_string(), content: Box::new(Liar) }];
    let limits = Limits { entry_bytes: 5, ..Limits::default() };
    let error = make(&build(&keys), &keys, &files, true, &limits).unwrap_err();
    assert_eq!(error.kind, Kind::TooLarge);
}

#[test]
fn the_files_are_read_one_at_a_time_and_a_failed_read_is_an_error() {
    struct Broken;
    impl Content for Broken {
        fn len(&self) -> Result<u64> {
            Ok(4)
        }
        fn read(&self) -> Result<Vec<u8>> {
            Err(SdtError::io("the disk went away"))
        }
    }
    let keys = keyset();
    let files = vec![Input { path: "/index.html".to_string(), content: Box::new(Broken) }];
    let error = make(&build(&keys), &keys, &files, true, &Limits::default()).unwrap_err();
    assert_eq!((error.kind, error.code), (Kind::Io, "sdt-io"));
}

#[test]
fn a_container_is_written_in_the_default_order_head_meta_tree_data_footer() {
    for keys in both() {
        let bytes = quick(&keys, &[("/a.bin", pseudo(300_000, 1)), ("/b.bin", pseudo(300_000, 2))]);
        let (prelude, slots) = crate::prelude::decode_head(&bytes).unwrap();
        assert_eq!(slots.len(), 2);
        assert_eq!(prelude.meta_off, 4096);
        assert_eq!(prelude.tree_off, prelude.meta_off + u64::from(prelude.meta_len));
        assert_eq!(prelude.tree_len, 3 * 32);
        assert!(prelude.data_off >= prelude.tree_off + u64::from(prelude.tree_len) && prelude.data_off % 4096 == 0);
        assert!(prelude.data_off - (prelude.tree_off + u64::from(prelude.tree_len)) < 4096);
        assert_eq!(prelude.footer_off, prelude.data_off + 2 * (1 << 20) + 2 * 16);
        assert_eq!(prelude.size_total, bytes.len() as u64);
        assert_eq!(bytes.len() as u64 - prelude.footer_off, crate::prelude::footer_bytes(keys.owner.suite, true) as u64, "the footer is the last bytes of the file");
        assert!(bytes[(prelude.tree_off + u64::from(prelude.tree_len)) as usize..prelude.data_off as usize].iter().all(|byte| *byte == 0));
    }
}

#[test]
fn a_recipient_key_of_another_suite_than_the_build_is_refused_before_anything_is_written() {
    for (keys, wrong) in [(keyset(), keyset_v3()), (keyset_v3(), keyset())] {
        let mut build = build(&keys);
        build.recipients = vec![Recipient { public: keys.bridge.slot_public(), for_bridge: true }, Recipient { public: wrong.bridge.slot_public(), for_bridge: true }, Recipient { public: keys.owner.slot_public(), for_bridge: false }];
        let error = make(&build, &keys, &inputs(&[("/index.html", b"x".to_vec())]), true, &Limits::default()).unwrap_err();
        assert_eq!((error.kind, error.code), (Kind::Key, "sdt-key-recipient"));
        assert!(error.detail.contains("recipient 2") && error.detail.contains("another suite"), "{error}");
    }
}

#[test]
fn a_recipient_key_of_the_right_size_that_is_no_key_is_refused_by_either_suite() {
    for keys in both() {
        let mut build = build(&keys);
        build.recipients[0].public = vec![0u8; keys.owner.suite.slot_public_bytes()];
        let error = make(&build, &keys, &inputs(&[("/index.html", b"x".to_vec())]), true, &Limits::default()).unwrap_err();
        assert_eq!((error.kind, error.code), (Kind::Key, "sdt-key-recipient"));
    }
}

#[test]
fn a_build_of_suite_three_is_signed_by_both_keys_and_its_slots_are_the_envelopes_of_azlin_crypto() {
    let keys = keyset_v3();
    let bytes = quick(&keys, &[("/index.html", b"x".to_vec())]);
    let (prelude, slots) = crate::prelude::decode_head(&bytes).unwrap();
    assert_eq!(prelude.suite, 3);
    assert_eq!(slots.iter().map(|slot| slot.wrap.len()).collect::<Vec<_>>(), [1765, 1765]);
    let footer = crate::prelude::Footer::from_bytes(Suite::V3, &bytes[prelude.footer_off as usize..]).unwrap();
    let (public, signature) = footer.signature.clone().unwrap();
    assert_eq!((public.len(), signature.len()), (2624, 4765));
    assert_eq!(public, Suite::V3.signer_public(&keys.owner.signing_seed).unwrap());
    assert!(Suite::V3.verify(&public, &footer.signed_message(), &signature));
    assert_eq!(Suite::V3.publisher_id(&public), keys.owner.publisher());
    // the wrap of each slot opens with the secret of its recipient, under the site and the epoch of the container
    let info = crate::prelude::slot_info(&prelude.site_id, 0);
    let by_bridge = Suite::V3.unwrap_key(&keys.bridge.slot_secret, &info, &slots[0].wrap).unwrap();
    let by_owner = Suite::V3.unwrap_key(&keys.owner.slot_secret, &info, &slots[1].wrap).unwrap();
    assert_eq!(*by_bridge, *by_owner, "both slots hold the one file key");
    assert!(Suite::V3.unwrap_key(&keys.owner.slot_secret, &info, &slots[0].wrap).is_err(), "a slot is for its own recipient");
}

#[test]
fn the_same_page_under_suite_three_is_a_larger_file_with_the_same_blocks() {
    let (v1, v3) = (keyset(), keyset_v3());
    let files = [("/index.html", b"<p>i</p>".to_vec())];
    let (old, new) = (quick(&v1, &files), quick(&v3, &files));
    assert!(new.len() > old.len(), "the slots and the footer of suite 3 are larger: {} and {} bytes", new.len(), old.len());
    let (old_prelude, _) = crate::prelude::decode_head(&old).unwrap();
    let (new_prelude, _) = crate::prelude::decode_head(&new).unwrap();
    assert_eq!((old_prelude.suite, new_prelude.suite), (1, 3));
    // two slots of suite 3 still fit the first 4096 bytes: the head is as long as the head of suite 1
    assert_eq!((crate::prelude::head_len(&old).unwrap(), crate::prelude::head_len(&new).unwrap()), (4096, 4096));
    // the page is split into the same blocks: only the slots and the footer differ
    assert_eq!((old_prelude.block_count, old_prelude.block_log2), (new_prelude.block_count, new_prelude.block_log2));
}

fn app_build(keys: &Keyset) -> Build {
    use crate::app::{App, Declared, Load, Network, Persist, Runtime};
    let mut build = build(keys);
    build.declared = Declared {
        app: Some(App { shell: "/app.html".to_string(), persist: Persist::Opfs, quota_mb: 512, network: Network::Hosts(vec!["api.example.org".to_string()]) }),
        // the size is counted by the writer, whatever the caller puts here
        runtimes: vec![Runtime { id: "php".to_string(), src: "/runtime/php.wasm".to_string(), size: 99, load: Load::Interaction, requires: vec!["wasm".to_string()] }],
        requires: vec!["opfs".to_string()],
    };
    build
}

#[test]
fn an_app_is_written_with_its_runtime_counted_and_hot_and_reads_back() {
    for keys in both() {
        let files = inputs(&[("/app.html", b"<p>shell</p>".to_vec()), ("/index.html", b"i".to_vec()), ("/runtime/php.wasm", pseudo(300_000, 9))]);
        let (bytes, _) = make(&app_build(&keys), &keys, &files, true, &Limits::default()).unwrap();
        let container = open_bridge(bytes, &keys).unwrap();
        let manifest = container.manifest();
        let app = manifest.declared.app.as_ref().unwrap();
        assert_eq!((app.shell.as_str(), app.quota_mb), ("/app.html", 512));
        assert_eq!(manifest.declared.requires, ["opfs"]);
        assert_eq!(manifest.declared.runtimes[0].size, 300_000, "the writer counts the size of the file");
        let hot: Vec<&str> = manifest.files.iter().filter(|row| row.hot).map(|row| row.path.as_str()).collect();
        assert_eq!(hot, ["/runtime/php.wasm"], "the runtime file is the hot one");
        let wasm = manifest.files.iter().find(|row| row.path == "/runtime/php.wasm").unwrap();
        assert_eq!(wasm.content_type, "application/wasm");
    }
}

#[test]
fn a_plain_site_has_no_crit_and_an_app_names_what_a_reader_must_understand() {
    let keys = keyset();
    let files = [("/app.html", b"s".to_vec()), ("/runtime/php.wasm", b"\0asm".to_vec())];
    let (plain, _) = make(&build(&keys), &keys, &inputs(&files), true, &Limits::default()).unwrap();
    let text = |bytes: Vec<u8>| crate::json::to_text(&open_bridge(bytes, &keys).unwrap().manifest().to_json());
    assert!(!text(plain).contains("crit"));
    let (app, _) = make(&app_build(&keys), &keys, &inputs(&files), true, &Limits::default()).unwrap();
    assert!(text(app).contains("\"crit\":[\"app\",\"requires\",\"runtimes\"]"));
}

#[test]
fn an_app_whose_shell_or_runtime_is_no_file_is_refused_before_it_is_written() {
    let keys = keyset();
    let go = |names: &[&str], change: &dyn Fn(&mut Build)| {
        let files: Vec<(&str, Vec<u8>)> = names.iter().map(|name| (*name, b"x".to_vec())).collect();
        let mut build = app_build(&keys);
        change(&mut build);
        make(&build, &keys, &inputs(&files), true, &Limits::default()).unwrap_err()
    };
    let missing_shell = go(&["/runtime/php.wasm"], &|_| {});
    assert_eq!((missing_shell.kind, missing_shell.code), (Kind::Input, "sdt-reject-closure"));
    assert!(missing_shell.detail.contains("/app.html"), "{}", missing_shell.detail);
    let missing_runtime = go(&["/app.html"], &|_| {});
    assert_eq!(missing_runtime.code, "sdt-reject-closure");
    assert!(missing_runtime.detail.contains("/runtime/php.wasm"), "{}", missing_runtime.detail);
    let words = go(&["/app.html", "/runtime/php.wasm"], &|b| b.declared.requires.clear());
    assert_eq!(words.code, "sdt-reject-requires");
}
