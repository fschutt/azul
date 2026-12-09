use super::*;

use crate::algs::SHA384;
use crate::testkit::{MemRepo, MemServer};

fn eid(n: u8) -> HashId {
    HashId {
        alg: SHA384,
        digest: vec![n; 48],
    }
}

fn want(n: u8) -> Want {
    Want {
        entity: eid(n),
        kind: EntityKind::Issue,
        author: String::from("alice"),
    }
}

fn local() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

fn client(server: &MemServer) -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::with_remote(server))
}

fn numbers_of(a: &Assigned) -> Vec<u64> {
    a.numbers.iter().map(|(_, n)| *n).collect()
}

#[test]
fn a_claim_path_reads_back_and_odd_paths_do_not() {
    let path = claim_path(413, &eid(7));
    assert!(path.starts_with("n/0000000413."), "{path}");
    assert_eq!(parse_claim_path(&path), Some((413, eid(7))));
    for odd in [
        "",
        "n/",
        "n/413.x.cbor",
        "n/0000000000.33.ab.cbor",
        "n/00000004a3.33.ab.cbor",
        "m/0000000413.33.ab.cbor",
        "n/0000000413.zz.cbor",
        "n/0000000413.33.ab.txt",
        "n/0000000413",
    ] {
        assert_eq!(parse_claim_path(odd), None, "{odd:?}");
    }
}

#[test]
fn a_claim_file_reads_back_what_was_written() {
    let claim = Claim {
        number: 12,
        entity: eid(3),
        kind: EntityKind::Pull,
        author: String::from("import:github.com:42"),
        at_ms: 1_700_000_000_000,
    };
    let bytes = claim.to_bytes().unwrap();
    assert_eq!(Claim::from_bytes(&bytes).unwrap(), claim);
    assert_eq!(
        bytes,
        claim.to_bytes().unwrap(),
        "the same bytes every time"
    );
    assert!(Claim::from_bytes(b"\xff\x00").is_err());
    assert!(Claim::from_bytes(b"").is_err());
}

#[test]
fn the_table_holds_numbers_and_entities_and_notes_what_is_no_claim() {
    let files = vec![
        FileEntry {
            path: claim_path(1, &eid(1)),
            blob: String::from("a"),
        },
        FileEntry {
            path: claim_path(5, &eid(2)),
            blob: String::from("b"),
        },
        FileEntry {
            path: String::from("README"),
            blob: String::from("c"),
        },
    ];
    let table = NumberTable::from_files(&files);
    assert_eq!(table.len(), 2);
    assert_eq!(table.highest(), 5);
    assert_eq!(table.number_of(&eid(2)), Some(5));
    assert_eq!(table.number_of(&eid(9)), None);
    assert_eq!(table.entity_at(1), Some(&eid(1)));
    assert_eq!(table.entity_at(2), None);
    assert_eq!(table.skipped, vec![String::from("README")]);
    assert!(table.conflicts().is_empty());
    assert_eq!(table.next_above(0).unwrap(), 6);
    assert_eq!(table.next_above(411).unwrap(), 412);
    assert_eq!(NumberTable::default().next_above(0).unwrap(), 1);
    assert!(NumberTable::default().is_empty());
}

#[test]
fn two_entities_on_one_number_are_a_conflict_and_the_smaller_id_answers() {
    let files = vec![
        FileEntry {
            path: claim_path(4, &eid(9)),
            blob: String::from("a"),
        },
        FileEntry {
            path: claim_path(4, &eid(2)),
            blob: String::from("b"),
        },
    ];
    let table = NumberTable::from_files(&files);
    assert_eq!(table.conflicts(), vec![(4, vec![eid(2), eid(9)])]);
    assert_eq!(table.entity_at(4), Some(&eid(2)));
}

