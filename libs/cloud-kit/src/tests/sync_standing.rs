//! What a folder's state says after real passes ([`crate::sync::standing`]): "up to date" only when every
//! file of it is on the drive in its newest version, else the reason, how many files, and their names.
//! Several of these said "up to date" before.

use std::{
    fs,
    sync::{atomic::AtomicBool, Arc},
};

use azul_storage::DriveError;

use super::{
    fake_s3::S3Bucket,
    sync_session::{big, limited, paired, pass_of, Paired},
};
use crate::{
    error::{CloudError, CloudResult},
    store::{Conditional, RemoteObject, RemoteStore},
    sync::{
        evict_file,
        local::{hash_bytes, BaseEntry, LocalIndex},
        problems::{Code, Problem, Severity},
        remote::{index_key, RemoteIndex},
        session::{AutoDownload, SyncSession, SyncStates, INDEX_FILE},
        standing::{Behind, Why},
        LocalRoot,
    },
};

const MB: u64 = 1024 * 1024;

/// A drive that refuses the writes of keys that `refuses` names.
struct Drive {
    store: Arc<S3Bucket>,
    refuses: Box<dyn Fn(&str) -> Option<DriveError> + Send + Sync>,
}

impl Drive {
    fn put_allowed(&self, key: &str) -> CloudResult<()> {
        (self.refuses)(key).map_or(Ok(()), |e| Err(CloudError::Drive(e)))
    }
}

impl RemoteStore for Drive {
    fn get_unless(&self, key: &str, etag: Option<&str>) -> CloudResult<Conditional> {
        RemoteStore::get_unless(&*self.store, key, etag)
    }

    fn fetch(&self, key: &str, size: u64) -> CloudResult<Option<Vec<u8>>> {
        RemoteStore::fetch(&*self.store, key, size)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> CloudResult<String> {
        self.put_allowed(key)?;
        RemoteStore::put(&*self.store, key, bytes)
    }

    fn put_if(&self, key: &str, bytes: &[u8], etag: Option<&str>) -> CloudResult<Option<String>> {
        self.put_allowed(key)?;
        RemoteStore::put_if(&*self.store, key, bytes, etag)
    }

    fn head(&self, key: &str) -> CloudResult<Option<u64>> {
        RemoteStore::head(&*self.store, key)
    }

    fn delete(&self, key: &str) -> CloudResult<()> {
        RemoteStore::delete(&*self.store, key)
    }

    fn list(&self, prefix: &str) -> CloudResult<Vec<RemoteObject>> {
        RemoteStore::list(&*self.store, prefix)
    }
}

/// The states of `p` after a pass on `drive`, whether it failed or not.
fn after(p: &Paired, name: &str, drive: Drive) -> SyncStates {
    let session = SyncSession::plain(p.session.setup().clone(), p.state.path().to_path_buf(), name, Arc::new(drive));
    let _ = session.pass(&AtomicBool::new(false), &mut |_| {});
    session.states()
}

fn refusing(store: &Arc<S3Bucket>, refuses: impl Fn(&str) -> Option<DriveError> + Send + Sync + 'static) -> Drive {
    Drive { store: store.clone(), refuses: Box::new(refuses) }
}

fn behind(states: &SyncStates) -> Behind {
    states.behind().expect("not up to date")
}

#[test]
fn a_folder_that_is_all_there_is_up_to_date() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-good", &store, |_| {});
    a.write("a.txt", b"a");
    // A note about a file that is there: a name Windows cannot hold.
    a.write("What now?.txt", b"b");
    assert_eq!(a.pass().0.behind(), None);
}

#[test]
fn a_note_about_a_file_does_not_hide_that_it_is_missing() {
    for name in ["plain.txt", "What now?.txt"] {
        let store = Arc::new(S3Bucket::new());
        let a = paired("standing-note", &store, |_| {});
        a.write(name, b"first");
        // An app writes it between the scan and the upload: what the scan saw is not sent.
        let path = a.folder.path().join(name);
        let remote: Arc<dyn RemoteStore> = store.clone();
        let setup = a.session.setup().clone();
        let session = SyncSession::plain(setup, a.state.path().to_path_buf(), "standing-note", remote)
            .with_points(Arc::new(move |point: &str| {
                if point == "before-upload" {
                    fs::write(&path, "changed while it was sent").unwrap();
                }
            }));
        let found = behind(&pass_of(&session).states);
        assert_eq!((found.why, found.count), (Why::Waiting, 1), "{name}: {found:?}");
    }
}

