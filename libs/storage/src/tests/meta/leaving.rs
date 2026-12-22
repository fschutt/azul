//! What leaves a drive ([`crate::meta::leaving`]), step by step: how the days are counted, what stands on the
//! list, what holds it back, and the delete against somebody who is in its way at every single request.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use crate::{
    crypto::{share::note_key, DriveKey, ObjectId as DataId},
    encrypted::{EncryptedDrive, IndexProvider, NameIndex},
    meta::{
        gone_objects, keys,
        leaving::{keep, leaves, Found, Leaving, FILES_MAX, LIST},
        merge::keep_both,
        reclaim::{reclaim, DeleteLicence, Hold},
        Change, IndexProfile, Maintenance, MemoryBucket, MetaError, MetaIndex, MetaIndexProvider, MetaRepo, NotYet, ReclaimMode, ReclaimOptions,
        ReclaimReport, RepoOptions, RestoreSource, ServerClock, RETENTION,
    },
    restore::RestoreNotice,
    sharing, Drive, DriveError,
};

const T0: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

type Repo = MetaRepo<MemoryBucket, DriveKey>;

/// A drive, a clock that both sides agree on, and the device that writes.
struct Lab {
    bucket: MemoryBucket,
    key: DriveKey,
    clock: Arc<AtomicU64>,
    /// The clock of the device that writes.
    laptop: Arc<AtomicU64>,
    drive: EncryptedDrive<MemoryBucket>,
    notice: Arc<std::sync::Mutex<Option<RestoreNotice>>>,
}

fn reads(clock: &Arc<AtomicU64>) -> impl Fn() -> u64 + Send + Sync + 'static {
    let clock = Arc::clone(clock);
    move || clock.load(Ordering::SeqCst)
}

impl Lab {
    fn new() -> Lab {
        let clock = Arc::new(AtomicU64::new(T0));
        let laptop = Arc::new(AtomicU64::new(T0));
        let key = DriveKey::generate().unwrap();
        let bucket = MemoryBucket::new();
        bucket.set_server_clock(reads(&clock));
        let repo = Repo::create(bucket.clone(), key.clone(), "laptop", "Laptop")
            .unwrap()
            .with_clock(reads(&laptop));
        let index: Arc<dyn NameIndex> = Arc::new(MetaIndex::new(repo).with_poll_every(0));
        let drive = EncryptedDrive::new(bucket.clone(), key.clone(), index);
        Lab {
            bucket,
            key,
            clock,
            laptop,
            drive,
            notice: Arc::default(),
        }
    }

    /// It is day `day` for everybody.
    fn day(&self, day: u64) {
        self.clock.store(T0 + day * DAY, Ordering::SeqCst);
        self.laptop.store(T0 + day * DAY, Ordering::SeqCst);
    }

    fn device(&self, name: &str) -> Repo {
        let notice = Arc::clone(&self.notice);
        Repo::open_with(
            self.bucket.clone(),
            self.key.clone(),
            name,
            name,
            &RepoOptions {
                restore: RestoreSource::new(move || notice.lock().unwrap().clone()),
                ..RepoOptions::default()
            },
        )
        .unwrap()
        .with_clock(reads(&self.clock))
    }

    fn round(&self) -> ReclaimReport {
        self.round_of(&mut self.device("desktop"))
    }

    /// A round as every program runs it, with the licence of the test's own.
    fn round_of(&self, repo: &mut Repo) -> ReclaimReport {
        reclaim(repo, &options(), Ok(DeleteLicence::lab())).unwrap()
    }

    /// A round on every day of `days`.
    fn rounds(&self, days: std::ops::RangeInclusive<u64>) -> usize {
        days.map(|day| {
            self.day(day);
            self.round().deleted
        })
        .sum()
    }

    fn object(&self, path: &str) -> DataId {
        self.drive.entry(path).unwrap().bucket_object().unwrap()
    }

    fn there(&self, id: &DataId) -> bool {
        Drive::head(&self.bucket, &id.bucket_key()).is_ok()
    }

    fn list(&self) -> Leaving {
        match Leaving::find(&self.bucket, &self.key).unwrap() {
            Found::Here(list, _) => list,
            Found::Newer => panic!("a list of a newer program"),
        }
    }

    /// a.txt was replaced on day 1: its first version, and the drive with a round a day until `until`.
    fn with_an_old_version(until: u64) -> (Lab, DataId) {
        let lab = Lab::new();
        lab.drive.put("a.txt", b"version one").unwrap();
        let old = lab.object("a.txt");
        lab.day(1);
        lab.drive.put("a.txt", b"version two").unwrap();
        assert_eq!(lab.rounds(1..=until), 0);
        (lab, old)
    }

    /// `files` files that were deleted on day 1, and the drive on day 95: they leave with the next round.
    fn with_files_deleted_on_day_one(files: usize) -> (Lab, Vec<DataId>) {
        let lab = Lab::new();
        let path = |n: usize| format!("f{n}.txt");
        for n in 0..files {
            lab.drive
                .put(&path(n), format!("file {n}").as_bytes())
                .unwrap();
        }
        let all = (0..files).map(|n| lab.object(&path(n))).collect();
        lab.day(1);
        for n in 0..files {
            lab.drive.delete(&path(n)).unwrap();
        }
        assert_eq!(lab.rounds(1..=91), 0);
        lab.day(95);
        (lab, all)
    }
}

fn options() -> ReclaimOptions {
    ReclaimOptions::delete()
}

/// A version that was replaced on day 1 is on the list on day 84 and gone on day 91: ninety days after the
/// first round that saw the drive without it, and a week after it came on the list. The drive reads.
#[test]
fn a_version_goes_on_the_list_a_week_before_and_leaves_after_ninety_days() {
    let (lab, old) = Lab::with_an_old_version(83);
    assert!(
        lab.list().listed.is_empty(),
        "day 83: nothing is on the list"
    );
    lab.day(85);
    let report = lab.round();
    assert_eq!((report.listed, report.deleted), (1, 0), "{}", report.line());
    assert_eq!(report.leaves, Some(T0 + 85 * DAY + LIST));
    assert_eq!(lab.rounds(86..=91), 0);
    assert!(lab.there(&old));
    assert_eq!(lab.rounds(92..=92), 1);
    assert!(!lab.there(&old));
    assert_eq!(lab.drive.get("a.txt").unwrap(), b"version two");
    let list = lab.list();
    assert!(list.listed.is_empty() && list.going.is_empty());
    assert_eq!(lab.rounds(93..=100), 0, "and that was all");
}

