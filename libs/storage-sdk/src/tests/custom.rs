//! The custom drive: a host program keeps the files and answers the SDK's requests through one
//! callback. The host here is written in Rust over a map, with the same `extern "C"` function a
//! host in another language reaches through its invoker. No network.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    thread,
    time::Duration,
};

use azul_core::{json::OptionI64, refany::RefAny};
use azul_css::{
    corety::{OptionString, OptionU64},
    AzString,
};
use azul_storage::{testing::TempDir, ByteRange, Drive, DriveError, ListRequest};

use crate::{
    custom::CallbackDrive, Seams, StorageDrive, StorageDriveCallback, StorageDriveReply, StorageDriveRequest,
    StorageListPage, StorageObjectInfo, StorageSpace, SyncError, SyncErrorKind, SyncMode,
};

fn az(text: &str) -> AzString {
    AzString::from(text.to_string())
}

fn seams(root: &Path, device: &str) -> Seams {
    Seams::new(root.join(format!("state-{device}")))
        .with_device(device)
        .with_poll(Duration::from_millis(40))
}

fn kind<T: std::fmt::Debug>(result: Result<T, SyncError>) -> SyncErrorKind {
    result.unwrap_err().kind
}

// ---- the host --------------------------------------------------------------------------------

/// How the host answers the optional requests and what it says when it is not to be trusted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Only the six required requests. The optional ones are `Unsupported`.
    Required,
    /// Every request.
    Native,
    /// A host that answers wrongly: a name that is not one, a reply of the wrong kind, too much.
    Hostile,
}

struct Host {
    mode: Mode,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    asked: Mutex<Vec<&'static str>>,
    delay: Duration,
    in_flight: AtomicUsize,
    most_in_flight: AtomicUsize,
}

impl Host {
    fn new(mode: Mode) -> Host {
        Host {
            mode,
            files: Mutex::new(BTreeMap::new()),
            asked: Mutex::new(Vec::new()),
            delay: Duration::ZERO,
            in_flight: AtomicUsize::new(0),
            most_in_flight: AtomicUsize::new(0),
        }
    }

    fn slow(mut self, delay: Duration) -> Host {
        self.delay = delay;
        self
    }

    fn keys(&self) -> Vec<String> {
        self.files.lock().unwrap().keys().cloned().collect()
    }

    fn count(&self, request: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|name| **name == request).count()
    }

    fn log(&self, request: &'static str) {
        self.asked.lock().unwrap().push(request);
    }
}

