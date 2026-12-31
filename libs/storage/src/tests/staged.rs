//! A new data object between its upload and the index change that names it (ARCH28 RF44, the
//! class of the lost-answer flaw; X-AR5a-15, AZ-C13): it is taken back out of the bucket only when
//! the change was refused for good, and the question whether the change landed is put to the
//! drive, never to a copy of it. The four places that used to carry a compensation of their own -
//! `bind`, `rewrite`, `promote` and the batch of large files - each get a test.

use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use azlin_contract::AzlinError;

use super::mem_bucket::MemBucket;
use crate::{
    crypto::DriveKey,
    encrypted::{
        EncryptedDrive, Expect, IndexChange, IndexEntry, IndexPage, MemoryIndex, NameIndex, Rewrite,
    },
    meta::{Certainty, Released},
    packing::{PackOptions, JOURNAL_STALE_SECS},
    time::now_unix,
    BatchStream, ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo, Precondition,
    ServiceError,
};

/// An index whose change lands and whose answer says "refused" (a lost answer whose repeat met the
/// version it had made), and whose cheap `get` answers from a copy that has not heard of the
/// change. `get_fresh` is the drive itself.
struct LandedAndDenied {
    inner: MemoryIndex,
    /// The next `apply` lands, and answers `Conflict`.
    deny_next: AtomicBool,
    /// `get` answers "nothing there" while this holds.
    stale: AtomicBool,
}

impl LandedAndDenied {
    fn new() -> LandedAndDenied {
        LandedAndDenied {
            inner: MemoryIndex::new(),
            deny_next: AtomicBool::new(false),
            stale: AtomicBool::new(false),
        }
    }

    /// The next change lands and answers `Conflict`; from then on the copy has not heard of it
    /// (until [`LandedAndDenied::recover`]).
    fn lose_the_answer(&self) {
        self.deny_next.store(true, Ordering::SeqCst);
    }

    fn recover(&self) {
        self.stale.store(false, Ordering::SeqCst);
    }
}

impl NameIndex for LandedAndDenied {
    /// No history: what the head does not name is named by nobody (the old default of the trait).
    fn live_objects(
        &self,
        _now: u64,
    ) -> Result<Option<crate::meta::reclaim::LiveObjects>, DriveError> {
        Ok(None)
    }

    fn get(&self, path: &str) -> Result<Option<IndexEntry>, DriveError> {
        if self.stale.load(Ordering::SeqCst) {
            return Ok(None);
        }
        self.inner.get(path)
    }

    fn get_fresh(&self, path: &str) -> Result<Option<IndexEntry>, DriveError> {
        self.inner.get(path)
    }

    fn list(&self, request: &ListRequest) -> Result<IndexPage, DriveError> {
        self.inner.list(request)
    }

    fn apply(&self, changes: Vec<IndexChange>) -> Result<Released, DriveError> {
        let key = match changes.first() {
            Some(
                IndexChange::Put { path, .. }
                | IndexChange::Remove { path, .. }
                | IndexChange::Keep { path, .. },
            ) => path.clone(),
            None => String::new(),
        };
        let done = self.inner.apply(changes)?;
        if self.deny_next.swap(false, Ordering::SeqCst) {
            self.stale.store(true, Ordering::SeqCst);
            return Err(DriveError::Conflict { key });
        }
        Ok(done)
    }
}

fn drive_over(
    bucket: Arc<MemBucket>,
    index: &Arc<LandedAndDenied>,
) -> EncryptedDrive<Arc<MemBucket>> {
    let as_index: Arc<dyn NameIndex> = index.clone();
    EncryptedDrive::new(bucket, DriveKey::generate().unwrap(), as_index)
}

fn data_objects(bucket: &MemBucket) -> Vec<String> {
    bucket
        .keys()
        .into_iter()
        .filter(|key| key.starts_with("data/"))
        .collect()
}

