use super::*;

use crate::testkit::{FakeHasher, MemRepo, MemServer};

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

fn key() -> SourceKey {
    SourceKey {
        host: String::from("GitHub.com"),
        owner: String::from("acme"),
        repo: String::from("payments-api"),
    }
}

fn state(watermark: Option<i64>, at_ms: u64) -> SourceState {
    SourceState {
        issues: DrainState {
            watermark,
            resume: None,
            retry: Vec::new(),
        },
        changes: DrainState::default(),
        at_ms,
    }
}

#[test]
fn a_source_names_its_ref_with_a_lowercase_host_and_no_colon() {
    assert_eq!(
        key().ref_name().unwrap(),
        "refs/azlin/sources/github.com/acme/payments-api"
    );
    let with_port = SourceKey {
        host: String::from("git.example.com:8443"),
        ..key()
    };
    assert_eq!(
        with_port.ref_name().unwrap(),
        "refs/azlin/sources/git.example.com_8443/acme/payments-api"
    );
}

#[test]
fn a_name_that_cannot_be_a_ref_component_is_refused() {
    for (host, owner, repo) in [
        ("", "a", "b"),
        ("h", "", "b"),
        ("h", "a", ""),
        ("h", "a b", "r"),
        ("h", "a", "r/x"),
        ("h", "..", "r"),
        ("h", ".hidden", "r"),
        ("h", "a", "r.lock"),
        ("h", "a", "r.."),
        ("h", "a\nb", "r"),
        ("h", "ä", "r"),
    ] {
        let k = SourceKey {
            host: host.to_string(),
            owner: owner.to_string(),
            repo: repo.to_string(),
        };
        assert!(
            matches!(k.ref_name(), Err(StoreError::Limit(_))),
            "{host:?} {owner:?} {repo:?}"
        );
    }
}

#[test]
fn a_state_reads_back_what_was_written_and_the_bytes_are_the_same_every_time() {
    let full = SourceState {
        issues: DrainState {
            watermark: Some(1_700_000_000_000),
            resume: Some(Resume {
                high: 1_700_000_500_000,
                cursor: 1_700_000_100_000,
            }),
            retry: vec![430, 427],
        },
        changes: DrainState::default(),
        at_ms: 1_700_000_600_000,
    };
    for s in [full, state(None, 0), state(Some(5), 9)] {
        let bytes = s.to_bytes().unwrap();
        assert_eq!(SourceState::from_bytes(&bytes).unwrap(), s);
        assert_eq!(bytes, s.to_bytes().unwrap());
    }
    assert!(SourceState::from_bytes(b"").is_err());
    assert!(SourceState::from_bytes(b"\xa0").is_err());
}

#[test]
fn a_negative_time_is_written_as_zero_and_a_long_retry_list_is_cut() {
    let s = SourceState {
        issues: DrainState {
            watermark: Some(-5),
            resume: None,
            retry: (0..(MAX_RETRY as u64 + 50)).collect(),
        },
        changes: DrainState::default(),
        at_ms: 1,
    };
    let back = SourceState::from_bytes(&s.to_bytes().unwrap()).unwrap();
    assert_eq!(back.issues.watermark, Some(0));
    assert_eq!(back.issues.retry.len(), MAX_RETRY);
}

#[test]
fn a_source_never_drained_has_no_state() {
    let st = store();
    let read = st.load_source_state(&key(), &hasher()).unwrap();
    assert_eq!(read, SourceRead::default());
}

#[test]
fn the_newest_run_is_the_state_and_older_runs_are_counted() {
    let mut st = store();
    st.save_source_state(&key(), &state(Some(100), 1000), &hasher())
        .unwrap();
    st.save_source_state(&key(), &state(Some(300), 3000), &hasher())
        .unwrap();
    st.save_source_state(&key(), &state(Some(200), 2000), &hasher())
        .unwrap();
    let read = st.load_source_state(&key(), &hasher()).unwrap();
    assert_eq!(read.state.unwrap().issues.watermark, Some(300));
    assert_eq!(read.older, 2);
    // The same state twice is one file.
    let again = st
        .save_source_state(&key(), &state(Some(300), 3000), &hasher())
        .unwrap();
    assert_eq!(again.written, 0);
}

#[test]
fn another_source_has_its_own_state() {
    let mut st = store();
    st.save_source_state(&key(), &state(Some(1), 1), &hasher())
        .unwrap();
    let other = SourceKey {
        repo: String::from("ledger"),
        ..key()
    };
    assert!(st
        .load_source_state(&other, &hasher())
        .unwrap()
        .state
        .is_none());
}

#[test]
fn a_second_device_continues_where_the_first_stopped() {
    let server = MemServer::new();
    let mut a = ShardStore::new(MemRepo::with_remote(&server));
    let mut b = ShardStore::new(MemRepo::with_remote(&server));
    let stopped = SourceState {
        issues: DrainState {
            watermark: Some(100),
            resume: Some(Resume {
                high: 500,
                cursor: 300,
            }),
            retry: vec![7],
        },
        changes: DrainState::default(),
        at_ms: 1000,
    };
    a.save_source_state(&key(), &stopped, &hasher()).unwrap();
    a.sync("origin").unwrap();
    b.sync("origin").unwrap();
    let read = b.load_source_state(&key(), &hasher()).unwrap();
    assert_eq!(read.state, Some(stopped));
}

#[test]
fn a_source_ref_travels_by_sync_like_a_shard() {
    let server = MemServer::new();
    let mut a = ShardStore::new(MemRepo::with_remote(&server));
    a.save_source_state(&key(), &state(Some(1), 1), &hasher())
        .unwrap();
    let report = a.sync("origin").unwrap();
    assert_eq!(report.pushed, 1);
    assert_eq!(server.paths(&key().ref_name().unwrap()).len(), 1);
}

#[test]
fn a_record_that_is_no_state_is_skipped_and_the_rest_is_read() {
    let mut st = store();
    st.save_source_state(&key(), &state(Some(1), 1), &hasher())
        .unwrap();
    st.add_records(
        &key().ref_name().unwrap(),
        SOURCE_DIR,
        &[b"\xa0".to_vec()],
        &hasher(),
    )
    .unwrap();
    let read = st.load_source_state(&key(), &hasher()).unwrap();
    assert!(read.state.is_some());
    assert_eq!(read.skipped.len(), 1);
}

#[test]
fn the_pull_requests_have_a_state_apart_from_the_issues() {
    let both = SourceState {
        issues: DrainState {
            watermark: Some(100),
            resume: None,
            retry: vec![3],
        },
        changes: DrainState {
            watermark: Some(900),
            resume: Some(Resume {
                high: 950,
                cursor: 920,
            }),
            retry: vec![431, 77],
        },
        at_ms: 5,
    };
    let back = SourceState::from_bytes(&both.to_bytes().unwrap()).unwrap();
    assert_eq!(back, both);
    assert_ne!(back.issues, back.changes);
}

#[test]
fn a_record_with_no_state_for_the_pull_requests_reads_as_none_done() {
    let one = IntMapBuilder::new()
        .put(1, Value::Uint(FORMAT))
        .put(2, Value::Uint(7))
        .put(3, Value::Uint(40))
        .put(5, Value::Array(vec![Value::Uint(2)]))
        .build()
        .unwrap();
    let bytes = encode(&one, &Limits::OBJECT).unwrap();
    let state = SourceState::from_bytes(&bytes).unwrap();
    assert_eq!(state.issues.watermark, Some(40));
    assert_eq!(state.issues.retry, vec![2]);
    assert_eq!(state.changes, DrainState::default());
}
