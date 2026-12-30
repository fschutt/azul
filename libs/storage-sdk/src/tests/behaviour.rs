//! What the handles do, against a folder that stands in for the service and the folders of a
//! temporary root. No network.

use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use azul_css::{corety::OptionString, AzString, StringVec};
use azul_storage::testing::TempDir;

use crate::{
    Seams, StorageCancel, StorageDrive, StorageGetReport, StoragePutOptions, StorageRetryPolicy,
    StorageS3Config, StorageSpace, StorageSyncConfig, StorageSyncEvent, SyncClient, SyncErrorKind,
    SyncFolder, SyncFolderState, SyncMode,
};

fn az(text: &str) -> AzString {
    AzString::from(text.to_string())
}

fn names(items: &[&str]) -> StringVec {
    items.iter().map(|s| az(s)).collect::<Vec<_>>().into()
}

fn seams(root: &Path) -> Seams {
    Seams::new(root.join("state"))
        .with_key_file(root.join("laptop-keys.json"))
        .with_device("laptop")
        .with_service_folder(root.join("service"))
        .with_poll(Duration::from_millis(40))
}

fn client(root: &Path) -> SyncClient {
    let service = format!("folder:{}", root.join("service").display());
    SyncClient::connect_with(seams(root), &service, "me").unwrap()
}

fn space(root: &Path) -> StorageSpace {
    client(root).create_space(az("docs")).unwrap()
}

fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

fn kind<T: std::fmt::Debug>(result: Result<T, crate::SyncError>) -> SyncErrorKind {
    result.unwrap_err().kind
}

// ---- handles that hold nothing ---------------------------------------------------------------

#[test]
fn a_handle_that_was_not_made_answers_an_error_and_never_crashes() {
    let space = StorageSpace::default();
    assert!(space.is_empty());
    assert_eq!(kind(space.get(az("a"))), SyncErrorKind::InvalidConfig);
    assert_eq!(kind(space.list(az(""))), SyncErrorKind::InvalidConfig);
    assert_eq!(space.name().as_str(), "");
    let folder = SyncFolder::default();
    assert_eq!(folder.status().state, SyncFolderState::Stopped);
    assert_eq!(kind(folder.sync_now()), SyncErrorKind::InvalidConfig);
    assert_eq!(folder.files().as_ref().len(), 0);
    folder.stop();
    folder.pause();
    folder.cancel();
    let client = SyncClient::default();
    assert_eq!(kind(client.list_spaces()), SyncErrorKind::InvalidConfig);
    let drive = StorageDrive::default();
    assert_eq!(kind(drive.space(az("docs"))), SyncErrorKind::InvalidConfig);
    assert!(drive.with_retries(StorageRetryPolicy::default()).is_empty());
    let flag = StorageCancel::default();
    flag.cancel();
    assert!(!flag.is_cancelled(), "a flag that was not made holds nothing");
    assert!(flag.clone().is_empty());
}

#[test]
fn a_clone_shares_the_value_and_the_last_drop_frees_it() {
    let flag = StorageCancel::create();
    let other = flag.clone();
    assert!(!other.is_cancelled());
    flag.cancel();
    assert!(other.is_cancelled(), "a clone is the same flag");
    drop(flag);
    assert!(other.is_cancelled(), "the clone keeps the value alive");
}

// ---- the client ------------------------------------------------------------------------------

#[test]
fn connect_checks_its_arguments_and_names_what_this_build_cannot_do() {
    let root = TempDir::new("sdk-connect");
    // No folder that stands in for the service: a host name has nowhere to go.
    let seams = || Seams::new(root.path().join("state")).with_key_file(root.path().join("keys.json"));
    assert_eq!(
        kind(SyncClient::connect_with(seams(), "storage.example.org", "me")),
        SyncErrorKind::Unsupported,
        "a host name needs the network seam"
    );
    assert_eq!(kind(SyncClient::connect_with(seams(), "", "me")), SyncErrorKind::InvalidConfig);
    assert_eq!(kind(SyncClient::connect_with(seams(), "folder:x", " ")), SyncErrorKind::InvalidConfig);
    let long = "x".repeat(crate::limits::LOGIN_BYTES_MAX + 1);
    let error = SyncClient::connect_with(seams(), "folder:x", &long).unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::LimitExceeded);
    assert!(error.message.as_str().contains("4096"), "the message names the cap: {}", error.message.as_str());
    assert_eq!(kind(SyncClient::join_with(seams(), "folder:x", "not a code")), SyncErrorKind::InvalidConfig);
}