/// A computer whose clock is a year behind deletes a file. By the date of its change that was a year ago; by
/// the storage's clock it was today, and the file can be brought back for ninety days.
#[test]
fn a_change_of_a_device_whose_clock_is_a_year_behind_is_as_young_as_it_is() {
    let lab = Lab::new();
    lab.day(400);
    lab.laptop.store(T0 + 35 * DAY, Ordering::SeqCst);
    lab.drive.put("a.txt", b"the only one").unwrap();
    let old = lab.object("a.txt");
    lab.drive.delete("a.txt").unwrap();
    for day in 400..=489 {
        lab.clock.store(T0 + day * DAY, Ordering::SeqCst);
        assert_eq!(lab.round().deleted, 0, "day {day}");
    }
    assert!(lab.there(&old), "eighty-nine days later");
    for day in 490..=492 {
        lab.clock.store(T0 + day * DAY, Ordering::SeqCst);
        lab.round();
    }
    assert!(!lab.there(&old));
}

/// And a computer whose clock is years ahead does not hold the drive's space for years.
#[test]
fn a_change_of_a_device_whose_clock_is_years_ahead_is_as_old_as_it_is() {
    let lab = Lab::new();
    lab.laptop.store(T0 + 2_000 * DAY, Ordering::SeqCst);
    lab.drive.put("a.txt", b"version one").unwrap();
    let old = lab.object("a.txt");
    lab.drive.put("a.txt", b"version two").unwrap();
    assert_eq!(
        (0..=90)
            .map(|day| {
                lab.clock.store(T0 + day * DAY, Ordering::SeqCst);
                lab.round().deleted
            })
            .sum::<usize>(),
        0
    );
    lab.clock.store(T0 + 92 * DAY, Ordering::SeqCst);
    let report = lab.round();
    assert_eq!(report.deleted, 1, "{}", report.line());
    assert_eq!(report.window_rederived, Some(true));
    assert!(!lab.there(&old));
}

/// The device that runs the round has a wrong clock: nothing is counted and nothing is deleted.
#[test]
fn a_round_whose_clock_the_storage_does_not_share_changes_nothing() {
    let (lab, old) = Lab::with_an_old_version(91);
    let list = lab.list();
    let wrong = Arc::new(AtomicU64::new(T0 + 500 * DAY));
    let mut repo = lab.device("desktop").with_clock(reads(&wrong));
    let report = lab.round_of(&mut repo);
    assert!(
        matches!(report.stopped, Some(NotYet::Clock { .. })),
        "{}",
        report.line()
    );
    assert_eq!(lab.list(), list);
    assert!(lab.there(&old));
    // The storage does not say the time.
    let silent = ReclaimOptions {
        server_clock: ServerClock::Required,
        ..options()
    };
    let other = MemoryBucket::new();
    for (key, bytes) in lab.bucket.objects() {
        Drive::put(&other, &key, &bytes).unwrap();
    }
    let mut repo = Repo::open(other, lab.key.clone(), "desktop", "Desktop")
        .unwrap()
        .with_clock(reads(&lab.clock));
    let report = reclaim(&mut repo, &silent, Ok(DeleteLicence::lab())).unwrap();
    assert!(
        matches!(report.stopped, Some(NotYet::Clock { server: None, .. })),
        "{}",
        report.line()
    );
}

/// "Keep everything": what is on the list stays for ninety days more, and what comes on it too. Taking that
/// back lets it go on.
#[test]
fn what_somebody_asked_to_keep_stays_ninety_days_more() {
    let (lab, old) = Lab::with_an_old_version(88);
    assert_eq!(lab.list().listed.len(), 1);
    keep(
        &lab.bucket,
        &lab.key,
        T0 + 88 * DAY,
        RETENTION.versions.as_secs(),
    )
    .unwrap();
    assert_eq!(lab.rounds(89..=177), 0);
    assert!(lab.there(&old));
    lab.day(177);
    let next = leaves(&lab.device("desktop"), T0 + 177 * DAY).unwrap();
    assert_eq!(next.kept_until, Some(T0 + 178 * DAY));
    assert_eq!(next.first, Some(T0 + 178 * DAY));
    assert_eq!(lab.rounds(178..=178), 1);
    assert!(!lab.there(&old));

    let (lab, old) = Lab::with_an_old_version(88);
    keep(
        &lab.bucket,
        &lab.key,
        T0 + 88 * DAY,
        RETENTION.versions.as_secs(),
    )
    .unwrap();
    assert_eq!(lab.rounds(89..=100), 0);
    keep(&lab.bucket, &lab.key, T0 + 100 * DAY, 0).unwrap();
    assert_eq!(lab.rounds(100..=100), 1);
    assert!(!lab.there(&old));
}

/// A drive nobody changed for weeks, and a computer whose clock is behind: "ninety days" are ninety days from
/// today, and not from the last change.
#[test]
fn keep_counts_from_today_on_a_quiet_drive_and_a_slow_clock() {
    let (lab, old) = Lab::with_an_old_version(88);
    keep(
        &lab.bucket,
        &lab.key,
        T0 - 400 * DAY,
        RETENTION.versions.as_secs(),
    )
    .unwrap();
    assert_eq!(lab.list().keep_until, T0 + 178 * DAY);
    assert_eq!(lab.rounds(89..=177), 0);
    assert!(lab.there(&old));
}

/// The computer sleeps in the middle of the deletes. When it wakes it looks at the drive before it deletes the
/// rest: the drive may have been put back to an older state meanwhile. Here its clocks say that it slept, the
/// round stops, and the next one goes on.
#[test]
fn a_round_that_slept_deletes_nothing_more_without_a_look() {
    let (lab, all) = Lab::with_files_deleted_on_day_one(25);
    let first = all.iter().map(DataId::to_hex).min().unwrap();
    let key = DataId::from_hex(&first).unwrap().bucket_key();
    let clock = Arc::clone(&lab.clock);
    lab.bucket.before_next_remove(&key, move || {
        clock.fetch_add(2 * 3_600, Ordering::SeqCst);
    });
    let report = lab.round();
    assert_eq!(report.deleted, 1, "{}", report.line());
    assert!(matches!(report.stopped, Some(NotYet::Clock { .. })));
    assert_eq!(all.iter().filter(|id| lab.there(id)).count(), 24);
    assert_eq!(lab.round().deleted, 24);
}