#[test]
fn x_ar5a_15_certainty_names_what_is_known_of_a_change_by_its_error() {
    let refused = [
        DriveError::Conflict { key: "a".into() },
        DriveError::Denied {
            message: "no".into(),
        },
    ];
    for e in &refused {
        assert_eq!(e.certainty(), Certainty::Refused, "{e:?}");
    }
    let never_made = [
        DriveError::InvalidKey {
            key: "a".into(),
            reason: "x",
        },
        DriveError::Locked { drive: "d".into() },
        DriveError::Unsupported("x".into()),
        DriveError::NotArrived { key: "a".into(), what: "x" },
        DriveError::Cancelled,
    ];
    for e in &never_made {
        assert_eq!(e.certainty(), Certainty::NotAttempted, "{e:?}");
    }
    let may_have_landed = [
        DriveError::Transport("reset".into()),
        DriveError::service(ServiceError::default()),
        DriveError::Io("x".into()),
        DriveError::Protocol("x".into()),
        DriveError::NotFound { key: "a".into() },
        DriveError::Corrupt {
            key: "a".into(),
            reason: "x".into(),
        },
    ];
    for e in &may_have_landed {
        assert_eq!(e.certainty(), Certainty::Unknown, "{e:?}");
    }
}

#[test]
fn x_ar5a_15_bind_keeps_the_object_of_a_change_that_landed_and_answered_conflict() {
    let bucket = Arc::new(MemBucket::with_conditional_writes());
    let index = Arc::new(LandedAndDenied::new());
    let drive = drive_over(bucket.clone(), &index);
    index.lose_the_answer();
    drive
        .write("a.txt", b"the only copy", Expect::Any)
        .expect("the change landed: the index names the object, whatever a stale copy says");
    index.recover();
    assert_eq!(drive.get("a.txt").unwrap(), b"the only copy");
    assert_eq!(data_objects(&bucket).len(), 1);
}

#[test]
fn x_ar5a_15_rewrite_keeps_the_object_of_a_change_that_landed_and_answered_conflict() {
    let bucket = Arc::new(MemBucket::with_conditional_writes());
    let index = Arc::new(LandedAndDenied::new());
    let drive = drive_over(bucket.clone(), &index);
    drive.write("a.txt", b"version one", Expect::Any).unwrap();
    let entry = drive.entry("a.txt").unwrap();
    index.lose_the_answer();
    let mut body = Cursor::new(b"version one".to_vec());
    let rewritten = drive
        .rewrite(
            "a.txt",
            &entry,
            &mut body,
            drive.options(),
            &|_| true,
            &|| {},
        )
        .unwrap();
    assert!(
        matches!(rewritten, Rewrite::Replaced(_)),
        "the change landed: the path names the new object"
    );
    index.recover();
    assert_eq!(drive.get("a.txt").unwrap(), b"version one");
}

#[test]
fn x_ar5a_15_promote_keeps_the_object_of_a_change_that_landed_and_answered_conflict() {
    let bucket = Arc::new(MemBucket::with_conditional_writes());
    let index = Arc::new(LandedAndDenied::new());
    let drive = drive_over(bucket.clone(), &index).with_packing(PackOptions::default());
    drive.write("small.txt", b"small", Expect::Any).unwrap();
    assert!(drive
        .entry("small.txt")
        .unwrap()
        .object()
        .unwrap()
        .packed
        .is_some());
    index.lose_the_answer();
    let own = drive
        .promote("small.txt")
        .expect("the change landed: the file names its own object");
    index.recover();
    assert!(own.packed.is_none());
    assert_eq!(drive.get("small.txt").unwrap(), b"small");
}

#[test]
fn x_ar5a_15_a_batch_of_large_files_keeps_the_object_of_a_change_that_landed_and_answered_conflict()
{
    let bucket = Arc::new(MemBucket::with_conditional_writes());
    let index = Arc::new(LandedAndDenied::new());
    let drive = drive_over(bucket.clone(), &index);
    let mut body = Cursor::new(b"a large file, in a batch".to_vec());
    let mut items = vec![BatchStream::new(
        "big.bin",
        &mut body as &mut (dyn std::io::Read + Send),
    )];
    index.lose_the_answer();
    let results = drive.put_from_many(&mut items);
    assert!(
        results[0].is_ok(),
        "the change landed: the index names the object ({:?})",
        results[0]
    );
    index.recover();
    assert_eq!(drive.get("big.bin").unwrap(), b"a large file, in a batch");
}

