//! What the app does to a pairing beside a pass: a file opened while another one is freed, a delete
//! that keeps its bytes in the trash.

use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, mpsc, Arc, Mutex},
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::{AutoDownload, FileState, SyncSession, SyncSetup};
use crate::{
    error::CloudResult,
    store::{Conditional, RemoteObject, RemoteStore},
    sync::{local::path_of, trash},
    tests::fake_s3::S3Bucket,
};

/// A drive that calls `during` once, in the middle of the first download asked of it after it was
/// set: what the user does while a file comes down.
struct Meanwhile {
    inner: Arc<S3Bucket>,
    during: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl RemoteStore for Meanwhile {
    fn get_unless(&self, key: &str, etag: Option<&str>) -> CloudResult<Conditional> {
        self.inner.get_unless(key, etag)
    }
    fn fetch(&self, key: &str, size: u64) -> CloudResult<Option<Vec<u8>>> {
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        self.inner.fetch(key, size)
    }
    fn put(&self, key: &str, data: &[u8]) -> CloudResult<String> {
        self.inner.put(key, data)
    }
    fn put_if(
        &self,
        key: &str,
        data: &[u8],
        if_match: Option<&str>,
    ) -> CloudResult<Option<String>> {
        self.inner.put_if(key, data, if_match)
    }
    fn head(&self, key: &str) -> CloudResult<Option<u64>> {
        self.inner.head(key)
    }
    fn delete(&self, key: &str) -> CloudResult<()> {
        self.inner.delete(key)
    }
    fn list(&self, prefix: &str) -> CloudResult<Vec<RemoteObject>> {
        self.inner.list(prefix)
    }
}

fn session(folder: &Path, state: &Path, name: &str, store: Arc<dyn RemoteStore>) -> SyncSession {
    let mut setup = SyncSetup::new("d_test", "Documents/", folder);
    setup.auto_download = AutoDownload::Nothing;
    SyncSession::plain(setup, state.to_path_buf(), name, store)
}

fn pass(session: &SyncSession) {
    session
        .pass(&AtomicBool::new(false), &mut |_| {})
        .expect("the pass runs");
}

fn drive_has(store: &S3Bucket, key: &str) -> bool {
    let index: serde_json::Value =
        serde_json::from_slice(&store.read("Documents/.azlin/index.json").unwrap()).unwrap();
    index["files"].get(key).is_some()
}

/// Opening a cloud-only file read the base, downloaded, and saved the base it had read. "Free up
/// space" of another file in between made that file a cloud-only one; the save made it "on this
/// device" again, its name was empty, and the next pass deleted it on the drive and on every device.
#[test]
fn a_file_freed_while_another_one_is_opened_stays_on_the_drive() {
    let store = Arc::new(S3Bucket::new());
    let other = TempDir::new("azcloud-open-free-other");
    let other_state = TempDir::new("azcloud-open-free-other-state");
    fs::write(other.path().join("film.bin"), b"the film").unwrap();
    pass(&session(
        other.path(),
        other_state.path(),
        "dev-b",
        store.clone(),
    ));

    let folder = TempDir::new("azcloud-open-free");
    let state = TempDir::new("azcloud-open-free-state");
    fs::write(folder.path().join("thesis.txt"), b"the only thesis").unwrap();
    for i in 0..5 {
        fs::write(folder.path().join(format!("n{i}.txt")), format!("note {i}")).unwrap();
    }
    let slow = Arc::new(Meanwhile {
        inner: store.clone(),
        during: Mutex::new(None),
    });
    let opening = session(folder.path(), state.path(), "dev-a", slow.clone());
    pass(&opening);
    assert_eq!(
        opening.states().state_of("film.bin"),
        Some(FileState::CloudOnly)
    );

    // The film is opened; while it comes down the user frees the thesis.
    let freeing = session(folder.path(), state.path(), "dev-a", store.clone());
    *slow.during.lock().unwrap() = Some(Box::new(move || {
        let freed = freeing.free_up(&[String::from("thesis.txt")]).unwrap();
        assert_eq!(freed.freed, vec![String::from("thesis.txt")], "{freed:?}");
    }));
    let film = opening.open("film.bin").unwrap();
    assert_eq!(fs::read(film).unwrap(), b"the film");
    assert!(!folder.path().join("thesis.txt").exists(), "it was freed");

    pass(&opening);
    assert!(
        drive_has(&store, "thesis.txt"),
        "\"Free up space\" keeps the file on the drive"
    );
    assert_eq!(
        opening.states().state_of("thesis.txt"),
        Some(FileState::CloudOnly)
    );
    let back = opening.open("thesis.txt").unwrap();
    assert_eq!(fs::read(back).unwrap(), b"the only thesis");
}

/// A file was opened while a pass ran that had met a newer version of it on the drive. The pass saved
/// "cloud only, the new version" beside the old version that had come down; the next pass took the old
/// one for an edit and sent it over the other device's.
#[test]
fn a_file_opened_during_a_pass_never_takes_a_newer_versions_place() {
    open_during_a_pass(false);
}

/// The same with a file that was here and was removed in the file manager: the sync record knows it as
/// one that is here, so an opened file is not told by "was in the cloud only".
#[test]
fn a_removed_file_opened_during_a_pass_never_takes_a_newer_versions_place() {
    open_during_a_pass(true);
}

fn open_during_a_pass(was_here: bool) {
    let store = Arc::new(S3Bucket::new());
    let other = TempDir::new("azcloud-open-newer-other");
    let other_state = TempDir::new("azcloud-open-newer-other-state");
    fs::write(other.path().join("film.bin"), b"version 1").unwrap();
    let dev_b = Arc::new(session(
        other.path(),
        other_state.path(),
        "dev-b",
        store.clone(),
    ));
    pass(&dev_b);

    let folder = TempDir::new("azcloud-open-newer");
    let state = TempDir::new("azcloud-open-newer-state");
    fs::write(folder.path().join("note.txt"), b"a note").unwrap();
    let slow = Arc::new(Meanwhile {
        inner: store.clone(),
        during: Mutex::new(None),
    });
    let opening = session(folder.path(), state.path(), "dev-a", slow.clone());
    pass(&opening);
    if was_here {
        let film = opening.open("film.bin").unwrap();
        pass(&opening);
        fs::remove_file(film).unwrap();
    }

    // Version 1 is on its way here. The other device saves version 2, and a pass begins on this one
    // that has looked at the folder before the film is in it, and goes on once the film is open.
    let (scanned, has_scanned) = mpsc::channel::<()>();
    let (opened, is_open) = mpsc::channel::<()>();
    let (scanned, is_open) = (Mutex::new(scanned), Mutex::new(Some(is_open)));
    let passing = session(folder.path(), state.path(), "dev-a", store.clone()).with_points(
        Arc::new(move |point: &str| {
            if point == "after-scan" {
                if let Some(is_open) = is_open.lock().unwrap().take() {
                    scanned.lock().unwrap().send(()).unwrap();
                    is_open.recv_timeout(Duration::from_secs(60)).unwrap();
                }
            }
        }),
    );
    let running = Arc::new(Mutex::new(None));
    let (film, thread) = (other.path().join("film.bin"), running.clone());
    *slow.during.lock().unwrap() = Some(Box::new(move || {
        fs::write(film, b"version 2, longer").unwrap();
        pass(&dev_b);
        *thread.lock().unwrap() = Some(std::thread::spawn(move || pass(&passing)));
        has_scanned.recv_timeout(Duration::from_secs(60)).unwrap();
    }));
    let film = opening.open("film.bin").unwrap();
    assert_eq!(fs::read(&film).unwrap(), b"version 1");
    opened.send(()).unwrap();
    let running = running.lock().unwrap().take().expect("a pass runs");
    running.join().unwrap();

    pass(&opening);
    let on_drive = || {
        let index = store.read("Documents/.azlin/index.json").unwrap();
        let index: serde_json::Value = serde_json::from_slice(&index).unwrap();
        index["files"]["film.bin"]["hash"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let hash = crate::sync::local::hash_bytes;
    assert_eq!(
        on_drive(),
        hash(b"version 2, longer"),
        "the other device's version stays"
    );
    assert_eq!(
        fs::read(&film).unwrap(),
        b"version 2, longer",
        "and comes here"
    );
}

/// A file was away when a pass looked and came back while it ran. A film was opened meanwhile, so the pass
/// looked into the sync record on disk again, and took the old entry of that file from it: the next pass
/// found it here, unchanged, and gone on the drive, and put it into the trash.
#[test]
fn a_file_that_comes_back_during_a_pass_stays() {
    let store = Arc::new(S3Bucket::new());
    let other = TempDir::new("azcloud-comes-back-other");
    let other_state = TempDir::new("azcloud-comes-back-other-state");
    fs::write(other.path().join("film.bin"), b"the film").unwrap();
    pass(&session(other.path(), other_state.path(), "dev-b", store.clone()));

    let folder = TempDir::new("azcloud-comes-back");
    let state = TempDir::new("azcloud-comes-back-state");
    for i in 0..5 {
        fs::write(folder.path().join(format!("n{i}.txt")), format!("note {i}")).unwrap();
    }
    let (doc, away) = (folder.path().join("doc.txt"), other_state.path().join("doc.txt"));
    fs::write(&doc, b"the only text").unwrap();
    let here = session(folder.path(), state.path(), "dev-a", store.clone());
    pass(&here);
    fs::rename(&doc, &away).unwrap();

    let opening = session(folder.path(), state.path(), "dev-a", store.clone());
    let (from, to) = (away.clone(), doc.clone());
    let meanwhile: Box<dyn FnOnce() + Send> = Box::new(move || {
        opening.open("film.bin").unwrap();
        fs::rename(from, to).unwrap();
    });
    let once = Mutex::new(Some(meanwhile));
    let passing = session(folder.path(), state.path(), "dev-a", store.clone()).with_points(
        Arc::new(move |point: &str| {
            if point == "after-scan" {
                if let Some(meanwhile) = once.lock().unwrap().take() {
                    meanwhile();
                }
            }
        }),
    );
    pass(&passing);
    pass(&here);
    pass(&here);
    assert_eq!(fs::read(&doc).unwrap(), b"the only text", "it is not in the trash");
    assert_eq!(fs::read(folder.path().join("film.bin")).unwrap(), b"the film");
}

/// "Delete from the drive" takes the whole selection when one file of it is in the cloud only. The
/// files on this device were unlinked: one no pass had sent yet, and an edit no pass had sent, were
/// gone for good. They go into the folder's trash, as every other delete of the sync does.
#[test]
fn a_delete_through_the_sync_keeps_this_devices_bytes_in_the_trash() {
    let store = Arc::new(S3Bucket::new());
    let folder = TempDir::new("azcloud-delete-trash");
    let state = TempDir::new("azcloud-delete-trash-state");
    let a = session(folder.path(), state.path(), "dev-a", store.clone());
    fs::create_dir_all(folder.path().join("docs")).unwrap();
    fs::write(folder.path().join("docs/plan.txt"), b"as synced").unwrap();
    fs::write(folder.path().join("keep.txt"), b"keep").unwrap();
    pass(&a);
    fs::write(folder.path().join("docs/plan.txt"), b"edited since").unwrap();
    fs::write(folder.path().join("draft.txt"), b"never sent").unwrap();

    let keys = [
        String::from("draft.txt"),
        String::from("docs/"),
        String::from("gone.txt"),
    ];
    a.delete(&keys).unwrap();
    assert!(!folder.path().join("draft.txt").exists());
    assert!(!folder.path().join("docs").exists(), "the folder goes too");
    let trashed: Vec<String> = trash::trashed(folder.path(), state.path())
        .into_iter()
        .map(|t| t.key)
        .collect();
    assert_eq!(trashed, vec!["docs/plan.txt", "draft.txt"]);

    pass(&a);
    assert!(!drive_has(&store, "docs/plan.txt"), "the drive's copy goes");
    trash::untrash(folder.path(), state.path(), "").unwrap();
    let read = |key: &str| fs::read(path_of(folder.path(), key)).unwrap();
    assert_eq!(read("draft.txt"), b"never sent");
    assert_eq!(read("docs/plan.txt"), b"edited since");
}

/// A rename that changes only the case of a name found the file itself under the new name on a disk
/// that ignores case, and said the name was taken.
#[test]
fn a_rename_that_changes_only_the_case_goes_through() {
    let store = Arc::new(S3Bucket::new());
    let folder = TempDir::new("azcloud-rename-case");
    let state = TempDir::new("azcloud-rename-case-state");
    let a = session(folder.path(), state.path(), "dev-a", store.clone());
    fs::write(folder.path().join("Readme.txt"), b"read me").unwrap();
    pass(&a);
    a.rename("Readme.txt", "README.txt").unwrap();
    pass(&a);
    assert!(drive_has(&store, "README.txt"));
    assert!(!drive_has(&store, "Readme.txt"));
    // Another file is still never replaced.
    fs::write(folder.path().join("other.txt"), b"other").unwrap();
    assert!(a.rename("README.txt", "other.txt").is_err());
    assert_eq!(fs::read(folder.path().join("other.txt")).unwrap(), b"other");
}

/// The states of a big folder are merged entry by entry and not as generic JSON. What comes out is what the
/// generic merge of the three makes, for every mix of who changed, added or removed what.
#[test]
fn the_merge_entry_by_entry_is_the_generic_merge() {
    use super::{merge_states, merge_values, state_key, FileRecord, SyncStates};

    let mut seed = 7_u64;
    let mut draw = move |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let mut change = |states: &mut SyncStates| {
        for _ in 0..draw(6) {
            let key = format!("k{}", draw(5));
            match draw(9) {
                0 => drop(states.files.remove(&key)),
                1 => {
                    let size = draw(3);
                    states.files.insert(key, FileRecord { size, ..FileRecord::default() });
                }
                2 => states.files.entry(key).or_default().last_used = i64::try_from(draw(3)).unwrap(),
                3 => states.files.entry(key).or_default().error = (draw(2) == 0).then(|| String::from("why")),
                4 => {
                    let why = format!("why {}", draw(2));
                    states.skipped.insert(key, why);
                }
                5 => drop(states.skipped.remove(&key)),
                6 => {
                    if !states.pinned.remove(&key) {
                        states.pinned.insert(key);
                    }
                }
                7 => {
                    if !states.freed.remove(&key) {
                        states.freed.insert(key);
                    }
                }
                _ => states.last_error = (draw(2) == 0).then(|| format!("error {}", draw(2))),
            }
        }
    };
    // An empty set is left out of the file, and the generic merge reads a missing one as no answer at all: it is
    // written out here (see the test below).
    let json = |states: &SyncStates| {
        let mut value = serde_json::to_value(states).unwrap();
        let fields = value.as_object_mut().unwrap();
        fields.entry("freed").or_insert_with(|| serde_json::json!([]));
        fields.entry("skipped").or_insert_with(|| serde_json::json!({}));
        value
    };
    for round in 0..3000 {
        let mut start = SyncStates::default();
        change(&mut start);
        let (mut mine, mut fresh) = (start.clone(), start.clone());
        change(&mut mine);
        change(&mut fresh);
        let generic: SyncStates =
            serde_json::from_value(merge_values(&json(&start), &json(&mine), &json(&fresh), state_key)).unwrap();
        let shown = format!("round {round}: {start:?}\nmine {mine:?}\nfresh {fresh:?}");
        merge_states(&start, &mine, &mut fresh).unwrap();
        assert_eq!(fresh, generic, "{shown}");
    }
}

/// The user opens the only file he had freed up while a pass runs, or frees his first one: both sets that are
/// empty on one side keep what the other side did. (The generic merge took the pass's set whole: the opened
/// file counted as freed again, and the choice made during the pass was gone.)
#[test]
fn a_set_that_is_empty_on_one_side_keeps_what_the_other_side_did() {
    use super::{merge_states, SyncStates};

    let freed = |keys: &[&str]| SyncStates {
        freed: keys.iter().map(|key| (*key).to_string()).collect(),
        ..SyncStates::default()
    };
    for (start, mine, fresh, want) in [
        (&["a"][..], &["a", "b"][..], &[][..], &["b"][..]),
        (&["a"], &[], &["a", "c"], &["c"]),
        (&[], &["b"], &["c"], &["b", "c"]),
    ] {
        let mut merged = freed(fresh);
        merge_states(&freed(start), &freed(mine), &mut merged).unwrap();
        assert_eq!(merged, freed(want), "{start:?}, the pass {mine:?}, the user {fresh:?}");
    }
}