/// A delete was sent and nobody heard an answer: it may arrive at any later time. So the object stays written down
/// as going, whatever happens - here a link's note that names it - and nobody can put the version back, until the
/// storage has said that it is gone. When the note is gone it is deleted like every other.
#[test]
fn what_was_going_once_never_comes_back() {
    let (lab, old) = Lab::with_an_old_version(91);
    let first = lab.device("phone").history().unwrap().last().unwrap().0;
    lab.day(95);
    lab.bucket.fail_next_write(
        &old.bucket_key(),
        MetaError::Drive(DriveError::Transport(String::from("no answer"))),
    );
    let report = lab.round();
    assert_eq!((report.deleted, report.failed), (0, 1), "{}", report.line());
    assert_eq!(lab.list().going.len(), 1);
    let id = crate::crypto::KeyId([7; 16]);
    let note = crate::meta::leaving::LinkNote {
        objects: vec![old.to_hex()],
        ..Default::default()
    };
    let at = note_key(&id);
    Drive::put(&lab.bucket, &at, &note.seal(&lab.key, &at).unwrap()).unwrap();
    assert_eq!(
        lab.rounds(96..=120),
        0,
        "something names it: it is not deleted"
    );
    assert_eq!(lab.list().going.len(), 1, "and it stays on its way out");
    let mut phone = lab.device("phone");
    let blob = phone.file_at(&first, "a.txt").unwrap().unwrap();
    let back = phone.commit(&[put("back.txt", blob)], "Restore", &mut keep_both);
    assert!(matches!(back, Err(MetaError::Expired { .. })), "{back:?}");
    Drive::delete(&lab.bucket, &at).unwrap();
    assert_eq!(lab.rounds(121..=121), 1);
    assert!(!lab.there(&old) && lab.list().going.is_empty());
}

/// The same file stored again has another object, so a delete of the first one that arrives late meets nothing.
#[test]
fn the_same_bytes_stored_again_are_another_object() {
    let (lab, old) = Lab::with_an_old_version(3);
    lab.drive.put("again.txt", b"version one").unwrap();
    let again = lab.object("again.txt");
    assert_ne!(again, old);
    Drive::delete(&lab.bucket, &old.bucket_key()).unwrap();
    assert_eq!(lab.drive.get("again.txt").unwrap(), b"version one");
}

/// Somebody asks to keep everything while a round deletes. What it has written down as going goes, which is one
/// lot; the rest stays, for this round and the next ones.
#[test]
fn keep_stops_a_round_after_the_lot_it_is_at() {
    let files = 25;
    let (lab, all) = Lab::with_files_deleted_on_day_one(files);
    // The first delete is of the smallest id of the first lot: all came on the list the same day.
    let first = all.iter().map(DataId::to_hex).min().unwrap();
    let key = DataId::from_hex(&first).unwrap().bucket_key();
    let (bucket, drive_key) = (lab.bucket.clone(), lab.key.clone());
    lab.bucket.before_next_remove(&key, move || {
        keep(
            &bucket,
            &drive_key,
            T0 + 95 * DAY,
            RETENTION.versions.as_secs(),
        )
        .unwrap();
    });
    let small = ReclaimOptions {
        caps: crate::meta::Caps {
            batch: 1,
            ..options().caps
        },
        ..options()
    };
    let report = reclaim(&mut lab.device("desktop"), &small, Ok(DeleteLicence::lab())).unwrap();
    assert_eq!(report.deleted, 10, "{}", report.line());
    assert_eq!(lab.rounds(96..=184), 0);
    assert_eq!(all.iter().filter(|id| lab.there(id)).count(), files - 10);
    assert_eq!(lab.rounds(185..=185), files - 10);
}

/// A version on the list is put back: it is the drive's again and off the list, and counts anew when it is
/// replaced again.
#[test]
fn a_version_that_is_put_back_comes_off_the_list() {
    let (lab, old) = Lab::with_an_old_version(88);
    let mut phone = lab.device("phone");
    let first = phone.history().unwrap().last().unwrap().0;
    let blob = phone.file_at(&first, "a.txt").unwrap().unwrap();
    phone
        .commit(&[put("back.txt", blob)], "Restore", &mut keep_both)
        .unwrap();
    assert_eq!(lab.rounds(89..=140), 0);
    assert!(lab.list().listed.is_empty());
    lab.drive.delete("back.txt").unwrap();
    assert_eq!(lab.rounds(141..=230), 0);
    assert!(lab.there(&old));
    assert_eq!(lab.rounds(231..=232), 1);
    assert!(!lab.there(&old));
}

fn put(path: &str, id: crate::meta::ObjectId) -> Change {
    Change::Put {
        path: path.to_string(),
        id,
    }
}

/// What a link opens stays while the link is there, and a week longer; a link that has ended holds nothing.
#[test]
fn a_link_keeps_what_it_opens() {
    let lab = Lab::new();
    lab.drive.put("a.txt", b"version one").unwrap();
    let shared = lab.object("a.txt");
    let link = sharing::share(&lab.drive, &["a.txt"], None, None, None).unwrap();
    // The owner's record of the link, and what a later program may keep beside it: the rounds touch neither.
    let record = crate::share_records::record_key(&link.id);
    let beside = format!(".azlin/shares/{}.later", link.id.to_hex());
    for key in [&record, &beside] {
        Drive::put(&lab.bucket, key, b"somebody's").unwrap();
    }
    lab.day(1);
    lab.drive.put("a.txt", b"version two").unwrap();
    assert_eq!(lab.rounds(1..=300), 0);
    let entry = &link.manifest.entries[0];
    assert_eq!(
        sharing::read_shared_entry(&lab.bucket, entry, &link.key).unwrap(),
        b"version one"
    );
    assert_eq!(Drive::get(&lab.bucket, &record).unwrap(), b"somebody's");
    sharing::revoke_share(&lab.bucket, &link.id).unwrap();
    assert!(
        Drive::head(&lab.bucket, &note_key(&link.id)).is_err(),
        "its note went with it"
    );
    assert_eq!(lab.rounds(301..=306), 0, "a week after the link");
    assert_eq!(lab.rounds(307..=308), 1);
    assert!(!lab.there(&shared));
    assert_eq!(Drive::get(&lab.bucket, &beside).unwrap(), b"somebody's");
}