#[test]
fn x_ar5a_15_the_object_of_a_change_the_index_refused_for_good_goes_in_every_one_of_the_four_places(
) {
    // bind: the path must not be there.
    let bucket = Arc::new(MemBucket::with_conditional_writes());
    let index = Arc::new(LandedAndDenied::new());
    let drive = drive_over(bucket.clone(), &index);
    drive.write("taken.txt", b"first", Expect::Any).unwrap();
    let before = data_objects(&bucket);
    let refused = drive.write("taken.txt", b"second", Expect::Absent);
    assert!(
        matches!(refused, Err(DriveError::Conflict { .. })),
        "{refused:?}"
    );
    assert_eq!(
        data_objects(&bucket),
        before,
        "bind: the new object left again"
    );

    // rewrite: the path was written meanwhile (the entry the pass read is not the file's now).
    let entry = drive.entry("taken.txt").unwrap();
    drive.write("taken.txt", b"third", Expect::Any).unwrap();
    let before = data_objects(&bucket);
    let mut body = Cursor::new(b"first".to_vec());
    let outcome = drive
        .rewrite(
            "taken.txt",
            &entry,
            &mut body,
            drive.options(),
            &|_| true,
            &|| {},
        )
        .unwrap();
    assert!(matches!(outcome, Rewrite::Conflict));
    assert_eq!(
        data_objects(&bucket),
        before,
        "rewrite: the new object left again"
    );

    // the batch: the key must not be there.
    let mut body = Cursor::new(b"another file".to_vec());
    let absent = Precondition::Absent;
    let mut items =
        vec![
            BatchStream::new("taken.txt", &mut body as &mut (dyn std::io::Read + Send))
                .when(&absent),
        ];
    let results = drive.put_from_many(&mut items);
    assert!(
        matches!(results[0], Err(DriveError::Conflict { .. })),
        "{:?}",
        results[0]
    );
    assert_eq!(
        data_objects(&bucket),
        before,
        "the batch: the new object left again"
    );
}

/// A bucket that answers every conditional write "precondition failed" and stores nothing: a proxy
/// that refuses for a reason of its own.
struct Refuses412(MemBucket);

impl Drive for Refuses412 {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.0.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.0.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.0.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.0.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.0.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.0.head(key)
    }
    fn put_if(
        &self,
        key: &str,
        _bytes: &[u8],
        _condition: &Precondition,
    ) -> Result<Option<String>, DriveError> {
        Err(DriveError::Conflict {
            key: key.to_string(),
        })
    }
}

/// A bucket whose conditional write lands and answers "precondition failed" (the repeat of a
/// request whose first answer was lost met the object it had made).
struct LandsThenRefuses(MemBucket);

impl Drive for LandsThenRefuses {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.0.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.0.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.0.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.0.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.0.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.0.head(key)
    }
    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        _condition: &Precondition,
    ) -> Result<Option<String>, DriveError> {
        self.0.put(key, bytes)?;
        Err(DriveError::Conflict {
            key: key.to_string(),
        })
    }
}

#[test]
fn az_c13_a_precondition_failure_for_an_object_that_is_not_there_is_not_a_write_that_landed() {
    let bucket = Arc::new(Refuses412(MemBucket::with_conditional_writes()));
    let drive = EncryptedDrive::new(
        bucket.clone(),
        DriveKey::generate().unwrap(),
        Arc::new(MemoryIndex::new()),
    );
    let put = drive.put("a.txt", b"never stored");
    assert!(put.is_err(), "the storage holds no such object: {put:?}");
    assert!(
        matches!(drive.entry("a.txt"), Err(DriveError::NotFound { .. })),
        "nothing may name an object that is not in the bucket"
    );
}