/// The tag of a file's bytes: the same bytes have the same tag, other bytes another.
fn tag_of(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn info(path: &str, bytes: &[u8]) -> StorageObjectInfo {
    StorageObjectInfo {
        path: az(path),
        size: bytes.len() as u64,
        modified: OptionI64::None,
        etag: OptionString::Some(az(&tag_of(bytes))),
        is_folder: false,
    }
}

/// What a host says to a name it does not serve: for the tests of the error kinds.
fn refusal(path: &str) -> Option<StorageDriveReply> {
    if path.contains("denied") {
        Some(failed(SyncErrorKind::Denied, "this one is not for you"))
    } else if path.contains("flaky") {
        Some(failed(SyncErrorKind::Transport, "the line dropped"))
    } else {
        None
    }
}

fn failed(kind: SyncErrorKind, message: &str) -> StorageDriveReply {
    StorageDriveReply::Failed(SyncError::new(kind, message))
}

/// One page of names under `prefix`, with or without folders.
fn listed(files: &BTreeMap<String, Vec<u8>>, prefix: &str, folders_too: bool) -> StorageDriveReply {
    let mut folders = BTreeSet::new();
    let mut objects = Vec::new();
    for (key, bytes) in files.iter().filter(|(key, _)| key.starts_with(prefix)) {
        let rest = &key[prefix.len()..];
        match rest.find('/').filter(|_| folders_too) {
            Some(end) => {
                folders.insert(format!("{prefix}{}", &rest[..=end]));
            }
            None => objects.push(info(key, bytes)),
        }
    }
    StorageDriveReply::Listed(StorageListPage {
        folders: folders.iter().map(|f| az(f)).collect::<Vec<_>>().into(),
        objects: objects.into(),
        next: OptionString::None,
    })
}

impl Host {
    fn answer(&self, request: StorageDriveRequest) -> StorageDriveReply {
        let native = self.mode == Mode::Native;
        let hostile = self.mode == Mode::Hostile;
        let mut files = self.files.lock().unwrap();
        match request {
            StorageDriveRequest::List(list) => {
                self.log("List");
                if hostile {
                    return StorageDriveReply::Listed(StorageListPage {
                        folders: Vec::<AzString>::new().into(),
                        objects: vec![info("../escape", b"x")].into(),
                        next: OptionString::None,
                    });
                }
                let folders_too = matches!(list.delimiter, OptionString::Some(_));
                listed(&files, list.prefix.as_str(), folders_too)
            }
            StorageDriveRequest::Get(path) => {
                self.log("Get");
                if hostile {
                    return StorageDriveReply::Stored;
                }
                if let Some(refused) = refusal(path.as_str()) {
                    return refused;
                }
                match files.get(path.as_str()) {
                    Some(bytes) => StorageDriveReply::Bytes(bytes.clone().into()),
                    None => failed(SyncErrorKind::NotFound, "no such file"),
                }
            }
            StorageDriveRequest::GetRange(range) => {
                self.log("GetRange");
                let Some(bytes) = files.get(range.path.as_str()) else {
                    return failed(SyncErrorKind::NotFound, "no such file");
                };
                if hostile {
                    return StorageDriveReply::Bytes(bytes.clone().into());
                }
                if let Some(refused) = refusal(range.path.as_str()) {
                    return refused;
                }
                let start = usize::try_from(range.start).unwrap();
                if start > bytes.len() {
                    return failed(SyncErrorKind::InvalidRange, "past the end");
                }
                let end = match range.end {
                    OptionU64::Some(last) => (usize::try_from(last).unwrap() + 1).min(bytes.len()),
                    OptionU64::None => bytes.len(),
                };
                StorageDriveReply::Bytes(bytes[start..end.max(start)].to_vec().into())
            }
            StorageDriveRequest::Put(put) => {
                self.log("Put");
                files.insert(put.path.as_str().to_string(), put.data.as_ref().to_vec());
                StorageDriveReply::Stored
            }
            StorageDriveRequest::Delete(path) => {
                self.log("Delete");
                files.remove(path.as_str());
                StorageDriveReply::Stored
            }
            StorageDriveRequest::Head(path) => {
                self.log("Head");
                match files.get(path.as_str()) {
                    Some(bytes) => StorageDriveReply::Info(info(path.as_str(), bytes)),
                    None => failed(SyncErrorKind::NotFound, "no such file"),
                }
            }
            StorageDriveRequest::PutFile(put) => {
                self.log("PutFile");
                if !native {
                    return StorageDriveReply::Unsupported;
                }
                let bytes = fs::read(put.local_path.as_str()).unwrap();
                let reply = StorageDriveReply::Info(info(put.path.as_str(), &bytes));
                files.insert(put.path.as_str().to_string(), bytes);
                reply
            }
            StorageDriveRequest::PutIf(put) => {
                self.log("PutIf");
                if !native {
                    return StorageDriveReply::Unsupported;
                }
                let key = put.path.as_str();
                let now = files.get(key).map(|bytes| tag_of(bytes));
                let holds = match (&put.if_match, put.create_only) {
                    (_, true) => now.is_none(),
                    (OptionString::Some(tag), false) => now.as_deref() == Some(tag.as_str()),
                    (OptionString::None, false) => true,
                };
                if !holds {
                    return failed(SyncErrorKind::Conflict, "the file is not as it was");
                }
                let bytes = put.data.as_ref().to_vec();
                let reply = StorageDriveReply::Info(info(key, &bytes));
                files.insert(key.to_string(), bytes);
                reply
            }
            StorageDriveRequest::Copy(copy) => {
                self.log("Copy");
                if !native {
                    return StorageDriveReply::Unsupported;
                }
                match files.get(copy.from.as_str()).cloned() {
                    Some(bytes) => {
                        files.insert(copy.to.as_str().to_string(), bytes);
                        StorageDriveReply::Stored
                    }
                    None => failed(SyncErrorKind::NotFound, "no such file"),
                }
            }
            StorageDriveRequest::Rename(rename) => {
                self.log("Rename");
                if !native {
                    return StorageDriveReply::Unsupported;
                }
                let (from, to) = (rename.from.as_str(), rename.to.as_str());
                let moved: Vec<String> = if from.ends_with('/') {
                    files.keys().filter(|k| k.starts_with(from)).cloned().collect()
                } else {
                    files.keys().filter(|k| *k == from).cloned().collect()
                };
                for key in moved {
                    let bytes = files.remove(&key).unwrap();
                    files.insert(format!("{to}{}", &key[from.len()..]), bytes);
                }
                StorageDriveReply::Stored
            }
            StorageDriveRequest::CreateFolder(path) => {
                self.log("CreateFolder");
                if !native {
                    return StorageDriveReply::Unsupported;
                }
                files.insert(path.as_str().to_string(), Vec::new());
                StorageDriveReply::Stored
            }
            StorageDriveRequest::DeleteFolder(path) => {
                self.log("DeleteFolder");
                if !native {
                    return StorageDriveReply::Unsupported;
                }
                files.retain(|key, _| !key.starts_with(path.as_str()));
                StorageDriveReply::Stored
            }
        }
    }
}

/// The callback a host in another language reaches through its invoker.
extern "C" fn host(mut data: RefAny, request: StorageDriveRequest) -> StorageDriveReply {
    let Some(host) = data.downcast_ref::<Host>() else {
        return failed(SyncErrorKind::Other, "the callback was given no host data");
    };
    let now = host.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
    host.most_in_flight.fetch_max(now, Ordering::SeqCst);
    if !host.delay.is_zero() {
        thread::sleep(host.delay);
    }
    let reply = host.answer(request);
    host.in_flight.fetch_sub(1, Ordering::SeqCst);
    reply
}

fn drive_over(data: &RefAny, root: &Path, device: &str, serial: bool) -> StorageDrive {
    StorageDrive::custom_with(seams(root, device), data.clone(), StorageDriveCallback::create(host), serial)
}

fn space_over(data: &RefAny, root: &Path) -> StorageSpace {
    drive_over(data, root, "laptop", true).space(az("docs")).unwrap()
}

/// Looks into the host's state.
fn peek<T>(data: &RefAny, look: impl FnOnce(&Host) -> T) -> T {
    let mut data = data.clone();
    let host = data.downcast_ref::<Host>().unwrap();
    look(&host)
}

// ---- the tests -------------------------------------------------------------------------------

#[test]
fn a_space_on_a_custom_drive_does_what_a_folder_does() {
    let root = TempDir::new("sdk-custom");
    let data = RefAny::new(Host::new(Mode::Required));
    let space = space_over(&data, root.path());

    let put = space.put(az("notes/a.txt"), b"hello world".to_vec().into()).unwrap();
    assert_eq!(put.size, 11);
    assert_eq!(peek(&data, Host::keys), ["docs/notes/a.txt"], "the host keeps the file under the space");
    assert_eq!(space.get(az("notes/a.txt")).unwrap().data.as_ref(), b"hello world");
    assert_eq!(space.head(az("notes/a.txt")).unwrap().size, 11);
    assert_eq!(space.read_range(az("notes/a.txt"), 6, 5).unwrap().data.as_ref(), b"world");

    space.put(az("notes/b.txt"), b"b".to_vec().into()).unwrap();
    space.put(az("c.txt"), b"c".to_vec().into()).unwrap();
    let all: Vec<String> =
        space.list(az("")).unwrap().as_ref().iter().map(|e| e.path.as_str().to_string()).collect();
    assert_eq!(all, ["c.txt", "notes/a.txt", "notes/b.txt"]);
    let page = space.list_page(az(""), OptionString::None, 0).unwrap();
    assert_eq!(page.objects.as_ref().len(), 1, "a page is one level");
    assert_eq!(page.folders.as_ref()[0].as_str(), "notes/");

    space.delete_file(az("c.txt")).unwrap();
    assert_eq!(kind(space.get(az("c.txt"))), SyncErrorKind::NotFound, "the host's NotFound keeps its kind");
}

#[test]
fn the_kind_of_an_error_the_host_answers_reaches_the_caller() {
    let root = TempDir::new("sdk-custom-errors");
    let data = RefAny::new(Host::new(Mode::Required));
    let space = space_over(&data, root.path());
    for name in ["denied.txt", "flaky.txt"] {
        space.put(az(name), b"x".to_vec().into()).unwrap();
    }
    assert_eq!(kind(space.get(az("denied.txt"))), SyncErrorKind::Denied);
    let error = space.get(az("flaky.txt")).unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::Transport);
    assert!(error.is_transient(), "a transport error may pass: the retry layer reads it so");
    assert_eq!(kind(space.read_range(az("missing"), 0, 1)), SyncErrorKind::NotFound);
}