#[cfg(unix)]
#[test]
fn one_link_does_not_hide_the_files_that_wait() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-link", &store, |_| {});
    std::os::unix::fs::symlink("/usr/bin/env", a.folder.path().join("python3")).unwrap();
    for i in 0..5 {
        a.write(&format!("film-{i}.mov"), &big(i));
    }
    let found = behind(&pass_of(&limited(&a, "standing-link", &store, MB)).states);
    assert_eq!((found.why, found.count, found.others), (Why::Waiting, 5, 1), "{found:?}");
    assert_eq!(found.names, ["film-0.mov", "film-1.mov", "film-2.mov"]);
}

#[test]
fn a_drive_that_takes_no_writes_and_a_full_one_name_the_files_that_wait() {
    let full = || DriveError::Service(Box::new(azul_storage::ServiceError {
        status: 507,
        code: String::from("QuotaExceeded"),
        ..azul_storage::ServiceError::default()
    }));
    let denied = || DriveError::Denied { message: String::from("this drive takes no writes") };
    // The index alone is refused (a drive that is full to the last byte), or everything.
    let index_only = |key: &str| key.ends_with("index.json");
    for (what, why, refusal, only_index) in [
        ("full", Why::DriveFull, full as fn() -> DriveError, false),
        ("full for the index", Why::DriveFull, full, true),
        ("denied", Why::ReadOnly, denied, false),
    ] {
        let store = Arc::new(S3Bucket::new());
        let a = paired("standing-refused", &store, |_| {});
        a.write("first.txt", b"first");
        a.pass();
        for i in 0..5 {
            a.write(&format!("thesis-{i}.txt"), format!("text {i}").as_bytes());
        }
        let drive = refusing(&store, move |key| (!only_index || index_only(key)).then(refusal));
        let found = behind(&after(&a, "standing-refused", drive));
        assert_eq!(found.why, why, "{what}: {found:?}");
        assert_eq!(found.count + found.others, 5, "{what}: {found:?}");
        // And up to date again once it takes them.
        assert_eq!(a.pass().0.behind(), None, "{what}");
    }
}

#[test]
fn a_damaged_copy_on_the_drive_stays_said_until_it_is_replaced() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-damaged", &store, |_| {});
    a.write("only.txt", b"the only copy");
    a.write("other.txt", b"other");
    a.pass();
    let blob = store.keys().into_iter().find(|key| {
        key.contains("/blobs/") && store.read(key).is_some_and(|bytes| bytes == b"the only copy")
    });
    store.write(&blob.expect("the blob"), b"rotten bytes!".to_vec());
    let freed = a.session.free_up(&[String::from("only.txt")]).unwrap();
    assert!(freed.freed.is_empty(), "{freed:?}");
    let said = |states: &SyncStates| (behind(states).why, behind(states).names);
    let damaged = (Why::Damaged, vec![String::from("only.txt")]);
    assert_eq!(said(&a.session.states()), damaged);
    // A pass reads no copy back: it cannot say that this one is whole.
    a.write("other.txt", b"other, changed");
    assert_eq!(said(&a.pass().0), damaged);
    // The read-back sends it again from the good copy here.
    let report = a.session.verify().unwrap();
    assert_eq!(report.healed, ["only.txt"]);
    assert_eq!(a.session.states().behind(), None);
    assert_eq!(a.pass().0.behind(), None);
}

#[test]
fn an_ignore_file_of_everything_is_never_up_to_date() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-ignore-all", &store, |_| {});
    a.write(".azcloudignore", b"*\n");
    a.write("a.txt", b"a");
    a.write("b.txt", b"b");
    let found = behind(&a.pass().0);
    assert_eq!((found.why, found.count), (Why::Ignored, 0), "{found:?}");
}