/// A link of an older program has no note of what it opens: whatever the drive had since it was made stays.
#[test]
fn a_link_without_a_note_holds_back_everything_since_it_was_made() {
    let (lab, old) = Lab::with_an_old_version(5);
    // The bucket of these tests says no dates in its listing, so such a link was "always there".
    let link = sharing::share(&lab.drive, &["a.txt"], None, None, None).unwrap();
    Drive::delete(&lab.bucket, &note_key(&link.id)).unwrap();
    assert_eq!(lab.rounds(6..=200), 0);
    assert!(lab.there(&old));
    sharing::revoke_share(&lab.bucket, &link.id).unwrap();
    assert_eq!(lab.rounds(201..=210), 1);
}

/// The drive moved to another server, which dates every object anew. A link without a note is still as old as it
/// was when a round first saw it, and forgotten when it is gone.
#[test]
fn a_link_is_as_old_as_a_round_first_saw_it() {
    use crate::meta::leaving::Linked;

    let links = |made: &[(&str, u64)]| {
        let mut links = Linked::default();
        for (id, at) in made {
            links.without_note.insert((*id).to_string(), *at);
        }
        links
    };
    let mut list = Leaving::default();
    let mut first = links(&[("one", T0), ("two", T0 + 5 * DAY)]);
    list.date_links(&mut first);
    let mut moved = links(&[("one", T0 + 200 * DAY), ("two", T0 + 200 * DAY)]);
    list.date_links(&mut moved);
    assert_eq!(moved.without_note["one"], T0);
    assert_eq!(moved.without_note["two"], T0 + 5 * DAY);
    list.date_links(&mut links(&[("two", T0 + 200 * DAY)]));
    let mut again = links(&[("one", T0 + 300 * DAY)]);
    list.date_links(&mut again);
    assert_eq!(
        again.without_note["one"],
        T0 + 300 * DAY,
        "another link of that name"
    );
}

/// The computer that makes a link sleeps between the note and the link. The note alone holds what it names for
/// longer than a version is kept, so the link opens when it comes.
#[test]
fn a_note_without_its_link_holds_for_a_hundred_days() {
    let lab = Lab::new();
    lab.drive.put("a.txt", b"the file").unwrap();
    let shared = lab.object("a.txt");
    let link = sharing::share(&lab.drive, &["a.txt"], None, None, None).unwrap();
    let manifest = crate::crypto::share::manifest_key(&link.id);
    let bytes = Drive::get(&lab.bucket, &manifest).unwrap();
    Drive::delete(&lab.bucket, &manifest).unwrap();
    lab.day(1);
    lab.drive.delete("a.txt").unwrap();
    assert_eq!(lab.rounds(1..=98), 0);
    Drive::put(&lab.bucket, &manifest, &bytes).unwrap();
    assert_eq!(lab.rounds(99..=300), 0);
    assert!(lab.there(&shared));
}

/// A device that was away for months renames, moves and copies small files that another device has moved into
/// another pack meanwhile, and the old pack is gone. It read the names from its own copy of the index: the change
/// asks for the pack too, finds another one, and takes that.
#[test]
fn what_is_renamed_after_months_away_is_in_the_pack_of_today() {
    use crate::{packing::PackOptions, BatchMove, BatchPut};

    let open = |lab: &Lab, name: &str, poll: u64| {
        let index: Arc<dyn NameIndex> =
            Arc::new(MetaIndex::new(lab.device(name)).with_poll_every(poll));
        EncryptedDrive::new(lab.bucket.clone(), lab.key.clone(), index)
            .with_packing(PackOptions::default())
    };
    type Change = fn(&EncryptedDrive<MemoryBucket>) -> Result<(), DriveError>;
    let changes: [(&str, Change, &[&str]); 4] = [
        ("rename", |d| d.rename("docs/a.txt", "a.txt"), &["a.txt"]),
        (
            "rename a folder",
            |d| d.rename("docs/", "papers/"),
            &["papers/a.txt", "papers/b.txt"],
        ),
        (
            "copy",
            |d| d.copy("docs/a.txt", "a.txt"),
            &["a.txt", "docs/a.txt"],
        ),
        (
            "move",
            |d| {
                d.move_many(&[
                    BatchMove::new("docs/a.txt", "a.txt"),
                    BatchMove::new("docs/b.txt", "b.txt"),
                ])
                .into_iter()
                .collect()
            },
            &["a.txt", "b.txt"],
        ),
    ];
    for (what, change, paths) in changes {
        let lab = Lab::new();
        let at_home = open(&lab, "at home", 0);
        let items = [
            BatchPut::new("docs/a.txt", b"a small file"),
            BatchPut::new("docs/b.txt", b"another small file"),
        ];
        for put in at_home.put_many(&items) {
            put.unwrap();
        }
        // It polls once, and then never again on its own: a device that is away.
        let away = open(&lab, "away", u64::MAX);
        let old = away.entry("docs/a.txt").unwrap().bucket_object().unwrap();
        away.entry("docs/b.txt").unwrap();
        at_home.put("c.txt", b"a third small file").unwrap();
        at_home.repack(T0).unwrap();
        let now = at_home.entry("docs/a.txt").unwrap();
        assert_ne!(
            now.bucket_object(),
            Some(old),
            "{what}: it is in another pack"
        );
        assert_eq!(
            now.object_id(),
            away.entry("docs/a.txt").unwrap().object_id()
        );
        Drive::delete(&lab.bucket, &old.bucket_key()).unwrap();
        change(&away).unwrap_or_else(|e| panic!("{what}: {e}"));
        for path in paths {
            assert!(at_home.get(path).is_ok(), "{what}: {path} reads");
        }
    }
}

/// The drive is put back to an older state. Its days are counted anew: what somebody looks for after a restore
/// is there for ninety days. A device that has not heard of the restore stops.
#[test]
fn after_a_restore_of_the_drive_the_days_are_counted_anew() {
    let (lab, old) = Lab::with_an_old_version(88);
    assert_eq!(lab.list().listed.len(), 1);
    let mut late = lab.device("late");
    *lab.notice.lock().unwrap() = Some(RestoreNotice {
        epoch: 1,
        ..RestoreNotice::default()
    });
    assert_eq!(lab.rounds(89..=178), 0, "eighty-nine days");
    assert!(lab.there(&old));
    // It opened its copy before the announcement, and its account has not told it yet.
    *lab.notice.lock().unwrap() = None;
    let report = lab.round_of(&mut late);
    assert_eq!(report.stopped, Some(NotYet::Restored), "{}", report.line());
    *lab.notice.lock().unwrap() = Some(RestoreNotice {
        epoch: 1,
        ..RestoreNotice::default()
    });
    assert_eq!(lab.rounds(179..=180), 1);
}