#[test]
fn numbers_in_a_clone_without_a_remote_count_up_and_come_back() {
    let mut st = local();
    let first = st
        .assign_numbers_local(&[want(1), want(2), want(3)], 0, 1000)
        .unwrap();
    assert_eq!(numbers_of(&first), vec![1, 2, 3]);
    assert_eq!(first.claimed, 3);
    assert_eq!(st.repo.commits_made, 1, "one commit for all three");

    // Asking again changes nothing.
    let again = st
        .assign_numbers_local(&[want(2), want(1)], 0, 2000)
        .unwrap();
    assert_eq!(numbers_of(&again), vec![2, 1]);
    assert_eq!(again.claimed, 0);
    assert_eq!(st.repo.commits_made, 1);

    // A new one gets the next; the same entity twice gets one number.
    let more = st
        .assign_numbers_local(&[want(4), want(4), want(1)], 0, 3000)
        .unwrap();
    assert_eq!(numbers_of(&more), vec![4, 1]);
    assert_eq!(more.claimed, 1);

    let table = st.numbers().unwrap();
    assert_eq!(table.len(), 4);
    assert_eq!(table.number_of(&eid(4)), Some(4));
    assert!(table.conflicts().is_empty());
}

#[test]
fn a_new_number_is_above_the_highest_imported_one() {
    let mut st = local();
    st.assign_numbers_local(&[want(1)], 0, 1).unwrap();
    let got = st.assign_numbers_local(&[want(2)], 411, 2).unwrap();
    assert_eq!(numbers_of(&got), vec![412]);
    // A floor below the chain changes nothing.
    let next = st.assign_numbers_local(&[want(3)], 5, 3).unwrap();
    assert_eq!(numbers_of(&next), vec![413]);
}

#[test]
fn a_claim_keeps_who_and_when() {
    let mut st = local();
    st.assign_numbers_local(&[want(1)], 0, 1_700_000_123_456)
        .unwrap();
    let claim = st.claim_of(1).unwrap();
    assert_eq!(claim.entity, eid(1));
    assert_eq!(claim.author, "alice");
    assert_eq!(claim.at_ms, 1_700_000_123_456);
    assert_eq!(claim.kind, EntityKind::Issue);
    assert!(matches!(st.claim_of(2), Err(StoreError::Missing(_))));
}

#[test]
fn a_number_past_the_end_of_the_space_is_refused() {
    let mut st = local();
    assert!(matches!(
        st.assign_numbers_local(&[want(1)], MAX_NUMBER, 1),
        Err(StoreError::Limit(_))
    ));
    let got = st
        .assign_numbers_local(&[want(1)], MAX_NUMBER - 1, 1)
        .unwrap();
    assert_eq!(numbers_of(&got), vec![MAX_NUMBER]);
    assert!(matches!(
        st.assign_numbers_local(&[want(2)], 0, 2),
        Err(StoreError::Limit(_))
    ));
}

#[test]
fn too_many_at_once_is_refused_with_a_reason() {
    let mut st = local();
    let wants: Vec<Want> = (0..=MAX_WANTS).map(|_| want(1)).collect();
    assert!(matches!(
        st.assign_numbers_local(&wants, 0, 1),
        Err(StoreError::Limit(_))
    ));
}

#[test]
fn a_claim_that_lost_a_write_race_is_made_again_on_the_new_tip() {
    let mut st = local();
    st.repo.interfere_once(
        NUMBERS_REF,
        vec![(claim_path(1, &eid(50)), b"someone else".to_vec())],
    );
    let got = st.assign_numbers_local(&[want(1)], 0, 1).unwrap();
    assert_eq!(
        numbers_of(&got),
        vec![2],
        "number 1 was taken in the meantime"
    );
    assert!(st.numbers().unwrap().conflicts().is_empty());
}

#[test]
fn a_number_is_published_before_it_is_returned() {
    let server = MemServer::new();
    let mut a = client(&server);
    let got = a
        .assign_numbers("origin", &[want(1), want(2)], 0, 10)
        .unwrap();
    assert_eq!(numbers_of(&got), vec![1, 2]);
    assert_eq!(got.claimed, 2);
    assert_eq!(server.paths(NUMBERS_REF).len(), 2);
    assert_eq!(
        server.tip(NUMBERS_REF),
        a.repo.ref_tip(NUMBERS_REF).unwrap()
    );
}