#[test]
fn a_request_the_host_leaves_to_the_engine_is_done_with_the_six_it_has() {
    let root = TempDir::new("sdk-custom-fallback");
    let data = RefAny::new(Host::new(Mode::Required));
    let space = space_over(&data, root.path());
    space.put(az("a.txt"), b"alpha".to_vec().into()).unwrap();

    space.copy(az("a.txt"), az("b.txt")).unwrap();
    assert_eq!(space.get(az("b.txt")).unwrap().data.as_ref(), b"alpha");
    assert_eq!(peek(&data, |h| h.count("Copy")), 1, "the host was asked first");

    space.rename(az("b.txt"), az("c.txt")).unwrap();
    assert_eq!(peek(&data, Host::keys), ["docs/a.txt", "docs/c.txt"], "a move is a copy and a delete");

    space.create_folder(az("sub/")).unwrap();
    space.put(az("sub/x.txt"), b"x".to_vec().into()).unwrap();
    assert!(peek(&data, Host::keys).contains(&"docs/sub/".to_string()), "a folder is an empty marker file");
    let removed = space.delete_folder(az("sub/")).unwrap();
    assert!(removed.removed >= 1, "the file of the folder was removed");
    let keys = peek(&data, Host::keys);
    assert!(!keys.contains(&"docs/sub/x.txt".to_string()), "the file of the folder is gone: {keys:?}");
    assert!(keys.contains(&"docs/a.txt".to_string()) && keys.contains(&"docs/c.txt".to_string()));

    let local = root.path().join("upload.bin");
    fs::write(&local, vec![9u8; 5000]).unwrap();
    space.put_file(az(local.to_str().unwrap()), az("up.bin")).unwrap();
    assert_eq!(peek(&data, |h| h.count("PutFile")), 1);
    assert_eq!(space.get(az("up.bin")).unwrap().size, 5000, "the file was read and put at once");
}