#[test]
fn spaces_are_made_listed_and_opened_by_name() {
    let root = TempDir::new("sdk-spaces");
    let client = client(root.path());
    assert_eq!(client.list_spaces().unwrap().as_ref().len(), 0);
    assert_eq!(kind(client.open_space(az("docs"))), SyncErrorKind::NotFound);
    client.create_space(az("docs")).unwrap();
    client.create_space(az("photos")).unwrap();
    let listed: Vec<String> = client.list_spaces().unwrap().as_ref().iter().map(|s| s.as_str().to_string()).collect();
    assert_eq!(listed, ["docs", "photos"]);
    assert_eq!(client.open_space(az("docs")).unwrap().name().as_str(), "docs");
    assert_eq!(kind(client.create_space(az("a/b"))), SyncErrorKind::InvalidName);
    assert_eq!(kind(client.create_space(az(".."))), SyncErrorKind::InvalidName);
    assert_eq!(client.info().unwrap().tier.as_str(), "folder");
}

// ---- a space ---------------------------------------------------------------------------------

#[test]
fn put_get_head_list_and_delete_round_trip() {
    let root = TempDir::new("sdk-roundtrip");
    let space = space(root.path());
    let info = space.put(az("notes/a.txt"), b"hello world".to_vec().into()).unwrap();
    assert_eq!(info.size, 11);
    assert_eq!(space.get(az("notes/a.txt")).unwrap().data.as_ref(), b"hello world");
    assert_eq!(space.head(az("notes/a.txt")).unwrap().size, 11);

    space.put(az("notes/b.txt"), b"b".to_vec().into()).unwrap();
    space.put(az("c.txt"), b"c".to_vec().into()).unwrap();
    let all: Vec<String> = space.list(az("")).unwrap().as_ref().iter().map(|e| e.path.as_str().to_string()).collect();
    assert_eq!(all, ["c.txt", "notes/a.txt", "notes/b.txt"], "a list is every file at any depth");

    let page = space.list_page(az(""), OptionString::None, 0).unwrap();
    assert_eq!(page.objects.as_ref().len(), 1, "a page is one level: one file");
    assert_eq!(page.folders.as_ref().len(), 1, "and one folder");
    assert_eq!(page.folders.as_ref()[0].as_str(), "notes/");

    space.delete_file(az("c.txt")).unwrap();
    assert_eq!(kind(space.get(az("c.txt"))), SyncErrorKind::NotFound);
    assert_eq!(kind(space.delete_file(az("c.txt")).map(|()| 0)), SyncErrorKind::NotFound);
    assert_eq!(kind(space.delete_file(az("notes/")).map(|()| 0)), SyncErrorKind::InvalidName, "a folder is not deleted as a file");
}

#[test]
fn files_move_between_the_space_and_this_computer() {
    let root = TempDir::new("sdk-files");
    let space = space(root.path());
    let local = root.path().join("local.bin");
    fs::write(&local, vec![7u8; 20_000]).unwrap();
    let info = space.put_file(az(local.to_str().unwrap()), az("data/local.bin")).unwrap();
    assert_eq!(info.size, 20_000);

    let target = root.path().join("down.bin");
    let report: StorageGetReport = space.get_file(az("data/local.bin"), az(target.to_str().unwrap())).unwrap();
    assert_eq!(report.bytes, 20_000);
    assert_eq!(fs::read(&target).unwrap(), vec![7u8; 20_000]);
    assert_eq!(
        kind(space.get_file(az("data/local.bin"), az(target.to_str().unwrap()))),
        SyncErrorKind::Conflict,
        "an existing file is not replaced"
    );
    assert_eq!(
        kind(space.put_file(az(root.path().join("missing").to_str().unwrap()), az("x"))),
        SyncErrorKind::NotFound
    );
}