/// A program that may not delete yet counts the days and keeps the list all the same, and one that may goes on from
/// there.
#[test]
fn a_program_that_only_marks_deletes_nothing_and_its_days_count() {
    let lab = Lab::new();
    lab.drive.put("a.txt", b"version one").unwrap();
    let old = lab.object("a.txt");
    lab.day(1);
    lab.drive.put("a.txt", b"version two").unwrap();
    for day in 1..=120 {
        lab.day(day);
        let report = reclaim(
            &mut lab.device("desktop"),
            &ReclaimOptions::mark(),
            Err(Hold::Configured),
        )
        .unwrap();
        assert_eq!(report.deleted, 0, "day {day}");
    }
    assert!(lab.there(&old));
    let list = lab.list();
    assert_eq!((list.listed.len(), list.going.len()), (1, 0));
    assert_eq!(lab.rounds(121..=121), 1);
    assert!(!lab.there(&old));
}

/// What AzDrive and the command line run: the upkeep of a provider that marks writes down the state it saw.
#[test]
fn the_upkeep_of_a_provider_that_marks_counts_the_days() {
    let bucket = MemoryBucket::new();
    bucket.set_server_clock(crate::time::now_unix);
    let shared: Arc<dyn Drive> = Arc::new(bucket.clone());
    let key = DriveKey::generate().unwrap();
    let provider = MetaIndexProvider::new(IndexProfile {
        reclaim: ReclaimOptions::mark(),
        ..IndexProfile::in_memory("Laptop")
    });
    let index = provider.open_index("d_1", Arc::clone(&shared), &key).unwrap();
    let drive = EncryptedDrive::new(Arc::clone(&shared), key.clone(), index);
    drive.put("a.txt", b"a file").unwrap();
    let done = provider
        .upkeep("d_1", shared, &key, &Maintenance::default())
        .unwrap()
        .expect("nobody else holds the lease");
    let report = done.reclaim.expect("a round is due").unwrap();
    assert_eq!((report.held, report.deleted), (Some(Hold::Configured), 0), "{}", report.line());
    let Found::Here(list, _) = Leaving::find(&bucket, &key).unwrap() else {
        panic!("a list of a newer program");
    };
    assert_eq!(list.seen.len(), 1, "{}", report.line());
}

/// An upload that no change named waits two weeks, and two weeks more when the drive is put back meanwhile.
#[test]
fn an_upload_nobody_named_waits_its_whole_time_again_after_a_restore() {
    let lab = Lab::new();
    lab.drive.put("a.txt", b"a file").unwrap();
    let upload = DataId::from_hex(&"5a".repeat(16)).unwrap();
    Drive::put(&lab.bucket, &upload.bucket_key(), b"sealed").unwrap();
    crate::meta::leaving::give_up(&lab.bucket, &lab.key, &[upload]).unwrap();
    assert_eq!(lab.rounds(1..=10), 0);
    *lab.notice.lock().unwrap() = Some(RestoreNotice {
        epoch: 1,
        ..RestoreNotice::default()
    });
    assert_eq!(lab.rounds(11..=24), 0, "fourteen days from the first round after it");
    assert!(lab.there(&upload));
    assert_eq!(lab.rounds(25..=26), 1);
    assert!(!lab.there(&upload));
}

/// The key of the drive changes: the days that were counted count on. A list under a key nobody holds starts
/// again, and one of a newer program is left alone.
#[test]
fn the_list_goes_with_the_key_and_a_newer_one_is_left_alone() {
    let (lab, _) = Lab::with_an_old_version(88);
    let new = DriveKey::generate().unwrap();
    crate::meta::leaving::rekey(&lab.bucket, &lab.key, &new);
    let Found::Here(moved, _) = Leaving::find(&lab.bucket, &new).unwrap() else {
        panic!("newer");
    };
    assert_eq!((moved.listed.len(), moved.seen.is_empty()), (1, false));
    let stranger = DriveKey::generate().unwrap();
    let Found::Here(none, version) = Leaving::find(&lab.bucket, &stranger).unwrap() else {
        panic!("newer");
    };
    assert!(none.seen.is_empty() && version.is_some());

    let (lab, old) = Lab::with_an_old_version(91);
    let newer = crate::meta::wal::seal_json(
        &lab.key,
        keys::LEAVING,
        &serde_json::json!({"format": 2, "something": "else"}),
    )
    .unwrap();
    lab.bucket.overwrite(keys::LEAVING, &newer);
    lab.day(95);
    let report = lab.round();
    assert_eq!(report.stopped, Some(NotYet::NewerList), "{}", report.line());
    assert!(lab.there(&old));
    assert!(matches!(
        Leaving::find(&lab.bucket, &lab.key).unwrap(),
        Found::Newer
    ));
    assert!(keep(&lab.bucket, &lab.key, T0, DAY).is_err());
}

/// The size of a link's note does not count the files of the link.
#[test]
fn the_note_of_a_link_is_padded() {
    let lab = Lab::new();
    for n in 0..40 {
        lab.drive
            .put(&format!("docs/f{n}.txt"), format!("file {n}").as_bytes())
            .unwrap();
    }
    let size = |paths: &[&str], end: Option<u64>| {
        let link = sharing::share(&lab.drive, paths, None, end, None).unwrap();
        Drive::get(&lab.bucket, &note_key(&link.id)).unwrap().len()
    };
    let one = size(&["docs/f1.txt"], None);
    assert_eq!(size(&["docs/"], None), one);
    assert_eq!(size(&["docs/f1.txt"], Some(T0 + 5_000 * DAY)), one);
}

/// A device that missed a change of the drive's key asks to keep everything: it is told that it cannot, and the
/// drive's list stays as it is.
#[test]
fn a_device_with_another_key_does_not_begin_a_list_of_its_own() {
    let (lab, _) = Lab::with_an_old_version(88);
    let before = lab.list();
    let other = DriveKey::generate().unwrap();
    let asked = keep(&lab.bucket, &other, T0 + 88 * DAY, DAY);
    assert!(
        matches!(
            asked,
            Err(MetaError::Sealed {
                other_key: true,
                ..
            })
        ),
        "{asked:?}"
    );
    assert_eq!(lab.list(), before);
}

