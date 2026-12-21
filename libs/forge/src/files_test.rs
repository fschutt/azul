//! Tests of the file store.

use super::*;
use crate::hasher::CryptoHasher;
use crate::testkit::{MemRepo, MemServer};

fn record(url: &str, seq: u64, state: Result<Content, LinkReason>) -> FileRecord {
    FileRecord {
        url: url.to_string(),
        owner: Owner::Item(7),
        name: String::from("a b.txt"),
        seq,
        state,
        announced: Some(3),
        version: Some(String::from("id:9")),
    }
}

fn put(store: &mut ShardStore<MemRepo>, bytes: &[u8]) -> Content {
    let blocks = store.put_blocks(&bytes.chunks(BLOCK).collect::<Vec<_>>(), &CryptoHasher).expect("put");
    let mut whole = Whole::new();
    whole.update(bytes);
    let (id, size) = whole.finish();
    Content { id, size, blocks }
}

#[test]
fn a_record_reads_back_and_a_damaged_one_is_refused() {
    let mut store = ShardStore::new(MemRepo::new());
    let content = put(&mut store, b"abc");
    for (owner, state) in [
        (Owner::Release(String::from("v1/ä")), Ok(content)),
        (Owner::Person(String::from("import:x:1")), Err(LinkReason::OverCap)),
    ] {
        let r = FileRecord { owner, ..record("https://x/a", 3, state) };
        let bytes = r.to_bytes().expect("bytes");
        assert_eq!(FileRecord::from_bytes(&bytes).expect("back"), r);
        for cut in 0..bytes.len() {
            assert!(FileRecord::from_bytes(&bytes[..cut]).is_err());
        }
    }
    // Whoever may push can write a record: the name is one to save under when it is read.
    let bad = FileRecord { name: String::from("../../.ssh/authorized_keys"), ..record("https://x/a", 1, Err(LinkReason::Gone)) };
    assert_eq!(FileRecord::from_bytes(&bad.to_bytes().expect("bytes")).expect("back").name, "authorized_keys");
    for (reason, code, word) in &REASONS {
        assert_eq!((LinkReason::from_code(*code).expect("known"), reason.word()), (*reason, *word));
    }
    assert!(LinkReason::from_code(99).is_err());
}

#[test]
fn the_newest_record_counts_and_two_computers_end_the_same() {
    let server = MemServer::new();
    let mut a = ShardStore::new(MemRepo::with_remote(&server));
    let mut b = ShardStore::new(MemRepo::with_remote(&server));
    let one = put(&mut a, b"one");
    let two = put(&mut b, b"two");
    a.save_files(&[record("https://x/a", 1, Err(LinkReason::Gone)), record("https://x/b", 1, Ok(one.clone()))], &CryptoHasher).expect("a");
    b.save_files(&[record("https://x/a", 2, Ok(two.clone())), record("https://x/b", 1, Err(LinkReason::Refused))], &CryptoHasher).expect("b");
    a.save_partial("https://x/c", &Partial::default(), &CryptoHasher).expect("partial");
    a.sync("origin").expect("sync");
    b.sync("origin").expect("sync");
    a.sync("origin").expect("sync");
    let (ia, ib) = (a.file_index(&CryptoHasher).expect("a"), b.file_index(&CryptoHasher).expect("b"));
    assert_eq!(ia, ib);
    assert_eq!(ia.get("https://x/a").expect("a").state, Ok(two.clone()));
    assert_eq!(ia.get("https://x/b").expect("b").state, Ok(one));
    assert_eq!(ia.bytes(), 6);
    let mut got = Vec::new();
    a.read_file(&two, &CryptoHasher, &mut |x| {
        got.extend_from_slice(x);
        Ok(())
    })
    .expect("the block came with the sync");
    assert_eq!(got, b"two");
    assert_eq!(server.tip(PARTIAL_REF), None, "a half-read file is this computer's own");
}

#[test]
fn a_link_hides_a_copied_file_only_when_the_source_replaced_it() {
    let mut store = ShardStore::new(MemRepo::new());
    let content = put(&mut store, b"abc");
    let copied = record("https://x/a", 1, Ok(content));
    let gone = record("https://x/a", 9, Err(LinkReason::Gone));
    let replaced = FileRecord { version: Some(String::from("id:10")), ..gone.clone() };
    for (records, wanted) in [
        (vec![copied.clone(), gone.clone()], copied.clone()),
        (vec![gone, copied.clone()], copied.clone()),
        (vec![replaced.clone(), copied.clone()], replaced.clone()),
        (vec![copied, replaced.clone()], replaced),
    ] {
        let mut store = ShardStore::new(MemRepo::new());
        for r in &records {
            store.save_files(std::slice::from_ref(r), &CryptoHasher).expect("save");
        }
        assert_eq!(store.file_index(&CryptoHasher).expect("index").get("https://x/a"), Some(&wanted));
    }
}

#[test]
fn a_missing_or_a_wrong_block_is_never_read_as_the_file() {
    let mut store = ShardStore::new(MemRepo::new());
    let mut content = put(&mut store, b"abc");
    let other = put(&mut store, b"xyz");
    let read = |c: &Content| store.read_file(c, &CryptoHasher, &mut |_| Ok(()));
    assert_eq!(read(&content), Ok(()));
    let right = content.blocks.clone();
    content.blocks = other.blocks;
    assert!(matches!(read(&content), Err(StoreError::Conflict(_))));
    content.blocks = Vec::new();
    assert!(matches!(read(&content), Err(StoreError::Conflict(_))));
    content.blocks = right;
    content.blocks[0].digest[5] ^= 1;
    assert!(matches!(read(&content), Err(StoreError::Missing(_))));
    let empty = put(&mut store, b"");
    assert_eq!((empty.size, empty.blocks.len()), (0, 0));
    assert_eq!(store.read_file(&empty, &CryptoHasher, &mut |_| Ok(())), Ok(()));
    assert!(matches!(store.put_blocks(&[&vec![0; BLOCK + 1]], &CryptoHasher), Err(StoreError::Limit(_))));
}

#[test]
fn a_release_is_kept_once_per_version() {
    let mut store = ShardStore::new(MemRepo::new());
    let mut index = FileIndex::default();
    let mut release = Release {
        tag: String::from("v1"),
        body: "x".repeat(100_000),
        ..Release::default()
    };
    assert_eq!(store.save_releases(&[release.clone()], &mut index, &CryptoHasher), Ok(1));
    assert_eq!(store.save_releases(&[release.clone()], &mut index, &CryptoHasher), Ok(0));
    let drafts = ["1", "2"].map(|n| Release { draft: true, url: format!("https://x/{n}"), ..release.clone() });
    assert_eq!(store.save_releases(&drafts, &mut index, &CryptoHasher), Ok(2), "two drafts of one tag are two");
    assert_eq!(store.save_releases(&drafts, &mut index, &CryptoHasher), Ok(0));
    release.name = String::from("One");
    let mut index = store.file_index(&CryptoHasher).expect("index");
    assert_eq!(store.save_releases(&[release.clone()], &mut index, &CryptoHasher), Ok(1));
    assert_eq!(store.file_index(&CryptoHasher).expect("index").releases["v1"], release);
}