#[test]
fn a_put_that_may_not_replace_says_conflict() {
    let root = TempDir::new("sdk-create-only");
    let space = space(root.path());
    let local = root.path().join("one.txt");
    fs::write(&local, "1").unwrap();
    let path = az(local.to_str().unwrap());
    let create_only = StoragePutOptions { create_only: true, if_match: OptionString::None };
    space.put_file_with(path.clone(), az("one.txt"), create_only.clone(), StorageCancel::default()).unwrap();
    assert_eq!(
        kind(space.put_file_with(path, az("one.txt"), create_only, StorageCancel::default())),
        SyncErrorKind::Conflict
    );
}

#[test]
fn a_range_is_cut_to_the_file() {
    let root = TempDir::new("sdk-range");
    let space = space(root.path());
    space.put(az("r.txt"), b"hello world".to_vec().into()).unwrap();
    assert_eq!(space.read_range(az("r.txt"), 1, 3).unwrap().data.as_ref(), b"ell");
    assert_eq!(space.read_range(az("r.txt"), 6, 1000).unwrap().data.as_ref(), b"world");
    assert_eq!(space.read_range(az("r.txt"), 2, 0).unwrap().size, 0);
    assert_eq!(kind(space.read_range(az("r.txt"), 500, 4)), SyncErrorKind::InvalidRange);
}

#[test]
fn folders_are_made_copied_moved_and_deleted() {
    let root = TempDir::new("sdk-folders");
    let space = space(root.path());
    space.create_folder(az("empty")).unwrap();
    for name in ["x/1", "x/2", "x/sub/3"] {
        space.put(az(name), b"f".to_vec().into()).unwrap();
    }
    space.copy(az("x/1"), az("copy")).unwrap();
    assert_eq!(space.get(az("copy")).unwrap().size, 1);
    space.rename(az("x/2"), az("moved")).unwrap();
    assert_eq!(kind(space.get(az("x/2"))), SyncErrorKind::NotFound);
    assert_eq!(space.get(az("moved")).unwrap().size, 1);
    assert_eq!(kind(space.copy(az("nothing"), az("anywhere")).map(|()| 0)), SyncErrorKind::NotFound);

    let report = space.delete_folder(az("x")).unwrap();
    assert_eq!(report.removed, 2, "the two files that were left under x");
    assert_eq!(report.failed.as_ref().len(), 0);
    assert_eq!(
        kind(space.delete_folder(az("")).map(|r| r.removed)),
        SyncErrorKind::InvalidName,
        "the root of a space is not deleted"
    );
}

#[test]
fn an_argument_over_its_cap_is_refused_with_the_cap_in_the_message() {
    let root = TempDir::new("sdk-caps");
    let space = space(root.path());
    let long = "p".repeat(crate::limits::PATH_BYTES_MAX + 1);
    let error = space.get(az(&long)).unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::LimitExceeded);
    assert!(error.message.as_str().contains("1024"), "{}", error.message.as_str());
    let many: Vec<AzString> = (0..crate::limits::PATHS_MAX + 1).map(|i| az(&i.to_string())).collect();
    let folder = space
        .add_sync_folder(az(root.path().join("f").to_str().unwrap()), az(""), SyncMode::TwoWay)
        .unwrap();
    assert_eq!(kind(folder.pin(many.into(), true).map(|()| 0)), SyncErrorKind::LimitExceeded);
    let rules: Vec<AzString> = (0..crate::limits::EXCLUDE_RULES_MAX + 1).map(|i| az(&format!("r{i}"))).collect();
    let config = StorageSyncConfig::default().with_exclude(rules.into());
    assert_eq!(
        kind(space.add_sync_folder_with(az(root.path().join("g").to_str().unwrap()), az(""), SyncMode::TwoWay, config)),
        SyncErrorKind::LimitExceeded
    );
}

