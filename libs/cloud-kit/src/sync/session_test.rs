//! What the app does to a pairing beside a pass: a file opened while another one is freed.

use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Arc, Mutex},
};

use azul_storage::testing::TempDir;

use super::{AutoDownload, FileState, SyncSession, SyncSetup};
use crate::{
    error::CloudResult,
    store::{Conditional, RemoteObject, RemoteStore},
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