#[test]
fn az_c13_a_precondition_failure_for_an_object_of_the_length_sent_is_the_write_itself() {
    let bucket = Arc::new(LandsThenRefuses(MemBucket::with_conditional_writes()));
    let drive = EncryptedDrive::new(
        bucket.clone(),
        DriveKey::generate().unwrap(),
        Arc::new(MemoryIndex::new()),
    );
    drive
        .put("a.txt", b"stored once, answered twice")
        .expect("the repeat met the object the first request made");
    assert_eq!(drive.get("a.txt").unwrap(), b"stored once, answered twice");
}

// ==== X-DELTA-SYNC7-1: what a refusal of the repeat of a write proves ====

/// An index in memory that keeps no history, whose next change is answered with `error` and changes
/// nothing: the answer of the last request of a write the transport sent again. (Whether the first
/// request lands later is the business of the tests over the late-swap bucket,
/// `tests/meta/lost_answers.rs`; here it never does.)
struct AnswersWith {
    inner: MemoryIndex,
    error: Mutex<Option<DriveError>>,
}

impl AnswersWith {
    fn new(error: DriveError) -> AnswersWith {
        AnswersWith {
            inner: MemoryIndex::new(),
            error: Mutex::new(Some(error)),
        }
    }
}

impl NameIndex for AnswersWith {
    fn live_objects(
        &self,
        _now: u64,
    ) -> Result<Option<crate::meta::reclaim::LiveObjects>, DriveError> {
        Ok(None)
    }

    fn get(&self, path: &str) -> Result<Option<IndexEntry>, DriveError> {
        self.inner.get(path)
    }

    fn list(&self, request: &ListRequest) -> Result<IndexPage, DriveError> {
        self.inner.list(request)
    }

    fn apply(&self, changes: Vec<IndexChange>) -> Result<Released, DriveError> {
        if let Some(error) = self.error.lock().unwrap().take() {
            return Err(error);
        }
        self.inner.apply(changes)
    }
}

fn node_says(code: AzlinError) -> DriveError {
    DriveError::service(ServiceError {
        status: 403,
        azlin_error: Some(code),
        ..ServiceError::default()
    })
}

/// The refusals of POLICY the node answers: every one of them is the answer of the LAST request, and
/// none of them is proof that the first request did not land. Through the production door: a write
/// whose index change is answered so keeps its object in the bucket - written in the journal of what is
/// in flight - and the upkeep a stale time later clears it through the gate (an index with no history:
/// nothing names it, the object goes). RED on the old code: the object left the bucket at once, on the
/// refusal's word (`Staged::failed` -> `Refusal::of_object` took `Certainty::Refused` for proof).
#[test]
fn x_delta_sync7_1_a_refusal_of_policy_keeps_the_new_object_for_the_upkeep() {
    let refusals = [
        (
            "Denied",
            DriveError::Denied {
                message: "the drive is read only".into(),
            },
        ),
        ("QuotaExceeded", node_says(AzlinError::QuotaExceeded)),
        ("ReadOnlyMoving", node_says(AzlinError::ReadOnlyMoving)),
        ("ReadOnlyUnpaid", node_says(AzlinError::ReadOnlyUnpaid)),
        ("ReadOnlyLockdown", node_says(AzlinError::ReadOnlyLockdown)),
        ("SessionExpired", node_says(AzlinError::SessionExpired)),
        ("ClockSkew", node_says(AzlinError::ClockSkew)),
        ("DeletePaused", node_says(AzlinError::DeletePaused)),
    ];
    for (name, refusal) in refusals {
        assert_eq!(
            refusal.certainty(),
            Certainty::Refused,
            "{name}: the table calls it a refusal; the compensation must not take that for proof"
        );
        let bucket = Arc::new(MemBucket::with_conditional_writes());
        let index = Arc::new(AnswersWith::new(refusal.clone()));
        let as_index: Arc<dyn NameIndex> = index.clone();
        let drive = EncryptedDrive::new(bucket.clone(), DriveKey::generate().unwrap(), as_index);
        let put = drive.write("a.txt", b"the only copy", Expect::Any);
        assert_eq!(
            put.as_ref().err(),
            Some(&refusal),
            "{name}: the refusal is handed on"
        );
        assert_eq!(
            data_objects(&bucket).len(),
            1,
            "{name}: the object of a change that may still land left the bucket on the refusal's word"
        );
        assert_eq!(bucket.deletes(), 0, "{name}");
        // Not stale yet: the writer may still be at it.
        assert_eq!(drive.recover_packs(now_unix()).unwrap(), 0, "{name}");
        assert_eq!(data_objects(&bucket).len(), 1, "{name}");
        // A stale time later nothing names it (the change never landed): the one gate lets it go.
        let later = now_unix() + JOURNAL_STALE_SECS + 1;
        assert_eq!(
            drive.recover_packs(later).unwrap(),
            1,
            "{name}: the object was in the journal of what is in flight"
        );
        assert!(
            data_objects(&bucket).is_empty(),
            "{name}: cleared as garbage"
        );
    }
}