#[test]
fn a_folder_of_a_drive_has_no_account_and_says_so() {
    let root = TempDir::new("sdk-unsupported");
    let drive = StorageDrive::local_with(seams(root.path()), root.path().join("bucket").to_str().unwrap()).unwrap();
    let space = drive.space(az("docs")).unwrap();
    space.put(az("a"), b"a".to_vec().into()).unwrap();
    for kind in [
        kind(space.versions(az("a"))),
        kind(space.restore_version(az("a"), az("v1"))),
        kind(space.restore_as_of(az("a"), 0)),
        kind(space.create_link(az("a"), crate::StorageLinkAccess::ReadOnly)),
        kind(space.links()),
        kind(space.revoke_link(az("id"))),
        kind(space.held_files()),
        kind(space.take_held_file(az("id"))),
        kind(space.refuse_held_file(az("id"))),
        kind(space.open_log(az("log"))),
        kind(space.grant(az("x"), crate::StorageSpaceRole::Viewer)),
        kind(space.revoke(az("x"))),
        kind(space.members()),
    ] {
        assert_eq!(kind, SyncErrorKind::Unsupported);
    }
}

// ---- drives ----------------------------------------------------------------------------------

#[test]
fn a_drive_is_a_folder_and_a_space_is_a_part_of_it() {
    let root = TempDir::new("sdk-drive");
    let drive = StorageDrive::local_with(seams(root.path()), root.path().join("bucket").to_str().unwrap()).unwrap();
    let space = drive.space(az("docs")).unwrap();
    space.put(az("a.txt"), b"a".to_vec().into()).unwrap();
    assert!(root.path().join("bucket/docs/a.txt").is_file(), "the space is the folder docs of the drive");

    let read_only = drive.scoped(az("docs"), true).unwrap().space(az("inner")).unwrap();
    assert!(read_only.put(az("x"), b"x".to_vec().into()).is_err(), "a read-only scope refuses a write");

    let retrying = drive.with_retries(StorageRetryPolicy::default()).space(az("docs")).unwrap();
    assert_eq!(retrying.get(az("a.txt")).unwrap().size, 1);
    assert_eq!(kind(drive.space(az("a/b"))), SyncErrorKind::InvalidName);
}

#[test]
fn a_bucket_needs_the_network_seam() {
    let root = TempDir::new("sdk-s3");
    let config = StorageS3Config {
        endpoint: az("https://s3.example.org"),
        region: az("eu"),
        bucket: az("b"),
        path_style: true,
        access_key_id: az("k"),
        secret_access_key: az("s"),
        session_token: OptionString::None,
    };
    assert_eq!(kind(StorageDrive::s3_with(seams(root.path()), &config)), SyncErrorKind::Unsupported);
}

// ---- a synced folder -------------------------------------------------------------------------

fn pair(root: &Path) -> (StorageSpace, SyncFolder, std::path::PathBuf) {
    let space = space(root);
    let local = root.join("mine");
    let folder = space.add_sync_folder(az(local.to_str().unwrap()), az("sync"), SyncMode::TwoWay).unwrap();
    (space, folder, local)
}

/// The same space seen from another device: its own state, its own device name, its own folder.
fn other_device(root: &Path, prefix: &str) -> (SyncFolder, std::path::PathBuf) {
    let code = client(root).invite().unwrap();
    let seams = Seams::new(root.join("state-phone"))
        .with_key_file(root.join("phone-keys.json"))
        .with_device("phone")
        .with_poll(Duration::from_millis(40));
    let service = format!("folder:{}", root.join("service").display());
    let space = SyncClient::join_with(seams, &service, code.as_str()).unwrap().open_space(az("docs")).unwrap();
    let local = root.join("phone");
    let folder = space.add_sync_folder(az(local.to_str().unwrap()), az(prefix), SyncMode::TwoWay).unwrap();
    (folder, local)
}

/// Whether the other device has the file after a pass.
fn arrives(folder: &SyncFolder, local: &Path, name: &str) -> bool {
    folder.sync_now().is_ok() && local.join(name).is_file()
}