#[test]
fn a_request_the_host_answers_is_not_done_again_by_the_engine() {
    let root = TempDir::new("sdk-custom-native");
    let data = RefAny::new(Host::new(Mode::Native));
    let space = space_over(&data, root.path());
    space.put(az("a.txt"), b"alpha".to_vec().into()).unwrap();
    let gets = peek(&data, |h| h.count("Get"));
    let puts = peek(&data, |h| h.count("Put"));

    space.copy(az("a.txt"), az("b.txt")).unwrap();
    space.rename(az("b.txt"), az("c.txt")).unwrap();
    space.create_folder(az("sub/")).unwrap();
    assert_eq!(peek(&data, |h| (h.count("Get"), h.count("Put"))), (gets, puts), "no read, no write by the engine");
    assert_eq!(peek(&data, Host::keys), ["docs/a.txt", "docs/c.txt", "docs/sub/"]);

    space.put(az("sub/x.txt"), b"x".to_vec().into()).unwrap();
    space.delete_folder(az("sub/")).unwrap();
    let keys = peek(&data, Host::keys);
    assert!(!keys.contains(&"docs/sub/x.txt".to_string()), "the file of the folder is gone: {keys:?}");
    let puts = peek(&data, |h| h.count("Put"));
    let local = root.path().join("upload.bin");
    fs::write(&local, b"from disk").unwrap();
    assert_eq!(space.put_file(az(local.to_str().unwrap()), az("up.bin")).unwrap().size, 9);
    assert_eq!(peek(&data, |h| h.count("Put")), puts, "the host read the file itself");
}