/// The controls: a change that was NEVER MADE takes its object back out at once - the index's own check
/// of the expectation (`Conflict`, the four places of `x_ar5a_15_the_object_of_a_change_the_index_...`)
/// and a call that never went out (`Cancelled`, `Locked`): the proof the old rule had for them stays.
#[test]
fn x_delta_sync7_1_a_change_that_never_went_out_takes_its_object_back_at_once() {
    for refusal in [
        DriveError::Cancelled,
        DriveError::Locked { drive: "d".into() },
        DriveError::Conflict {
            key: "a.txt".into(),
        },
    ] {
        let bucket = Arc::new(MemBucket::with_conditional_writes());
        let as_index: Arc<dyn NameIndex> = Arc::new(AnswersWith::new(refusal.clone()));
        let drive = EncryptedDrive::new(bucket.clone(), DriveKey::generate().unwrap(), as_index);
        let put = drive.write("a.txt", b"never named", Expect::Any);
        assert_eq!(put.as_ref().err(), Some(&refusal));
        assert!(
            data_objects(&bucket).is_empty(),
            "{refusal:?}: nothing names the object and the change never went out: it goes"
        );
    }
}

/// A bucket whose delete is refused while `refuse` is set.
struct DeleteRefused {
    inner: MemBucket,
    refuse: AtomicBool,
}

impl Drive for DeleteRefused {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.inner.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.inner.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.inner.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.inner.put(key, bytes)
    }
    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        condition: &Precondition,
    ) -> Result<Option<String>, DriveError> {
        self.inner.put_if(key, bytes, condition)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err(node_says(AzlinError::DeletePaused));
        }
        self.inner.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.inner.head(key)
    }
}

/// The cell "the compensation delete itself is refused": the change never went out, the bucket will
/// not delete the object: it stays and is journaled, and the upkeep clears it once the bucket lets it.
#[test]
fn x_delta_sync7_1_a_compensation_the_bucket_refuses_leaves_the_object_for_the_upkeep() {
    let bucket = Arc::new(DeleteRefused {
        inner: MemBucket::with_conditional_writes(),
        refuse: AtomicBool::new(true),
    });
    let as_index: Arc<dyn NameIndex> = Arc::new(AnswersWith::new(DriveError::Conflict {
        key: "a.txt".into(),
    }));
    let drive = EncryptedDrive::new(bucket.clone(), DriveKey::generate().unwrap(), as_index);
    assert!(matches!(
        drive.write("a.txt", b"never named", Expect::Any),
        Err(DriveError::Conflict { .. })
    ));
    assert_eq!(
        bucket.inner.keys().len(),
        1,
        "the bucket would not delete it"
    );
    let later = now_unix() + JOURNAL_STALE_SECS + 1;
    assert!(
        drive.recover_packs(later).is_err(),
        "the bucket still refuses: the upkeep says so and the object stays in the journal"
    );
    assert_eq!(bucket.inner.keys().len(), 1);
    bucket.refuse.store(false, Ordering::SeqCst);
    assert_eq!(drive.recover_packs(later).unwrap(), 1);
    assert!(
        bucket.inner.keys().is_empty(),
        "cleared once the bucket lets it go"
    );
}