/// An ignore file that cannot be read was taken for none, and the files it leaves out went to the drive.
#[test]
fn an_ignore_file_that_cannot_be_read_sends_nothing_that_was_left_out() {
    let store = Arc::new(S3Bucket::new());
    let (a, b) = (paired("standing-unread", &store, |_| {}), paired("standing-reads", &store, |_| {}));
    a.write("open.txt", b"open");
    a.write("plan.txt", b"plan");
    a.write("private/shared.txt", b"once shared");
    a.pass();
    a.write(".azcloudignore", b"private/\n");
    a.pass();
    a.write("private/diary.txt", b"private");
    a.write("private/shared.txt", b"private by now");
    a.pass();

    // The same line and one more, as an old editor saves it: Latin-1.
    a.write(".azcloudignore", b"private/\nB\xFCcher/\n");
    a.write("open.txt", b"open, edited");
    a.write("new.txt", b"new");
    fs::rename(a.folder.path().join("plan.txt"), a.folder.path().join("plan 2.txt")).unwrap();
    let found = behind(&a.pass().0);
    assert_eq!((found.why, found.names), (Why::Unreadable, vec![String::from(".azcloudignore")]));

    b.pass();
    let there = |key: &str| fs::read(b.folder.path().join(key)).ok();
    assert_eq!(there("private/diary.txt"), None, "it was never sent");
    let shared = there("private/shared.txt");
    assert_eq!(shared.as_deref(), Some(b"once shared".as_slice()), "as it was before it was left out");
    assert_eq!(there(".azcloudignore").as_deref(), Some(b"private/\n".as_slice()), "the bad one stays here");
    assert_eq!(there("open.txt").as_deref(), Some(b"open, edited".as_slice()), "a synced file goes on");
    assert_eq!(there("new.txt"), None, "it waits");
    assert_eq!(there("plan.txt").as_deref(), Some(b"plan".as_slice()), "its new name waits, so the old one stays");

    // Repaired: what waited goes, and what is left out stays.
    a.write(".azcloudignore", "private/\nB\u{fc}cher/\n".as_bytes());
    a.pass();
    assert_eq!(a.pass().0.behind(), None);
    b.pass();
    assert_eq!(there("new.txt").as_deref(), Some(b"new".as_slice()));
    assert_eq!(there("plan 2.txt").as_deref(), Some(b"plan".as_slice()));
    assert_eq!(there("plan.txt"), None);
    assert_eq!(there("private/diary.txt"), None);
}

/// The ignore file comes from the drive too. A computer whose folder held files already sent what it leaves out in the first pass, and one that
/// downloads nothing by itself sent it in every pass.
#[test]
fn a_computer_that_is_added_sends_nothing_that_the_drives_ignore_file_leaves_out() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-rules", &store, |_| {});
    a.write("old.txt", b"old");
    a.write(".azcloudignore", b"private/\n");
    a.pass();
    fs::remove_file(a.folder.path().join("old.txt")).unwrap();
    a.pass();
    let there = || RemoteIndex::parse(&store.read(&index_key("Documents/")).expect("an index")).unwrap().files;
    for (name, download) in [("standing-all", AutoDownload::Everything), ("standing-none", AutoDownload::Nothing)] {
        let b = paired(name, &store, |setup| setup.auto_download = download);
        let new = format!("{name}.txt");
        b.write("private/diary.txt", b"private");
        b.write("old.txt", b"old");
        b.write(&new, name.as_bytes());
        for _ in 0..2 {
            b.pass();
            assert!(b.folder.path().join(".azcloudignore").exists(), "{name}: it always comes");
            assert!(!there().contains_key("private/diary.txt"), "{name}");
            assert!(!there().contains_key("old.txt"), "{name}: deleted on the drive before");
        }
        assert!(there().contains_key(&new), "{name}: it waited for one pass");
    }
}

/// A person wrote `!.git` for the backup of their own folder. The line has no effect any more, and the backup said that it was whole.
#[test]
fn a_backup_says_that_a_line_for_a_repository_has_no_effect() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-vain", &store, |setup| setup.backup = true);
    a.write("shop/a.txt", b"a");
    a.write("shop/.git/config", b"[core]");
    a.pass();
    assert_eq!(a.pass().0.behind(), None, "without the line nobody expects it there");
    a.write(".azcloudignore", b"!.git\n");
    for pass in 0..2 {
        let found = behind(&a.pass().0);
        assert_eq!((found.why, found.names), (Why::Ignored, vec![String::from(".azcloudignore")]), "pass {pass}");
    }
    let of_the_file = |p: &Problem| p.code == Code::IgnoreChange && p.key == ".azcloudignore";
    let row = a.session.problems().problems.into_iter().find(of_the_file).expect("a row for the ignore file");
    assert!(row.detail.contains("shop/.git") && row.detail.contains("no effect"), "{}", row.detail);
    a.write(".azcloudignore", b"*.bak\n");
    a.pass();
    assert_eq!(a.pass().0.behind(), None, "the person took the line out");
}