#[test]
fn a_second_client_takes_the_next_numbers_and_the_same_entity_keeps_its_number() {
    let server = MemServer::new();
    let mut a = client(&server);
    let mut b = client(&server);
    a.assign_numbers("origin", &[want(1)], 0, 10).unwrap();
    let got = b
        .assign_numbers("origin", &[want(2), want(1)], 0, 20)
        .unwrap();
    assert_eq!(numbers_of(&got), vec![2, 1]);
    assert_eq!(got.claimed, 1);
    assert_eq!(server.paths(NUMBERS_REF).len(), 2);
}

#[test]
fn two_clients_that_claim_at_the_same_time_never_hold_one_number() {
    let server = MemServer::new();
    let mut a = client(&server);
    let mut b = client(&server);
    // B is about to push when A's claim of number 1 lands on the server.
    b.repo.race_on_push(
        NUMBERS_REF,
        vec![(claim_path(1, &eid(10)), b"a's claim".to_vec())],
    );
    let got = b.assign_numbers("origin", &[want(20)], 0, 20).unwrap();
    assert_eq!(
        numbers_of(&got),
        vec![2],
        "B met the other claim and took the next number"
    );
    assert!(got.rounds >= 2, "{got:?}");
    let table = a.numbers().unwrap();
    assert!(table.is_empty(), "A has not fetched yet");
    a.sync("origin").unwrap();
    let table = a.numbers().unwrap();
    assert_eq!(table.number_of(&eid(10)), Some(1));
    assert_eq!(table.number_of(&eid(20)), Some(2));
    assert!(table.conflicts().is_empty());
    assert_eq!(b.numbers().unwrap(), table);
}

#[test]
fn a_claim_that_was_never_published_is_dropped_when_the_remote_chain_is_elsewhere() {
    let server = MemServer::new();
    let mut a = client(&server);
    // A claimed for itself earlier and never pushed (the push failed).
    a.assign_numbers_local(&[want(30)], 0, 1).unwrap();
    assert_eq!(a.numbers().unwrap().number_of(&eid(30)), Some(1));
    // Meanwhile the remote's chain gave number 1 to somebody else.
    server
        .advance(NUMBERS_REF, &[(claim_path(1, &eid(31)), b"x".to_vec())])
        .unwrap();
    let got = a.assign_numbers("origin", &[want(30)], 0, 5).unwrap();
    assert_eq!(
        numbers_of(&got),
        vec![2],
        "entity 30 never held 1 for anyone else to see"
    );
    let table = a.numbers().unwrap();
    assert_eq!(table.number_of(&eid(31)), Some(1));
    assert_eq!(table.number_of(&eid(30)), Some(2));
    assert!(table.conflicts().is_empty());
    assert_eq!(server.paths(NUMBERS_REF).len(), 2);
}

#[test]
fn a_sync_brings_the_chain_along_and_publishes_nothing_of_it() {
    let server = MemServer::new();
    let mut a = client(&server);
    let mut b = client(&server);
    a.assign_numbers("origin", &[want(1), want(2)], 0, 10)
        .unwrap();
    let before = server.tip(NUMBERS_REF);
    b.sync("origin").unwrap();
    assert_eq!(b.numbers().unwrap().len(), 2);
    assert_eq!(b.numbers().unwrap().number_of(&eid(2)), Some(2));
    assert_eq!(
        server.tip(NUMBERS_REF),
        before,
        "a sync does not push the chain"
    );
    // Syncing again is quiet.
    b.sync("origin").unwrap();
    assert_eq!(b.numbers().unwrap().len(), 2);
}

#[test]
fn a_remote_that_refuses_for_ever_ends_in_busy() {
    let server = MemServer::new();
    let mut a = client(&server);
    for i in 0..MAX_SYNC_ROUNDS as u8 {
        a.repo.race_on_push(
            NUMBERS_REF,
            vec![(claim_path(u64::from(i) + 1, &eid(100 + i)), b"x".to_vec())],
        );
    }
    assert!(matches!(
        a.assign_numbers("origin", &[want(1)], 0, 1),
        Err(StoreError::Busy(_))
    ));
}