#[test]
fn a_pass_sends_what_is_here_and_brings_what_is_there() {
    let root = TempDir::new("sdk-pass");
    let (_space, folder, local) = pair(root.path());
    let (phone, phone_local) = other_device(root.path(), "sync");
    fs::write(local.join("a.txt"), "one").unwrap();
    fs::create_dir_all(local.join("sub")).unwrap();
    fs::write(local.join("sub/b.txt"), "two two").unwrap();

    let report = folder.sync_now().unwrap();
    assert_eq!(report.files_up, 2);
    let report = phone.sync_now().unwrap();
    assert_eq!(report.files_down, 2, "the other device gets both");
    assert_eq!(fs::read(phone_local.join("a.txt")).unwrap(), b"one");
    assert_eq!(fs::read(phone_local.join("sub/b.txt")).unwrap(), b"two two");

    fs::write(phone_local.join("from-phone.txt"), "there").unwrap();
    assert_eq!(phone.sync_now().unwrap().files_up, 1);
    let report = folder.sync_now().unwrap();
    assert_eq!(report.files_down, 1);
    assert_eq!(fs::read(local.join("from-phone.txt")).unwrap(), b"there");

    let status = folder.status();
    assert_eq!(status.conflicts, 0);
    assert_eq!(status.state, SyncFolderState::Stopped, "no loop runs, nothing needs attention");
    let paths: Vec<String> = folder.files().as_ref().iter().map(|f| f.path.as_str().to_string()).collect();
    assert_eq!(paths, ["a.txt", "from-phone.txt", "sub/b.txt"]);
}

/// `Idle` is a promise that every file is on the drive: one that cannot go there is told, and counted.
#[cfg(unix)]
#[test]
fn a_started_folder_is_idle_only_when_every_file_is_on_the_drive() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new("sdk-idle");
    let (_space, folder, local) = pair(root.path());
    fs::write(local.join("open.txt"), "one").unwrap();
    let shut = local.join("shut.txt");
    fs::write(&shut, "two").unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&shut).is_ok() {
        return; // root reads it all the same
    }
    folder.start().unwrap();
    assert!(wait_for(|| folder.status().last_sync.is_some()), "a pass ended");
    let status = folder.status();
    assert!(
        matches!(status.state, SyncFolderState::NeedsAttention | SyncFolderState::Syncing),
        "a file is not on the drive: {status:?}"
    );
    assert_eq!(status.pending, 1, "{status:?}");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(wait_for(|| folder.status().state == SyncFolderState::Idle), "{:?}", folder.status());
    assert_eq!(folder.status().pending, 0);
    folder.stop();
}

#[test]
fn an_estimate_changes_nothing() {
    let root = TempDir::new("sdk-estimate");
    let (space, folder, local) = pair(root.path());
    fs::write(local.join("a.txt"), "one").unwrap();
    let plan = folder.estimate().unwrap();
    assert!(plan.dry_run);
    assert_eq!(space.list(az("")).unwrap().as_ref().len(), 0, "nothing was sent");
    let again = space
        .estimate(az(local.to_str().unwrap()), az("sync"), SyncMode::TwoWay)
        .unwrap();
    assert!(again.dry_run);
    let dry = space
        .add_sync_folder_with(
            az(local.to_str().unwrap()),
            az("sync"),
            SyncMode::TwoWay,
            StorageSyncConfig::default().with_dry_run(true),
        )
        .unwrap();
    assert!(dry.sync_now().unwrap().dry_run, "a dry folder only plans");
    assert_eq!(space.list(az("")).unwrap().as_ref().len(), 0);
}