/// The `.git` of a project came to the drive through a line of another member, before such a line lost its effect. The file here goes on, the one on the
/// drive stays as it was, and nobody heard of it.
#[test]
fn a_repository_that_is_on_the_drive_and_syncs_no_longer_is_told() {
    let store = Arc::new(S3Bucket::new());
    let (a, b) = (paired("standing-line", &store, |_| {}), paired("standing-had", &store, |_| {}));
    a.write(".azcloudignore", b"!.git\n");
    a.pass();
    b.pass();
    b.write("shop/.git/config", b"[core]");
    let index_path = b.state.path().join(INDEX_FILE);
    let load = || LocalIndex::load(&index_path).unwrap().expect("a base");
    // No pass sends such a file any more, so what an earlier version knew of it is written by hand.
    let st = azul_storage::beneath::stat_path(&b.folder.path().join("shop/.git/config")).unwrap();
    let any = load().files[".azcloudignore"].clone();
    let synced = BaseEntry { size: st.size, mtime_ns: st.mtime_ns, ctime_ns: st.ctime_ns, ino: st.ino, dev: st.dev, ..any };
    let pass = || {
        let mut index = load();
        index.files.insert(String::from("shop/.git/config"), synced.clone());
        index.save(&index_path).unwrap();
        let (states, _) = b.pass();
        let of_the_file = |p: &Problem| p.code == Code::IgnoreChange && p.key == ".azcloudignore";
        (states, b.session.problems().problems.into_iter().find(of_the_file).expect("a row for the ignore file"))
    };
    let (states, row) = pass();
    assert!(row.detail.contains("1 files that came to the drive") && row.detail.contains("shop/.git/config"), "{}", row.detail);
    assert_eq!((row.severity, states.behind()), (Severity::Warning, None), "the drive has it as it is here");
    b.write("shop/.git/config", b"[core]\n\tbare = false\n");
    let (states, row) = pass();
    assert_eq!((row.severity, behind(&states).why), (Severity::Error, Why::Ignored), "edited since: {}", row.detail);
}

/// A member wrote a line into the ignore file of a shared drive. The new files of everybody else stayed on their computers, and they took them for sent.
#[test]
fn a_person_hears_which_files_the_ignore_file_of_another_one_keeps_here() {
    let store = Arc::new(S3Bucket::new());
    let (a, b) = (paired("standing-writes", &store, |_| {}), paired("standing-hears", &store, |_| {}));
    a.write(".azcloudignore", b"plans/\n*.txt\n");
    a.write("a.txt", b"a");
    a.pass();
    b.write("plans/new.md", b"new");
    b.write("b.txt", b"b");
    // The first pass brings the ignore file.
    b.pass();
    let (states, _) = b.pass();
    let told = |device: &Paired| {
        let of_the_file = |p: &Problem| p.code == Code::IgnoreChange && p.key == ".azcloudignore";
        device.session.problems().problems.into_iter().find(of_the_file)
    };
    let row = told(&b).expect("a row for the ignore file");
    assert!(row.detail.contains("leaves out 2 files and folders") && row.detail.contains("b.txt") && row.detail.contains("plans"), "{}", row.detail);
    assert_eq!((row.severity, states.behind()), (Severity::Warning, None), "it is no fault of the folder");
    a.write("mine.txt", b"mine");
    a.pass();
    assert_eq!(told(&a), None, "who wrote the file knows what it leaves out");
}

/// Two people change the ignore file at the same time, and the question which one counts waits. The first pass forgot that a file had been left
/// out, and the second one sent the private edit of it to the shared drive.
#[test]
fn what_was_left_out_stays_here_while_two_versions_of_the_ignore_file_wait_for_an_answer() {
    let store = Arc::new(S3Bucket::new());
    let (a, b) = (paired("standing-theirs", &store, |_| {}), paired("standing-mine", &store, |_| {}));
    a.write("private/shared.txt", b"once shared");
    a.pass();
    b.pass();
    a.write(".azcloudignore", b"private/\n");
    a.pass();
    // The first pass brings the ignore file, and the second one leaves out what it names.
    b.pass();
    b.pass();
    b.write("private/shared.txt", b"private by now");
    b.pass();

    a.write(".azcloudignore", b"/private/\n");
    a.pass();
    b.write(".azcloudignore", b"notes/\n");
    let there = || RemoteIndex::parse(&store.read(&index_key("Documents/")).expect("an index")).unwrap().files;
    for pass in 1..=3 {
        b.pass();
        assert_eq!(fs::read(b.folder.path().join(".azcloudignore")).unwrap(), b"notes/\n", "pass {pass}: the question waits");
        assert_eq!(there()["private/shared.txt"].hash, hash_bytes(b"once shared"), "pass {pass}: the edit stays here");
    }
}

