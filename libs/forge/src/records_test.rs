use super::*;

use crate::algs::SHA384;
use crate::store::IDENTITIES_REF;
use crate::testkit::{FakeHasher, MemRepo, MemServer};

const REF: &str = IDENTITIES_REF;

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

#[test]
fn a_record_path_reads_back_and_odd_paths_do_not() {
    let id = HashId {
        alg: SHA384,
        digest: vec![7; 48],
    };
    let path = record_path("i", &id);
    assert_eq!(parse_record_path("i", &path), Some(id.clone()));
    for odd in [
        "",
        "i",
        "i/",
        "i/x.cbor",
        "j/33.ab.cbor",
        "i/a/33.ab.cbor",
        "i/33.ab.txt",
    ] {
        assert_eq!(parse_record_path("i", odd), None, "{odd:?}");
    }
    // A folder whose name only starts the same way is another folder.
    assert_eq!(parse_record_path("i", &record_path("i2", &id)), None);
}

#[test]
fn records_are_written_once_and_read_back_in_id_order() {
    let mut st = store();
    let records = vec![b"one".to_vec(), b"two".to_vec(), b"three".to_vec()];
    let report = st.add_records(REF, "i", &records, &hasher()).unwrap();
    assert_eq!((report.written, report.existing, report.commits), (3, 0, 1));
    // The same again, and a duplicate inside one call: nothing is written, no commit.
    let again = st
        .add_records(REF, "i", &[b"two".to_vec(), b"two".to_vec()], &hasher())
        .unwrap();
    assert_eq!((again.written, again.existing, again.commits), (0, 1, 0));
    assert_eq!(st.repo.commits_made, 1);

    let read = st.read_records(REF, "i", &hasher()).unwrap();
    assert_eq!(read.records.len(), 3);
    assert!(read.skipped.is_empty());
    assert_eq!(read.unverified, 0);
    let mut ids: Vec<&HashId> = read.records.iter().map(|(id, _)| id).collect();
    let sorted = {
        let mut s = ids.clone();
        s.sort();
        s
    };
    assert_eq!(ids, sorted);
    ids.dedup();
    let mut bytes: Vec<&[u8]> = read.records.iter().map(|(_, b)| b.as_slice()).collect();
    bytes.sort_unstable();
    assert_eq!(bytes, vec![&b"one"[..], &b"three"[..], &b"two"[..]]);
}

#[test]
fn a_ref_that_is_not_there_reads_as_empty() {
    let st = store();
    let read = st.read_records(REF, "i", &hasher()).unwrap();
    assert!(read.records.is_empty() && read.skipped.is_empty() && !read.cut);
}

#[test]
fn a_file_that_is_no_record_or_does_not_match_its_name_is_skipped_with_a_reason() {
    let mut st = store();
    st.add_records(REF, "i", &[b"good".to_vec()], &hasher())
        .unwrap();
    let good = content_id(b"good", &hasher()).unwrap();
    let lying = record_path(
        "i",
        &HashId {
            alg: SHA384,
            digest: vec![9; 48],
        },
    );
    let tip = st.repo.ref_tip(REF).unwrap();
    st.repo
        .commit_add(
            REF,
            tip.as_ref(),
            &[],
            &[
                (String::from("i/README"), b"hello".to_vec()),
                (lying.clone(), b"other bytes".to_vec()),
                (String::from("j/elsewhere"), b"x".to_vec()),
            ],
            "odd files",
        )
        .unwrap();
    let read = st.read_records(REF, "i", &hasher()).unwrap();
    assert_eq!(read.records.len(), 1);
    assert_eq!(read.records[0].0, good);
    let mut skipped: Vec<(&str, &str)> = read
        .skipped
        .iter()
        .map(|s| (s.path.as_str(), s.code))
        .collect();
    skipped.sort_unstable();
    assert_eq!(
        skipped,
        vec![
            (lying.as_str(), "store-bad-hash"),
            ("i/README", "store-not-a-record")
        ]
    );
}

#[test]
fn a_record_over_the_bound_is_refused_and_nothing_is_written() {
    let mut st = store();
    let big = vec![0u8; MAX_RECORD_BYTES + 1];
    assert!(matches!(
        st.add_records(REF, "i", &[b"fine".to_vec(), big], &hasher()),
        Err(StoreError::Limit(_))
    ));
    assert_eq!(st.repo.commits_made, 0);
    let exact = vec![1u8; MAX_RECORD_BYTES];
    st.add_records(REF, "i", &[exact], &hasher()).unwrap();
}

#[test]
fn a_write_that_lost_a_race_reads_the_ref_again() {
    let mut st = store();
    st.repo
        .interfere_once(REF, vec![(String::from("i/other"), b"x".to_vec())]);
    let report = st
        .add_records(REF, "i", &[b"mine".to_vec()], &hasher())
        .unwrap();
    assert_eq!(report.written, 1);
    assert_eq!(st.repo.paths(REF).len(), 2);
}

#[test]
fn two_clients_that_write_different_records_meet_in_the_union() {
    let server = MemServer::new();
    let mut a = ShardStore::new(MemRepo::with_remote(&server));
    let mut b = ShardStore::new(MemRepo::with_remote(&server));
    a.add_records(REF, "i", &[b"from a".to_vec()], &hasher())
        .unwrap();
    b.add_records(REF, "i", &[b"from b".to_vec()], &hasher())
        .unwrap();
    a.sync("origin").unwrap();
    let report = b.sync("origin").unwrap();
    assert!(report.merged >= 1, "{report:?}");
    a.sync("origin").unwrap();
    let from_a = a.read_records(REF, "i", &hasher()).unwrap();
    let from_b = b.read_records(REF, "i", &hasher()).unwrap();
    assert_eq!(from_a.records.len(), 2);
    assert_eq!(from_a.records, from_b.records);
}

#[test]
fn a_hash_this_build_lacks_is_a_typed_error_and_an_unchecked_read_is_counted() {
    struct NoHash;
    impl PackHasher for NoHash {
        fn digest(&self, _alg: crate::algs::AlgId, _bytes: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }
    let mut st = store();
    assert!(matches!(
        st.add_records(REF, "i", &[b"x".to_vec()], &NoHash),
        Err(StoreError::Ops(OpsError::HashUnknown(_)))
    ));
    st.add_records(REF, "i", &[b"x".to_vec()], &hasher())
        .unwrap();
    let read = st.read_records(REF, "i", &NoHash).unwrap();
    assert_eq!((read.records.len(), read.unverified), (1, 1));
}