#[test]
fn what_a_host_answers_wrongly_is_an_error_and_never_reaches_the_engine() {
    let root = TempDir::new("sdk-custom-hostile");
    let data = RefAny::new(Host::new(Mode::Hostile));
    peek(&data, |h| h.files.lock().unwrap().insert("docs/a.txt".to_string(), b"0123456789".to_vec()));

    // Through a space the error is the engine's own, with the host's fault in its message.
    let space = space_over(&data, root.path());
    let listing = space.list(az("")).unwrap_err();
    assert!(listing.message.as_str().contains("../escape"), "{}", listing.message.as_str());
    let range = space.read_range(az("a.txt"), 2, 3).unwrap_err();
    assert!(range.message.as_str().contains("10 bytes"), "more bytes than the range holds: {}", range.message.as_str());

    // On the drive itself every fault is a `Protocol` error.
    let drive = CallbackDrive::new(data.clone(), StorageDriveCallback::create(host), true);
    assert!(matches!(drive.list(&ListRequest::folder("docs/")), Err(DriveError::Protocol(m)) if m.contains("../escape")));
    assert!(matches!(drive.get("docs/a.txt"), Err(DriveError::Protocol(m)) if m.contains("Stored")));
    assert!(matches!(
        drive.get_range("docs/a.txt", ByteRange::new(2, Some(4))),
        Err(DriveError::Protocol(_))
    ));
}

#[test]
fn with_serial_the_calls_take_turns() {
    let root = TempDir::new("sdk-custom-serial");
    let calls_at_once = |serial: bool| {
        let data = RefAny::new(Host::new(Mode::Required).slow(Duration::from_millis(40)));
        let space = drive_over(&data, root.path(), "laptop", serial).space(az("docs")).unwrap();
        peek(&data, |h| h.files.lock().unwrap().insert("docs/a.txt".to_string(), b"a".to_vec()));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let space = space.clone();
                thread::spawn(move || space.get(az("a.txt")).unwrap().size)
            })
            .collect();
        for worker in workers {
            assert_eq!(worker.join().unwrap(), 1);
        }
        peek(&data, |h| h.most_in_flight.load(Ordering::SeqCst))
    };
    assert_eq!(calls_at_once(true), 1, "one request at a time");
    assert!(calls_at_once(false) >= 2, "without serial the host is asked from several threads");
}

#[test]
fn a_host_that_is_not_there_answers_an_error_that_says_so() {
    let root = TempDir::new("sdk-custom-nohost");
    // A callback made for a host handle, with no host registered: what a library does that was
    // built for managed languages and is called from a program that never wired one.
    let callback = StorageDriveCallback::create_from_host_handle(1);
    let drive = StorageDrive::custom_with(seams(root.path(), "laptop"), RefAny::new(()), callback, true);
    let space = drive.space(az("docs")).unwrap();
    let error = space.list(az("")).unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::Unsupported);
    assert!(error.message.as_str().contains("no host"), "{}", error.message.as_str());
}

#[test]
fn a_synced_folder_syncs_to_a_custom_drive_and_another_device_reads_it_back() {
    let root = TempDir::new("sdk-custom-sync");
    let data = RefAny::new(Host::new(Mode::Native));
    let here = space_over(&data, root.path());
    let mine = root.path().join("mine");
    let folder = here.add_sync_folder(az(mine.to_str().unwrap()), az("sync"), SyncMode::TwoWay).unwrap();
    fs::create_dir_all(mine.join("sub")).unwrap();
    fs::write(mine.join("a.txt"), "one").unwrap();
    fs::write(mine.join("sub/b.txt"), "two two").unwrap();
    assert_eq!(folder.sync_now().unwrap().files_up, 2);
    assert!(peek(&data, |h| h.count("PutIf")) > 0, "the index is written with a condition");

    let there = drive_over(&data, root.path(), "phone", true).space(az("docs")).unwrap();
    let phone = root.path().join("phone");
    let other = there.add_sync_folder(az(phone.to_str().unwrap()), az("sync"), SyncMode::TwoWay).unwrap();
    assert_eq!(other.sync_now().unwrap().files_down, 2);
    assert_eq!(fs::read(phone.join("a.txt")).unwrap(), b"one");
    assert_eq!(fs::read(phone.join("sub/b.txt")).unwrap(), b"two two");
}

#[test]
fn a_host_that_does_not_answer_put_if_cannot_sync_and_the_message_says_why() {
    let root = TempDir::new("sdk-custom-no-put-if");
    let data = RefAny::new(Host::new(Mode::Required));
    let space = space_over(&data, root.path());
    let mine = root.path().join("mine");
    let folder = space.add_sync_folder(az(mine.to_str().unwrap()), az("sync"), SyncMode::TwoWay).unwrap();
    fs::write(mine.join("a.txt"), "one").unwrap();
    let error = folder.sync_now().unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::Unsupported);
    assert!(error.message.as_str().contains("does not do PutIf"), "{}", error.message.as_str());
}