#[test]
fn the_ignore_file_is_not_freed_and_comes_back_when_an_older_version_did_so() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-free", &store, |setup| setup.auto_download = AutoDownload::Nothing);
    a.write(".azcloudignore", b"private/\n");
    a.write("open.txt", b"open");
    a.pass();
    let ignore = a.folder.path().join(".azcloudignore");
    let freed = a.session.free_up(&[String::from(".azcloudignore"), String::from("open.txt")]).unwrap();
    assert_eq!(freed.freed, ["open.txt"]);
    assert!(ignore.exists());

    evict_file(&LocalRoot::folder(a.folder.path()), &a.state.path().join(INDEX_FILE), ".azcloudignore").unwrap();
    assert!(!ignore.exists());
    a.write("private/diary.txt", b"private");
    a.pass();
    assert!(ignore.exists());
    a.pass();
    let index = RemoteIndex::parse(&store.read(&index_key("Documents/")).expect("an index")).unwrap();
    assert!(index.files.contains_key(".azcloudignore") && !index.files.contains_key("private/diary.txt"));
}

#[test]
fn a_file_the_user_left_out_himself_is_no_worry_and_one_somebody_else_left_out_is_when_it_changes() {
    let store = Arc::new(S3Bucket::new());
    let (a, b) = (paired("standing-own", &store, |_| {}), paired("standing-other", &store, |_| {}));
    for key in ["notes/a.txt", "notes/b.txt", "keep.txt"] {
        a.write(key, b"first");
    }
    a.pass();
    b.pass();
    a.write(".azcloudignore", b"notes/\n");
    a.pass();
    a.write("notes/a.txt", b"edited where it was left out");
    assert_eq!(a.pass().0.behind(), None, "his own choice");
    assert_eq!(b.pass().0.behind(), None, "as they were: both are on the drive");
    b.write("notes/a.txt", b"edited on the other computer");
    let found = behind(&b.pass().0);
    assert_eq!((found.why, found.count), (Why::Ignored, 1), "{found:?}");
    assert_eq!(found.names, ["notes/a.txt"]);
    fs::remove_file(b.folder.path().join("notes/a.txt")).unwrap();
    assert_eq!(b.pass().0.behind(), None, "gone here: nothing waits");
}

#[test]
fn a_pass_that_was_cut_is_told_at_the_next_start_and_a_panic_at_once() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-cut", &store, |_| {});
    a.write("a.txt", b"a");
    a.pass();
    a.write("b.txt", b"b");
    let root = a.folder.path().to_path_buf();
    let remote: Arc<dyn RemoteStore> = store.clone();
    let setup = a.session.setup().clone();
    let cut = SyncSession::plain(setup, a.state.path().to_path_buf(), "standing-cut", remote)
        .with_points(Arc::new(move |name: &str| crate::sync::faults::point(&root, name)));
    crate::sync::faults::arm_crash(a.folder.path(), "after-commit");
    let pass = std::panic::AssertUnwindSafe(|| cut.pass(&AtomicBool::new(false), &mut |_| {}).map(|_| ()));
    assert!(std::panic::catch_unwind(pass).is_err(), "the pass is cut");
    crate::sync::faults::clear(a.folder.path());
    let left = SyncStates::as_left(a.state.path());
    assert_eq!(behind(&left).why, Why::Unfinished);
    assert_eq!(behind(&a.session.interrupted()).why, Why::Unfinished);
    assert_eq!(behind(&a.session.states()).why, Why::Unfinished, "kept, so that no later look forgets it");
    assert_eq!(a.pass().0.behind(), None);
    assert_eq!(SyncStates::as_left(a.state.path()).behind(), None);
}

#[test]
fn a_moved_file_is_not_counted_as_sent() {
    let store = Arc::new(S3Bucket::new());
    let a = paired("standing-moved", &store, |_| {});
    a.write("inbox/film.bin", b"the film");
    a.write("inbox/keep.txt", b"keep");
    a.pass();
    fs::create_dir_all(a.folder.path().join("archive")).unwrap();
    fs::rename(a.folder.path().join("inbox/film.bin"), a.folder.path().join("archive/film.bin")).unwrap();
    a.write("new.txt", b"new");
    let report = pass_of(&a.session).report.expect("a report");
    assert_eq!((report.files_up, report.files_moved), (1, 1), "{}", report.summary());
    let index = RemoteIndex::parse(&store.read(&index_key("Documents/")).expect("an index")).unwrap();
    assert!(index.files.contains_key("archive/film.bin") && !index.files.contains_key("inbox/film.bin"));
}