/// Something is on the list that no change of the drive ever released (a damaged list, a faulty program): it is
/// not deleted on the list's word. Here it is an upload that is on its way.
#[test]
fn what_the_history_does_not_show_released_is_not_deleted_on_the_lists_word() {
    let (lab, old) = Lab::with_an_old_version(91);
    let upload = DataId::generate().unwrap();
    Drive::put(&lab.bucket, &upload.bucket_key(), b"on its way").unwrap();
    Leaving::update(&lab.bucket, &lab.key, &mut |list| {
        let mut item = list.listed[0].clone();
        item.object = upload.to_hex();
        list.listed.push(item);
        true
    })
    .unwrap();
    assert_eq!(lab.rounds(92..=99), 1);
    assert!(!lab.there(&old) && lab.there(&upload));
}

/// What the storage sees of the list: one object, its size in steps of 4 KiB.
#[test]
fn the_list_is_padded() {
    let (lab, _) = Lab::with_an_old_version(3);
    let sizes: Vec<usize> = (4..=90)
        .map(|day| {
            lab.day(day);
            lab.drive
                .put(&format!("f{day}.txt"), format!("file {day}").as_bytes())
                .unwrap();
            lab.round();
            Drive::get(&lab.bucket, keys::LEAVING).unwrap().len()
        })
        .collect();
    let overhead = sizes[0] % 4_096;
    assert!(
        sizes.iter().all(|size| size % 4_096 == overhead),
        "{sizes:?}"
    );
    assert!(sizes.last().unwrap() > &sizes[0], "it did grow: {sizes:?}");
}

/// The list a person reads: where the files were, when they were replaced or deleted, and when they leave.
#[test]
fn the_list_names_the_files() {
    let lab = Lab::new();
    lab.drive.put("a.txt", b"version one").unwrap();
    lab.drive.put("docs/b.txt", b"another").unwrap();
    lab.drive.put("docs/deep/c.txt", b"a third").unwrap();
    lab.day(1);
    lab.drive.put("a.txt", b"version two").unwrap();
    lab.drive.delete_folder("docs/").unwrap();
    let repo = lab.device("desktop");
    assert_eq!(leaves(&repo, T0 + DAY).unwrap().counting_since, None);
    lab.rounds(1..=86);
    let next = leaves(&lab.device("desktop"), T0 + 86 * DAY).unwrap();
    assert_eq!((next.count, next.files.len()), (3, 3));
    assert_eq!(next.counting_since, Some(T0 + DAY));
    assert_eq!(next.kept_until, None);
    let said: Vec<(&str, u64, bool, i64)> = next
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.size, f.deleted, f.released))
        .collect();
    let day_one = i64::try_from(T0 + DAY).unwrap();
    assert_eq!(
        said,
        vec![
            ("a.txt", 11, false, day_one),
            ("docs/b.txt", 7, true, day_one),
            ("docs/deep/c.txt", 7, true, day_one),
        ]
    );
    assert!(next.files.iter().all(|f| Some(f.leaves) == next.first));
    assert!(next.bytes > 0 && next.files.len() <= FILES_MAX);
}

/// A copy that waited: the file it copies was deleted and its bytes are long gone.
#[test]
fn a_copy_names_only_what_the_drive_still_names() {
    let lab = Lab::new();
    lab.drive.put("a.txt", b"the file").unwrap();
    // The copy read a.txt; before its change goes out somebody deletes it.
    let mut phone = lab.device("phone");
    lab.bucket.before_next_replace(keys::MANIFEST, move || {
        phone
            .commit(
                &[Change::Delete {
                    path: String::from("a.txt"),
                }],
                "phone",
                &mut keep_both,
            )
            .unwrap();
    });
    let copied = lab.drive.copy("a.txt", "b.txt");
    assert!(
        matches!(copied, Err(DriveError::NotFound { .. })),
        "{copied:?}"
    );
    assert!(lab.drive.entry("b.txt").is_err());
}

// ==== Somebody in the way, at every request ====

/// A bucket that does something before its `n`-th request.
struct Meddled {
    inner: MemoryBucket,
    left: std::sync::Mutex<(usize, Option<Box<dyn FnOnce() + Send>>)>,
    asked: AtomicU64,
}

impl Meddled {
    fn over(
        inner: &MemoryBucket,
        n: usize,
        meddle: impl FnOnce() + Send + 'static,
    ) -> Arc<Meddled> {
        Arc::new(Meddled {
            inner: inner.clone(),
            left: std::sync::Mutex::new((n, Some(Box::new(meddle)))),
            asked: AtomicU64::new(0),
        })
    }

    fn request(&self) {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let meddle = {
            let mut left = self.left.lock().unwrap();
            if left.0 > 0 {
                left.0 -= 1;
                None
            } else {
                left.1.take()
            }
        };
        if let Some(meddle) = meddle {
            meddle();
        }
    }
}

impl crate::meta::Bucket for Meddled {
    fn read(&self, key: &str) -> Result<Option<(Vec<u8>, String)>, MetaError> {
        self.request();
        self.inner.read(key)
    }
    fn read_if_changed(&self, key: &str, known: &str) -> Result<crate::meta::Fetched, MetaError> {
        self.request();
        self.inner.read_if_changed(key, known)
    }
    fn read_range(&self, key: &str, range: crate::ByteRange) -> Result<Vec<u8>, MetaError> {
        self.request();
        crate::meta::Bucket::read_range(&self.inner, key, range)
    }
    fn create(&self, key: &str, bytes: &[u8]) -> Result<Option<String>, MetaError> {
        self.request();
        self.inner.create(key, bytes)
    }
    fn replace(&self, key: &str, bytes: &[u8], known: &str) -> Result<Option<String>, MetaError> {
        self.request();
        self.inner.replace(key, bytes, known)
    }
    fn remove(&self, key: &str) -> Result<(), MetaError> {
        self.request();
        crate::meta::Bucket::remove(&self.inner, key)
    }
    fn list_keys(&self, prefix: &str) -> Result<Vec<crate::meta::Listed>, MetaError> {
        self.request();
        self.inner.list_keys(prefix)
    }
    fn exists(&self, key: &str) -> Result<bool, MetaError> {
        self.request();
        self.inner.exists(key)
    }
    fn modified_of(&self, key: &str) -> Result<Option<u64>, MetaError> {
        self.request();
        self.inner.modified_of(key)
    }
}