#[test]
fn a_backup_sends_and_never_brings_back() {
    let root = TempDir::new("sdk-backup");
    let space = space(root.path());
    let missing = root.path().join("nothing-here");
    assert_eq!(
        kind(space.add_sync_folder(az(missing.to_str().unwrap()), az("bak"), SyncMode::UploadOnly)),
        SyncErrorKind::NotFound,
        "a backup copies a folder that exists"
    );
    let source = root.path().join("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("a.txt"), "a").unwrap();
    let backup = space.add_sync_folder(az(source.to_str().unwrap()), az("bak"), SyncMode::UploadOnly).unwrap();
    backup.sync_now().unwrap();

    let (reader, reader_local) = other_device(root.path(), "bak");
    assert!(arrives(&reader, &reader_local, "a.txt"), "what the backup sent can be read back");

    fs::write(reader_local.join("other.txt"), "o").unwrap();
    reader.sync_now().unwrap();
    backup.sync_now().unwrap();
    assert!(!source.join("other.txt").exists(), "nothing of the space comes into the source");
}

#[test]
fn the_events_of_a_pass_reach_the_sink() {
    let root = TempDir::new("sdk-events");
    let (_space, folder, local) = pair(root.path());
    fs::write(local.join("a.txt"), "one").unwrap();
    let seen: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    folder.set_event_sink(Arc::new(move |event| {
        let name = match event {
            StorageSyncEvent::Planned(_) => "planned",
            StorageSyncEvent::Started(_) => "started",
            StorageSyncEvent::Finished(_) => "finished",
        };
        sink.lock().unwrap().push(name);
    }));
    folder.sync_now().unwrap();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.contains(&"planned"), "{seen:?}");
    assert!(seen.contains(&"started") && seen.contains(&"finished"), "{seen:?}");
}

#[test]
fn a_started_folder_passes_until_it_is_stopped_and_pause_holds_it_back() {
    let root = TempDir::new("sdk-loop");
    let (_space, folder, local) = pair(root.path());
    let (phone, phone_local) = other_device(root.path(), "sync");
    fs::write(local.join("first.txt"), "1").unwrap();
    folder.start().unwrap();
    folder.start().unwrap();
    assert!(
        wait_for(|| arrives(&phone, &phone_local, "first.txt")),
        "the loop sends a file that was there at the start"
    );

    folder.pause();
    thread::sleep(Duration::from_millis(300));
    fs::write(local.join("second.txt"), "2").unwrap();
    thread::sleep(Duration::from_millis(600));
    assert!(!arrives(&phone, &phone_local, "second.txt"), "a paused folder passes no more");
    assert_eq!(folder.status().state, SyncFolderState::Paused);

    folder.resume();
    assert!(wait_for(|| arrives(&phone, &phone_local, "second.txt")), "a resumed folder sends it");

    // The pass that sent it may still run. A pass that `stop` cuts leaves a folder that needs attention.
    assert!(wait_for(|| folder.status().state == SyncFolderState::Idle), "{:?}", folder.status());
    folder.stop();
    assert_eq!(folder.status().state, SyncFolderState::Stopped);
    fs::write(local.join("third.txt"), "3").unwrap();
    thread::sleep(Duration::from_millis(400));
    assert!(!arrives(&phone, &phone_local, "third.txt"), "a stopped folder passes no more");
    folder.start().unwrap();
    assert!(wait_for(|| arrives(&phone, &phone_local, "third.txt")), "and starts again");
    folder.stop();
}

#[test]
fn dropping_the_last_handle_ends_the_loop() {
    let root = TempDir::new("sdk-drop");
    let (_space, folder, local) = pair(root.path());
    let (phone, phone_local) = other_device(root.path(), "sync");
    folder.start().unwrap();
    drop(folder);
    thread::sleep(Duration::from_millis(300));
    fs::write(local.join("late.txt"), "late").unwrap();
    thread::sleep(Duration::from_millis(500));
    assert!(!arrives(&phone, &phone_local, "late.txt"), "nothing runs for a folder nobody holds");
}

#[test]
fn a_pass_that_was_asked_to_stop_stops() {
    let root = TempDir::new("sdk-cancel");
    let (_space, folder, local) = pair(root.path());
    for i in 0..20 {
        fs::write(local.join(format!("f{i}.txt")), "x").unwrap();
    }
    let flag = StorageCancel::create();
    flag.cancel();
    match folder.sync_now_with(flag) {
        Ok(report) => assert!(report.cancelled, "a pass that was stopped says so"),
        Err(error) => assert_eq!(error.kind, SyncErrorKind::Cancelled),
    }
}