/// The drive on the day before two old versions leave, as bytes: every try starts from it.
struct Stage {
    objects: Vec<(String, Vec<u8>)>,
    key: DriveKey,
    /// The two versions that leave, and where they were.
    old: Vec<(DataId, String)>,
}

impl Stage {
    fn new() -> Stage {
        let lab = Lab::new();
        let mut old = Vec::new();
        for path in ["a.txt", "b.txt"] {
            lab.drive
                .put(path, format!("one of {path}").as_bytes())
                .unwrap();
            old.push((lab.object(path), path.to_string()));
        }
        lab.day(1);
        lab.drive.put("a.txt", b"two").unwrap();
        lab.drive.delete("b.txt").unwrap();
        assert_eq!(lab.rounds(1..=91), 0);
        assert_eq!(lab.list().listed.len(), 2);
        Stage {
            objects: lab.bucket.objects(),
            key: lab.key.clone(),
            old,
        }
    }

    fn bucket(&self) -> MemoryBucket {
        let bucket = MemoryBucket::new();
        for (key, bytes) in &self.objects {
            Drive::put(&bucket, key, bytes).unwrap();
        }
        bucket.set_server_clock(|| T0 + 95 * DAY);
        bucket
    }

    fn device<B: crate::meta::Bucket>(&self, bucket: B, name: &str) -> MetaRepo<B, DriveKey> {
        MetaRepo::open(bucket, self.key.clone(), name, name)
            .unwrap()
            .with_clock(|| T0 + 95 * DAY)
    }