#[test]
fn the_files_of_a_folder_can_be_pinned_fetched_and_freed() {
    let root = TempDir::new("sdk-files-state");
    let (_space, folder, local) = pair(root.path());
    fs::write(local.join("a.txt"), "aaaa").unwrap();
    folder.sync_now().unwrap();

    folder.pin(names(&["a.txt"]), true).unwrap();
    let state = |folder: &SyncFolder| folder.files().as_ref().iter().find(|f| f.path.as_str() == "a.txt").map(|f| f.state);
    assert_eq!(state(&folder), Some(crate::StorageFileStateKind::Pinned));
    folder.pin(names(&["a.txt"]), false).unwrap();

    let freed = folder.free_up(names(&["a.txt"])).unwrap();
    assert_eq!(freed.as_ref().len(), 1, "the file is freed from this computer");
    assert_eq!(state(&folder), Some(crate::StorageFileStateKind::CloudOnly));
    let path = folder.fetch(az("a.txt")).unwrap();
    assert!(Path::new(path.as_str()).is_file(), "fetch brings it back: {}", path.as_str());
    assert_eq!(fs::read(path.as_str()).unwrap(), b"aaaa");
}

#[test]
fn verify_reads_the_files_again() {
    let root = TempDir::new("sdk-verify");
    let (_space, folder, local) = pair(root.path());
    fs::write(local.join("a.txt"), "aaaa").unwrap();
    folder.sync_now().unwrap();
    let report = folder.verify().unwrap();
    assert!(report.mismatched.as_ref().is_empty());
}

#[test]
fn two_folders_keep_their_state_apart() {
    let root = TempDir::new("sdk-state");
    let space = space(root.path());
    let one = space.add_sync_folder(az(root.path().join("one").to_str().unwrap()), az("a"), SyncMode::TwoWay).unwrap();
    let two = space.add_sync_folder(az(root.path().join("two").to_str().unwrap()), az("b"), SyncMode::TwoWay).unwrap();
    fs::write(root.path().join("one/x.txt"), "x").unwrap();
    one.sync_now().unwrap();
    two.sync_now().unwrap();
    assert_eq!(one.files().as_ref().len(), 1);
    assert_eq!(two.files().as_ref().len(), 0);
    let states = fs::read_dir(root.path().join("state")).unwrap();
    let states = states.filter(|e| !e.as_ref().unwrap().file_name().to_string_lossy().starts_with('.')).count();
    assert_eq!(states, 2, "one state folder each");
}

/// N363: the look at the file failed, and the error sounded as if the file was still held.
#[test]
fn a_held_file_that_was_taken_in_is_said_to_be_in_the_space() {
    let offline = crate::SyncError::new(SyncErrorKind::Transport, "no network");
    let said = crate::space::taken_in("in/a (2).txt", &offline);
    assert_eq!(said.kind, SyncErrorKind::Transport);
    assert_eq!(said.message.as_str(), "The file is in the space, at \"in/a (2).txt\". It cannot be shown now: no network");
}

/// An app prints a value to find a fault, and the text is in its log then.
#[test]
fn a_printed_value_shows_no_secret() {
    let mut config = StorageS3Config::create(az("https://s3.example.org"), az("auto"), az("files"), az("KEY-ID"), az("hidden-key"));
    config.session_token = OptionString::Some(az("hidden-token"));
    let link = crate::StorageLink {
        id: az("l1"),
        url: az("https://share.example.org/#hidden-url"),
        access: crate::StorageLinkAccess::ReadOnly,
        expires: azul_core::json::OptionI64::None,
        created_by: az("me"),
        downloads: 0,
        waiting: names(&[]),
    };
    let mut options = crate::StorageLinkOptions::default().with_password(az("hidden-password"));
    options.title = OptionString::Some(az("hidden-title"));
    let said = format!("{config:?} {link:?} {options:?} {:?}", crate::StorageLinkVec::from(vec![link.clone()]));
    assert!(said.contains("KEY-ID") && said.contains("l1") && said.contains("password: Some(<secret>)"), "{said}");
    assert!(!said.contains("hidden"), "{said}");
}