    /// Puts the first version of a.txt back as `back.txt`, as azlin-cloud-kit does: looks whether its bytes are
    /// there, then commits. `Ok(false)`: they are gone.
    fn put_back<B: crate::meta::Bucket>(
        &self,
        repo: &mut MetaRepo<B, DriveKey>,
    ) -> Result<bool, MetaError> {
        repo.pull()?;
        repo.fetch_all()?;
        let first = repo
            .history()?
            .into_iter()
            .rev()
            .find_map(|(id, _)| repo.file_at(&id, "a.txt").unwrap())
            .unwrap();
        if !gone_objects(repo, &[first])?.is_empty() {
            return Ok(false);
        }
        match repo.commit(&[put("back.txt", first)], "Restore", &mut keep_both) {
            Ok(_) => Ok(true),
            Err(MetaError::Expired { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn round<B: crate::meta::Bucket>(
        &self,
        bucket: B,
        name: &str,
    ) -> Result<ReclaimReport, MetaError> {
        let mut repo =
            MetaRepo::open(bucket, self.key.clone(), name, name)?.with_clock(|| T0 + 95 * DAY);
        reclaim(&mut repo, &options(), Ok(DeleteLicence::lab()))
    }

    fn there(&self, bucket: &MemoryBucket, at: usize) -> bool {
        Drive::head(bucket, &self.old[at].0.bucket_key()).is_ok()
    }

    /// The drive names nothing that is gone.
    fn whole(&self, bucket: &MemoryBucket, what: &str) {
        let repo = self.device(bucket.clone(), "witness");
        let root = repo.root().unwrap().unwrap();
        for (path, (mode, id)) in crate::meta::tree::walk(repo.objects(), &root).unwrap() {
            if mode == crate::meta::Mode::File {
                let entry =
                    crate::meta::pointer::decode(repo.objects().blob(&id).unwrap()).unwrap();
                let key = entry.bucket_object().unwrap().bucket_key();
                assert!(Drive::head(bucket, &key).is_ok(), "{what}: {path} is gone");
            }
        }
    }
}

/// How many requests a round of `stage` makes.
fn requests_of_a_round(stage: &Stage) -> usize {
    let bucket = stage.bucket();
    let port = Meddled::over(&bucket, usize::MAX, || {});
    assert_eq!(
        stage.round(Arc::clone(&port), "desktop").unwrap().deleted,
        2
    );
    usize::try_from(port.asked.load(Ordering::SeqCst)).unwrap()
}

/// Somebody puts an old version back at every single moment of the round that deletes it. Either it comes back
/// and stays, or they are told that it is gone.
#[test]
fn a_version_put_back_at_any_moment_of_the_delete_is_there_or_said_to_be_gone() {
    let stage = Arc::new(Stage::new());
    let (mut back, mut refused) = (0, 0);
    for n in 0..requests_of_a_round(&stage) {
        let bucket = stage.bucket();
        let answer = Arc::new(std::sync::Mutex::new(None));
        let port = {
            let (stage, bucket2, answer) =
                (Arc::clone(&stage), bucket.clone(), Arc::clone(&answer));
            Meddled::over(&bucket, n, move || {
                let mut phone = stage.device(bucket2, "phone");
                *answer.lock().unwrap() = Some(stage.put_back(&mut phone).unwrap());
            })
        };
        stage.round(port, "desktop").unwrap();
        let came_back = answer.lock().unwrap().unwrap();
        stage.whole(&bucket, &format!("request {n}"));
        assert_eq!(stage.there(&bucket, 0), came_back, "request {n}");
        if came_back {
            back += 1;
        } else {
            refused += 1;
        }
        // The rest goes with the next round at the latest.
        stage.round(bucket.clone(), "desktop").unwrap();
        assert!(!stage.there(&bucket, 1), "request {n}");
    }
    assert!(
        back > 10 && refused > 2,
        "both happened: {back} and {refused}"
    );
}

/// The other way round: the device that puts the version back stands still at every single one of its requests
/// while a whole round goes by.
#[test]
fn a_device_that_stands_still_while_the_round_goes_by_names_nothing_that_is_gone() {
    let stage = Arc::new(Stage::new());
    let mut refused = 0;
    for n in 0.. {
        let bucket = stage.bucket();
        let port = {
            let (stage, bucket) = (Arc::clone(&stage), bucket.clone());
            Meddled::over(&bucket.clone(), n, move || {
                stage.round(bucket, "desktop").unwrap();
            })
        };
        let mut phone = stage.device(Arc::clone(&port), "phone");
        let came_back = stage.put_back(&mut phone).unwrap();
        if port.left.lock().unwrap().1.is_some() {
            assert!(n > 10, "it was in the way of every request");
            break;
        }
        stage.whole(&bucket, &format!("request {n}"));
        assert_eq!(stage.there(&bucket, 0), came_back, "request {n}");
        refused += usize::from(!came_back);
    }
    assert!(refused > 10, "{refused}");
}

/// The program that deletes ends at every single one of its requests, once before the request and once after
/// it. The next round of another device finishes; nothing the drive names is touched.
#[test]
fn a_round_that_ends_at_any_request_is_finished_by_the_next_device() {
    /// Ends the thread's work without a message.
    struct End;
    let stage = Arc::new(Stage::new());
    let all = requests_of_a_round(&stage);
    for n in 0..all {
        let bucket = stage.bucket();
        let port = Meddled::over(&bucket, n, || std::panic::resume_unwind(Box::new(End)));
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stage.round(Arc::clone(&port), "desktop")
        }));
        assert!(ended.is_err(), "request {n}");
        stage.whole(&bucket, &format!("ended at {n}"));
        // The lease of the one that ended runs out.
        let mut repo = MetaRepo::open(bucket.clone(), stage.key.clone(), "laptop", "Laptop")
            .unwrap()
            .with_clock(|| T0 + 96 * DAY);
        bucket.set_server_clock(|| T0 + 96 * DAY);
        let report = reclaim(&mut repo, &options(), Ok(DeleteLicence::lab())).unwrap();
        assert_eq!(report.stopped, None, "{}", report.line());
        assert!(
            !stage.there(&bucket, 0) && !stage.there(&bucket, 1),
            "ended at {n}"
        );
        stage.whole(&bucket, &format!("ended at {n}, and gone on"));
    }
}

/// Two devices clean at the same time: a whole round of one inside every request of the other.
#[test]
fn two_devices_that_clean_at_once_leave_a_whole_drive() {
    let stage = Arc::new(Stage::new());
    for n in 0..requests_of_a_round(&stage) {
        let bucket = stage.bucket();
        let port = {
            let (stage, bucket) = (Arc::clone(&stage), bucket.clone());
            Meddled::over(&bucket.clone(), n, move || {
                stage.round(bucket, "laptop").unwrap();
            })
        };
        // One of the two may lose its lease or its list, and says so.
        let _ = stage.round(port, "desktop");
        stage.whole(&bucket, &format!("request {n}"));
        stage.round(bucket.clone(), "phone").unwrap();
        assert!(
            !stage.there(&bucket, 0) && !stage.there(&bucket, 1),
            "request {n}"
        );
    }
}

/// Somebody makes a link to a file at every single moment of the round. The file is of the drive as it is, so
/// the link always comes to be, and what it opens is there. (What a link opens and the drive no longer names is
/// in [`a_link_keeps_what_it_opens`].)
#[test]
fn a_link_made_at_any_moment_of_the_delete_opens() {
    let stage = Arc::new(Stage::new());
    for n in 0..requests_of_a_round(&stage) {
        let bucket = stage.bucket();
        let made = Arc::new(std::sync::Mutex::new(None));
        let port = {
            let (stage, bucket2, made) = (Arc::clone(&stage), bucket.clone(), Arc::clone(&made));
            Meddled::over(&bucket, n, move || {
                let mut phone = stage.device(bucket2.clone(), "phone");
                let back = stage.put_back(&mut phone).unwrap();
                let index: Arc<dyn NameIndex> = Arc::new(MetaIndex::new(phone));
                let drive = EncryptedDrive::new(bucket2, stage.key.clone(), index);
                let path = if back { "back.txt" } else { "a.txt" };
                let link = sharing::share(&drive, &[path], None, None, None).unwrap();
                if back {
                    // The file goes again at once; the link stays.
                    drive.delete(path).unwrap();
                }
                *made.lock().unwrap() = Some(link);
            })
        };
        stage.round(port, "desktop").unwrap();
        let link = made.lock().unwrap().take().unwrap();
        sharing::read_shared_entry(&bucket, &link.manifest.entries[0], &link.key)
            .unwrap_or_else(|e| panic!("request {n}: {e}"));
        stage.whole(&bucket, &format!("request {n}"));
    }
}

/// An older program changed the drive (its commit has no mark): the evidence says so and the gate holds, until
/// ninety days have passed.
#[test]
fn a_drive_an_older_program_changes_is_left_alone_for_ninety_days() {
    use crate::meta::{go, reclaim::reclaim_judged, Go, GoEvidence, Hold};

    let (lab, _) = Lab::with_an_old_version(80);
    let mut phone = lab.device("phone");
    phone.older_program = true;
    let blob = phone
        .file_at(&phone.head().unwrap(), "a.txt")
        .unwrap()
        .unwrap();
    phone
        .commit(&[put("copy.txt", blob)], "phone", &mut keep_both)
        .unwrap();
    let older = |day: u64| {
        lab.day(day);
        let mut seen = 0;
        reclaim_judged(
            &mut lab.device("desktop"),
            &options(),
            &mut |analysis, _| {
                seen = analysis.older_programs;
                Err(Hold::NotJudged)
            },
        )
        .unwrap();
        u32::try_from(seen).unwrap()
    };
    assert_eq!(older(81), 1);
    assert_eq!(older(170), 1);
    assert_eq!(
        older(172),
        0,
        "ninety days after the round that saw it first"
    );
    let held = go(
        ReclaimMode::Delete,
        &GoEvidence {
            restore_source: true,
            floor_known: true,
            byte_budget_ok: true,
            rederived_live_equal: Some(true),
            window_rederived: Some(true),
            clock_agrees: Some(true),
            older_programs: 1,
            ..GoEvidence::default()
        },
    );
    assert_eq!(held, Go::Shadow(Hold::OlderProgram { devices: 1 }));
}

/// A program of the time before the list reads a drive that was cleaned: everything the drive names is there,
/// and its own ways to read know nothing of the list.
#[test]
fn an_older_program_reads_a_drive_that_was_cleaned() {
    let (lab, old) = Lab::with_an_old_version(91);
    assert_eq!(lab.rounds(92..=92), 1);
    let mut reader = lab.device("old");
    reader.older_program = true;
    let index: Arc<dyn NameIndex> = Arc::new(MetaIndex::new(reader));
    let drive = EncryptedDrive::new(lab.bucket.clone(), lab.key.clone(), index);
    assert_eq!(drive.get("a.txt").unwrap(), b"version two");
    drive.put("b.txt", b"and writes").unwrap();
    assert_eq!(drive.get("b.txt").unwrap(), b"and writes");
    assert!(!lab.there(&old));
}
