//! The sync loop against an S3 service in memory, through the kit's bucket: two "devices"
//! (two folders, two local indexes) sharing one bucket.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use azul_storage::testing::TempDir;

use super::fake_s3::S3Bucket;
use crate::{
    sync::{
        azlin_roots, collect_garbage,
        local::{hash_bytes, path_of},
        remote::{blob_key, index_key},
        problems::Code,
        sync_folder, LocalRoot, RemoteFile, RemoteIndex, RestoreNotice, Rules, SyncOptions,
        SyncReport, DATA_PREFIX, HOME_PREFIX,
    },
    CloudResult,
};

pub(super) const PREFIX: &str = "e2e/sync/";

/// One device: its folder and its state folder.
pub(super) struct Device {
    name: &'static str,
    folder: TempDir,
    state: TempDir,
    data_tree: bool,
    json_merge: Vec<String>,
    rules: Rules,
}

impl Device {
    pub(super) fn new(name: &'static str) -> Device {
        Device {
            name,
            folder: TempDir::new(&format!("azcloud-sync-{name}")),
            state: TempDir::new(&format!("azcloud-state-{name}")),
            data_tree: false,
            json_merge: Vec::new(),
            rules: Rules::base(),
        }
    }

    /// The device's folder.
    pub(super) fn path(&self) -> &Path {
        self.folder.path()
    }

    pub(super) fn root(&self) -> LocalRoot {
        LocalRoot {
            path: self.folder.path().to_path_buf(),
            data_tree: self.data_tree,
            json_merge: self.json_merge.clone(),
            rules: self.rules.clone(),
        }
    }

    pub(super) fn index(&self) -> PathBuf {
        self.state.path().join("sync").join("index.json")
    }

    pub(super) fn opts(&self) -> SyncOptions {
        SyncOptions::new(PREFIX, "d-test", self.name).unwrap()
    }

    pub(super) fn sync(&self, store: &S3Bucket) -> SyncReport {
        sync_folder(store, &self.root(), &self.index(), &self.opts()).unwrap()
    }

    pub(super) fn sync_with(
        &self,
        store: &S3Bucket,
        opts: &SyncOptions,
    ) -> CloudResult<SyncReport> {
        sync_folder(store, &self.root(), &self.index(), opts)
    }

    pub(super) fn write(&self, key: &str, bytes: &[u8]) {
        let path = path_of(self.folder.path(), key);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    pub(super) fn read(&self, key: &str) -> Option<Vec<u8>> {
        fs::read(path_of(self.folder.path(), key)).ok()
    }

    pub(super) fn remove(&self, key: &str) {
        fs::remove_file(path_of(self.folder.path(), key)).unwrap();
    }

    /// Removes the folder `key` and everything in it.
    pub(super) fn remove_folder(&self, key: &str) {
        fs::remove_dir_all(path_of(self.folder.path(), key)).unwrap();
    }

    /// Renames the folder `from` to `to` (both under the device's folder).
    pub(super) fn rename_folder(&self, from: &str, to: &str) {
        fs::rename(path_of(self.folder.path(), from), path_of(self.folder.path(), to)).unwrap();
    }

    /// Every file but the folder's own bookkeeping.
    pub(super) fn tree(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        walk(self.folder.path(), "", &mut out);
        out
    }
}

fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let key = format!("{prefix}{name}");
        if key == ".azlin" {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            walk(&entry.path(), &format!("{key}/"), out);
        } else {
            out.insert(key, fs::read(entry.path()).unwrap());
        }
    }
}

pub(super) fn index_of(store: &S3Bucket) -> RemoteIndex {
    RemoteIndex::parse(&store.read(&index_key(PREFIX)).expect("an index")).unwrap()
}

/// Makes the modification time of `path` (a file or a folder) an hour old, so that what a test does
/// to it next changes the time whatever the resolution of the host's clock for file times: a
/// kernel's coarse clock gives every write within one tick (milliseconds) the same time, and a
/// folder whose file is removed straight after the first look kept the time it had. The sync asks
/// whether the newest time under a folder moved while it read it (`local::scan_unchanged`): a test
/// of that makes the times old first, or it passes and fails with the tick it started in.
pub(super) fn aged(path: &Path) {
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(windows)]
    {
        // A folder is opened for its times with write access and backup semantics.
        use std::os::windows::fs::OpenOptionsExt;
        open.write(true).custom_flags(0x0200_0000);
    }
    open.open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
}

/// An upgrade of the app reads the sync state the old version left (state format 1, no
/// folders): the next pass moves and deletes nothing on either side and saves the state in the
/// current format.
#[test]
fn a_pass_after_an_upgrade_from_state_format_one_moves_and_deletes_nothing() {
    use crate::sync::local::LOCAL_VERSION;
    let store = S3Bucket::new();
    let a = Device::new("dev-upgrade");
    a.write("notes/a.md", b"alpha");
    a.write("docs/b.txt", b"beta");
    a.sync(&store);
    let read = |path: &Path| -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let mut state = read(&a.index());
    state["version"] = serde_json::json!(1);
    if let Some(fields) = state.as_object_mut() {
        fields.remove("folders");
    }
    fs::write(a.index(), serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    let again = a.sync(&store);
    assert_eq!(
        (again.files_up, again.files_down, again.deleted_here, again.deleted_there),
        (0, 0, 0, 0),
        "{}",
        again.summary()
    );
    assert_ne!(LOCAL_VERSION, 1, "format 1 is older than this version's");
    assert_eq!(read(&a.index())["version"], serde_json::json!(LOCAL_VERSION));
    assert_eq!(a.tree().len(), 2);
}

#[test]
fn the_second_sync_of_an_unchanged_folder_uploads_nothing_and_writes_no_index() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("notes/a.md", b"alpha");
    a.write("notes/sub/b.md", b"beta");
    a.write("calc/history.jsonl", b"1+1=2\n");
    let first = a.sync(&store);
    assert_eq!(first.files_up, 3);
    assert_eq!(first.blobs_up, 3);
    assert!(first.index_written);
    assert_eq!(first.generation, 1);

    store.clear_log();
    let second = a.sync(&store);
    assert_eq!(second.files_up, 0, "{}", second.summary());
    assert_eq!(second.blobs_up, 0);
    assert_eq!(second.bytes_up, 0);
    assert!(!second.index_written);
    assert_eq!(second.unchanged, 3);
    assert_eq!(store.count("PUT"), 0, "{:?}", store.log.lock().unwrap());
    assert_eq!(store.count("GET"), 1, "one conditional GET of the index");
}

#[test]
fn two_devices_converge_on_the_same_files() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    let b = Device::new("dev-b");
    a.write("notes/a.md", b"alpha");
    a.write("notes/old.md", b"old");
    a.write("big/blob.bin", &vec![7u8; 9 * 1024 * 1024]);
    a.sync(&store);
    let got = b.sync(&store);
    assert_eq!(got.files_down, 3, "{}", got.summary());
    assert_eq!(b.tree(), a.tree());

    b.write("notes/a.md", b"alpha, edited on b");
    b.write("notes/new.md", b"new on b");
    b.remove("notes/old.md");
    let sent = b.sync(&store);
    assert_eq!(sent.files_up, 2);
    assert_eq!(sent.deleted_there, 1);
    let got = a.sync(&store);
    assert_eq!(got.files_down, 2);
    assert_eq!(got.deleted_here, 1);
    assert_eq!(a.tree(), b.tree());
    assert!(a.read("notes/old.md").is_none());
    let index = index_of(&store);
    assert!(index.deleted.contains_key("notes/old.md"), "a tombstone");
    // Nothing more to do on either side.
    assert!(!a.sync(&store).index_written);
    assert!(!b.sync(&store).index_written);
}

#[test]
fn a_lost_race_rereads_the_index_merges_again_and_retries() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("x.md", b"x1");
    a.sync(&store);
    a.write("x.md", b"x2");
    // Device b commits y.md between a's read of the index and a's write.
    store.before_next_cas(|s| {
        let key = index_key(PREFIX);
        let mut index = RemoteIndex::parse(&s.read(&key).unwrap()).unwrap();
        let blob = b"from b".to_vec();
        let hash = hash_bytes(&blob);
        s.write(&blob_key(PREFIX, &hash), blob);
        index.generation += 1;
        index.files.insert(
            String::from("y.md"),
            RemoteFile {
                hash,
                size: 6,
                mtime: 0,
                mtime_ns: 0,
                gen: index.generation,
                device: String::from("dev-b"),
                exec: false,
                link: None,
            },
        );
        s.write(&key, index.to_bytes());
    });
    let report = a.sync(&store);
    assert_eq!(report.cas_retries, 1, "{}", report.summary());
    assert!(report.index_written);
    assert_eq!(
        report.blobs_up, 1,
        "x2's blob travelled once, before the lost race"
    );
    assert_eq!(a.read("y.md").as_deref(), Some(&b"from b"[..]));
    let index = index_of(&store);
    assert_eq!(index.generation, 3);
    assert_eq!(index.files["x.md"].hash, hash_bytes(b"x2"));
    assert!(index.files.contains_key("y.md"), "b's commit survived");
}

#[test]
fn an_edit_on_both_devices_keeps_both_versions_on_both() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    let b = Device::new("dev-b");
    a.write("notes/a.md", b"base");
    a.sync(&store);
    b.sync(&store);
    a.write("notes/a.md", b"edited on a");
    b.write("notes/a.md", b"edited on b!");
    a.sync(&store);
    let report = b.sync(&store);
    assert_eq!(report.conflicts.len(), 1, "{}", report.summary());
    let copy = report.conflicts[0]
        .split(" -> ")
        .nth(1)
        .unwrap()
        .to_string();
    assert!(copy.starts_with("notes/a (conflict dev-b "), "{copy}");
    assert!(copy.ends_with(").md"), "{copy}");
    assert_eq!(
        b.read("notes/a.md").as_deref(),
        Some(&b"edited on a"[..]),
        "a committed first"
    );
    assert_eq!(b.read(&copy).as_deref(), Some(&b"edited on b!"[..]));
    a.sync(&store);
    assert_eq!(a.tree(), b.tree());
    assert_eq!(a.tree().len(), 2);
}

#[test]
fn a_delete_travels_and_an_edit_beats_a_delete() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    let b = Device::new("dev-b");
    a.write("x.md", b"x");
    a.write("y.md", b"y");
    a.sync(&store);
    b.sync(&store);
    a.remove("x.md");
    a.sync(&store);
    assert_eq!(b.sync(&store).deleted_here, 1);
    assert!(b.read("x.md").is_none());

    b.remove("y.md");
    a.write("y.md", b"y, edited on a");
    b.sync(&store);
    assert!(!index_of(&store).files.contains_key("y.md"));
    let report = a.sync(&store);
    assert_eq!(
        report.files_up,
        1,
        "the edit comes back: {}",
        report.summary()
    );
    b.sync(&store);
    assert_eq!(b.read("y.md").as_deref(), Some(&b"y, edited on a"[..]));
}

#[test]
fn an_emptied_folder_does_not_delete_the_drive() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    for i in 0..20 {
        a.write(&format!("f{i}.txt"), format!("{i}").as_bytes());
    }
    a.sync(&store);
    for i in 0..20 {
        a.remove(&format!("f{i}.txt"));
    }
    let err = a.sync_with(&store, &a.opts()).unwrap_err().to_string();
    assert!(err.contains("--allow-mass-delete"), "{err}");
    assert_eq!(index_of(&store).files.len(), 20, "nothing was deleted");
    let mut opts = a.opts();
    opts.allow_mass_delete = true;
    let report = a.sync_with(&store, &opts).unwrap();
    assert_eq!(report.deleted_there, 20);
}

/// SYNC-F2. The breaker compared the deletes with the whole base, so every file taken out of a
/// folder of a few - while the folder stays, as a tool or a failing disk leaves it - went through.
/// Now every synced file of a folder that stays (two or more) waits for the user; one file of the
/// folder, the only file of a folder, and a folder removed as a folder do not. RED not run: the
/// old code lets the two deletes of `tax/` through, so `unwrap_err` panics.
#[test]
fn sync_f2_every_file_taken_out_of_a_folder_that_stays_waits_for_the_user() {
    let store = S3Bucket::new();
    let a = Device::new("f2-a");
    for i in 0..20 {
        a.write(&format!("keep/f{i}.txt"), format!("{i}").as_bytes());
    }
    for name in ["2025.pdf", "2024.pdf", "2023.pdf"] {
        a.write(&format!("tax/{name}"), name.as_bytes());
    }
    a.write("solo/only.txt", b"only");
    a.write("gone/one.txt", b"one");
    a.write("gone/two.txt", b"two");
    a.sync(&store);
    // One file of three, the only file of a folder, and a folder removed as a folder: through.
    a.remove("tax/2023.pdf");
    a.remove("solo/only.txt");
    a.remove_folder("gone");
    let report = a.sync(&store);
    assert_eq!(report.deleted_there, 4, "{}", report.summary());
    // Every file of the folder, the folder staying: held.
    a.remove("tax/2025.pdf");
    a.remove("tax/2024.pdf");
    assert!(path_of(a.path(), "tax").is_dir());
    let err = a.sync_with(&store, &a.opts()).unwrap_err().to_string();
    assert!(err.contains("--allow-mass-delete"), "{err}");
    assert!(
        index_of(&store).files.contains_key("tax/2025.pdf"),
        "nothing was deleted on the drive"
    );
    let mut opts = a.opts();
    opts.allow_mass_delete = true;
    let report = a.sync_with(&store, &opts).unwrap();
    assert_eq!(report.deleted_there, 2, "{}", report.summary());
}

/// SYNC-F2, the other direction: the drive lost every file of a folder it keeps (written by a
/// device that is not this account's, so no confirmation counts). RED not run: the old code moves
/// the three files into the trash here.
#[test]
fn sync_f2_the_drive_taking_every_file_out_of_a_folder_it_keeps_waits_for_the_user_here() {
    let store = S3Bucket::new();
    let a = Device::new("f2-here-a");
    let b = Device::new("f2-here-b");
    for i in 0..20 {
        a.write(&format!("keep/f{i}.txt"), format!("{i}").as_bytes());
    }
    for name in ["2025.pdf", "2024.pdf", "2023.pdf"] {
        a.write(&format!("tax/{name}"), name.as_bytes());
    }
    a.sync(&store);
    b.sync(&store);
    let key = index_key(PREFIX);
    let mut index = RemoteIndex::parse(&store.read(&key).unwrap()).unwrap();
    assert!(
        index.folders.contains_key("tax"),
        "the drive keeps the folder"
    );
    index.generation += 1;
    for name in ["2025.pdf", "2024.pdf", "2023.pdf"] {
        let file = index.files.remove(&format!("tax/{name}")).unwrap();
        index.deleted.insert(
            format!("tax/{name}"),
            crate::sync::Tombstone {
                hash: file.hash,
                gen: index.generation,
                at: crate::now(),
                device: String::from("a-stranger"),
                confirmed: true,
            },
        );
    }
    store.write(&key, index.to_bytes());
    let err = b.sync_with(&store, &b.opts()).unwrap_err().to_string();
    assert!(err.contains("--allow-mass-delete"), "{err}");
    assert_eq!(b.tree().len(), 23, "nothing went into the trash here");
}

#[test]
fn a_dry_run_plans_without_writing_anything() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("a.md", b"a");
    let mut opts = a.opts();
    opts.dry_run = true;
    let report = a.sync_with(&store, &opts).unwrap();
    assert_eq!(report.planned, vec![String::from("up a.md")]);
    assert_eq!(store.count("PUT"), 0);
    assert!(!a.index().exists());
}

#[test]
fn temporary_lock_and_bookkeeping_files_never_travel() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("a.md", b"a");
    a.write("a.md~", b"backup");
    a.write(".DS_Store", b"finder");
    a.write(".azlin/cache", b"manifest");
    a.write("db/x.sqlite-wal", b"wal");
    a.write(".azcloudignore", b"private/\n");
    a.write("private/diary.md", b"secret");
    let mut b_root = a.root().with_ignore_file();
    b_root.path = a.folder.path().to_path_buf();
    let report = sync_folder(&store, &b_root, &a.index(), &a.opts()).unwrap();
    let index = index_of(&store);
    let keys: Vec<&str> = index.files.keys().map(String::as_str).collect();
    assert_eq!(keys, vec![".azcloudignore", "a.md"], "{}", report.summary());
    assert!(report.excluded >= 5, "{report:?}");
}

#[test]
fn a_damaged_blob_is_refused_and_its_file_left_alone() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    let b = Device::new("dev-b");
    a.write("a.md", b"good");
    a.sync(&store);
    store.write(&blob_key(PREFIX, &hash_bytes(b"good")), b"evil".to_vec());
    let report = b.sync(&store);
    assert_eq!(report.files_down, 0);
    assert!(report.errors[0].contains("damaged"), "{:?}", report.errors);
    assert!(b.read("a.md").is_none());
    // Repaired, the next run takes it.
    store.write(&blob_key(PREFIX, &hash_bytes(b"good")), b"good".to_vec());
    assert_eq!(b.sync(&store).files_down, 1);
}

#[test]
fn a_download_into_the_data_tree_keeps_its_manifest_right() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    let mut b = Device::new("dev-b");
    b.data_tree = true;
    b.rules = Rules::azlin_data();
    a.write("contacts/ab12.vcf", b"BEGIN:VCARD\nEND:VCARD\n");
    a.sync(&store);
    b.sync(&store);
    let manifest = fs::read_to_string(b.folder.path().join(".azlin").join("cache")).unwrap();
    assert!(manifest.contains("contacts/ab12.vcf"), "{manifest}");
    assert!(
        !index_of(&store)
            .files
            .keys()
            .any(|k| k.starts_with(".azlin")),
        "the manifest never travels"
    );
}

#[test]
fn the_shared_config_travels_without_its_endpoints_and_merges_key_by_key() {
    let store = S3Bucket::new();
    let mut a = Device::new("dev-a");
    let mut b = Device::new("dev-b");
    for d in [&mut a, &mut b] {
        d.json_merge = vec![String::from("config.json")];
        d.rules = Rules::azlin_home();
    }
    a.write(
        "config.json",
        br#"{"currentTheme": "flat", "mode": "dark", "endpoints": {"profile": "local", "token": "http://127.0.0.1:8081"}}"#,
    );
    b.write(
        "config.json",
        br#"{"endpoints": {"profile": "production"}}"#,
    );
    a.sync(&store);
    let report = b.sync(&store);
    assert_eq!(
        report.merged,
        vec![String::from("config.json")],
        "{}",
        report.summary()
    );
    let on_b: serde_json::Value = serde_json::from_slice(&b.read("config.json").unwrap()).unwrap();
    assert_eq!(on_b["currentTheme"], "flat", "a's look reached b");
    assert_eq!(on_b["mode"], "dark");
    assert_eq!(
        on_b["endpoints"]["profile"], "production",
        "b kept its own endpoints"
    );
    for key in store.keys() {
        let text = String::from_utf8_lossy(&store.read(&key).unwrap()).into_owned();
        assert!(
            !text.contains("127.0.0.1:8081"),
            "{key} holds a's endpoints: {text}"
        );
        assert!(!text.contains("endpoints"), "{key}: {text}");
    }

    // a changes the mode, b the theme, at the same time: both changes stay.
    a.write(
        "config.json",
        br#"{"currentTheme": "flat", "mode": "light", "endpoints": {"profile": "local"}}"#,
    );
    let mut on_b = on_b;
    on_b["currentTheme"] = serde_json::json!("flora");
    b.write("config.json", &serde_json::to_vec(&on_b).unwrap());
    a.sync(&store);
    b.sync(&store);
    a.sync(&store);
    for d in [&a, &b] {
        let v: serde_json::Value = serde_json::from_slice(&d.read("config.json").unwrap()).unwrap();
        assert_eq!(v["currentTheme"], "flora", "{}: {v}", d.name);
        assert_eq!(v["mode"], "light", "{}: {v}", d.name);
    }
    let on_a: serde_json::Value = serde_json::from_slice(&a.read("config.json").unwrap()).unwrap();
    assert_eq!(on_a["endpoints"]["profile"], "local");
}

/// X-AR5a-16 (the second site of AZ-S22): the blob of a big JSON-merge file is on the drive
/// short. RED not run: the old code found the key and counted the blob as uploaded.
#[test]
fn x_ar5a_16_a_big_json_blob_the_drive_holds_short_is_sent_again() {
    let store = S3Bucket::new();
    let mut a = Device::new("dev-a-x16");
    a.json_merge = vec![String::from("config.json")];
    a.rules = Rules::azlin_home();
    // The blob holds the keys that leave the computer (`is_synced`: the look - `currentTheme` and
    // `mode` - and nothing else: a key a later build adds is this computer's own), so the weight
    // is in one of them; a `note` of this size would be left out and the blob would be small.
    let big = format!(
        r#"{{"currentTheme": "{}", "note": "this computer's own"}}"#,
        "x".repeat(crate::store::BIG_BLOB as usize + 1024)
    );
    a.write("config.json", big.as_bytes());
    let blob = crate::sync::local::json_blob(big.as_bytes()).expect("a JSON object");
    assert!(
        blob.len() as u64 > crate::store::BIG_BLOB,
        "the blob is big: the streamed upload is what this test is about"
    );
    let key = blob_key(PREFIX, &hash_bytes(&blob));
    store.write(&key, blob[..blob.len() / 3].to_vec());
    let report = a.sync(&store);
    assert!(report.errors.is_empty(), "{}", report.summary());
    assert_eq!(
        store.read(&key).as_deref(),
        Some(&blob[..]),
        "the whole blob is on the drive"
    );
}

#[test]
fn a_copy_on_a_new_device_of_a_file_deleted_elsewhere_is_kept_listed_and_not_sent_again() {
    // D5: no login path removes a file. A device paired afresh (a re-login, a restore from a
    // backup) that holds a file the drive deleted meanwhile keeps it, says so, and does not
    // send it up again until the user chooses.
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("old.md", b"old");
    a.write("keep.md", b"keep");
    a.sync(&store);
    a.remove("old.md");
    a.sync(&store);
    let c = Device::new("dev-c");
    c.write("old.md", b"old");
    for _ in 0..2 {
        let report = c.sync(&store);
        assert_eq!(report.deleted_here, 0, "{}", report.summary());
        assert!(
            report.problems.iter().any(|p| p.code == Code::DeletedElsewhereKept
                && p.key == "old.md"),
            "{:?}",
            report.problems
        );
    }
    assert_eq!(c.read("old.md").as_deref(), Some(&b"old"[..]));
    assert_eq!(c.read("keep.md").as_deref(), Some(&b"keep"[..]));
    assert!(!index_of(&store).files.contains_key("old.md"), "not sent again");
}

#[test]
fn an_index_older_than_the_last_one_seen_is_refused_and_nothing_changes() {
    // S15: a replayed or rolled-back index would bring deleted files back and turn every edit
    // since into a conflict copy: refused, nothing changed on either side.
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("a.md", b"a");
    a.write("b.md", b"b");
    a.sync(&store);
    let old = store.read(&index_key(PREFIX)).unwrap();
    a.write("c.md", b"c");
    a.remove("b.md");
    a.sync(&store);
    store.write(&index_key(PREFIX), old.clone());
    let report = a.sync(&store);
    assert!(report.refused.is_some(), "{}", report.summary());
    assert!(
        report.problems.iter().any(|p| p.code == Code::RemoteRollback),
        "{:?}",
        report.problems
    );
    assert!(!report.index_written);
    assert_eq!(store.read(&index_key(PREFIX)).unwrap(), old, "the drive left as it is");
    assert_eq!(a.tree().len(), 2, "a.md and c.md stay, b.md does not come back");
    assert!(a.read("b.md").is_none());
}

#[test]
fn an_announced_restore_heals_from_this_device_and_deletes_nothing() {
    // V3: the drive was restored from its lagging off-site copy and the token server announced
    // it: the files committed after the copy are sent again from here, nothing is deleted.
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("a.md", b"a");
    a.sync(&store);
    let backup = store.read(&index_key(PREFIX)).unwrap();
    a.write("lag.md", b"committed after the backup");
    a.sync(&store);
    store.write(&index_key(PREFIX), backup);
    let mut opts = a.opts();
    opts.restore = Some(RestoreNotice {
        epoch: 1,
        prefix: String::new(),
        ..RestoreNotice::default()
    });
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(report.refused.is_none(), "{}", report.summary());
    assert!(
        report.problems.iter().any(|p| p.code == Code::ServerRestored),
        "{:?}",
        report.problems
    );
    assert_eq!(report.deleted_here, 0);
    assert!(index_of(&store).files.contains_key("lag.md"), "sent again");
    assert_eq!(a.read("lag.md").as_deref(), Some(&b"committed after the backup"[..]));
    // The same announcement never excuses a second rollback.
    let again = store.read(&index_key(PREFIX)).unwrap();
    a.write("more.md", b"more");
    a.sync_with(&store, &opts).unwrap();
    store.write(&index_key(PREFIX), again);
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(
        report.problems.iter().any(|p| p.code == Code::RemoteRollback),
        "{:?}",
        report.problems
    );
}

/// AZ-S3. The restore was looked at only when the generation went BACK. Another device that
/// synced first and committed on top of the restored index made the generations equal again:
/// the announcement was never read, `lag.md` (committed after the off-site copy, absent from the
/// restored index, no tombstone) read as "deleted elsewhere, unchanged here" and went to the
/// trash - on the only device that still had it.
#[test]
fn az_s3_an_announced_restore_heals_although_another_device_committed_first() {
    let store = S3Bucket::new();
    let a = Device::new("dev-s3-a");
    let b = Device::new("dev-s3-b");
    a.write("a.md", b"a");
    a.sync(&store);
    let backup = store.read(&index_key(PREFIX)).unwrap();
    a.write("lag.md", b"committed after the backup");
    a.sync(&store);
    // The drive is restored from the copy (generation 1). B never saw lag.md; it syncs first and
    // commits: generation 2 again, the one A has.
    store.write(&index_key(PREFIX), backup);
    b.write("b.md", b"b's own file");
    b.sync(&store);
    assert_eq!(index_of(&store).generation, 2);
    let mut opts = a.opts();
    opts.restore = Some(RestoreNotice {
        epoch: 1,
        prefix: String::new(),
        ..RestoreNotice::default()
    });
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(report.refused.is_none(), "{}", report.summary());
    assert_eq!(report.deleted_here, 0, "{}", report.summary());
    assert_eq!(
        a.read("lag.md").as_deref(),
        Some(&b"committed after the backup"[..]),
        "kept here, not in the trash"
    );
    assert!(index_of(&store).files.contains_key("lag.md"), "sent again");
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.code == Code::ServerRestored),
        "{:?}",
        report.problems
    );
    // The epoch is spent: the same announcement never excuses a later rollback.
    let again = store.read(&index_key(PREFIX)).unwrap();
    a.write("more.md", b"more");
    a.sync_with(&store, &opts).unwrap();
    store.write(&index_key(PREFIX), again);
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.code == Code::RemoteRollback),
        "{:?}",
        report.problems
    );
}

/// AZ-S2. The heal dropped from the base only the files the restored index LACKS. A file edited
/// after the off-site copy has base = local = the edit and the drive = the old version, so the
/// plan read "the drive changed, this side did not" and put the old version over the edit - on
/// every device that had pulled it: the only copy of the edit.
#[test]
fn az_s2_an_announced_restore_keeps_a_file_edited_after_the_off_site_copy() {
    use crate::store::RemoteStore;
    let store = S3Bucket::new();
    let a = Device::new("dev-s2-a");
    a.write("f.md", b"before the copy");
    a.sync(&store);
    let backup = store.read(&index_key(PREFIX)).unwrap();
    a.write("f.md", b"edited after the copy");
    a.sync(&store);
    // Restored: the drive has the old version again, and the blob of the edit is gone with the
    // objects the copy did not have.
    store.write(&index_key(PREFIX), backup);
    store
        .delete(&blob_key(PREFIX, &hash_bytes(b"edited after the copy")))
        .unwrap();
    let mut opts = a.opts();
    opts.restore = Some(RestoreNotice {
        epoch: 1,
        prefix: String::new(),
        ..RestoreNotice::default()
    });
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(report.refused.is_none(), "{}", report.summary());
    let tree = a.tree();
    assert!(
        tree.values().any(|bytes| bytes == b"edited after the copy"),
        "the edit is still here, as the file or as a conflict copy: {:?}",
        tree.keys().collect::<Vec<_>>()
    );
    // And on the drive again: the other devices can get it.
    let index = index_of(&store);
    let edited = hash_bytes(b"edited after the copy");
    assert!(
        index.files.values().any(|f| f.hash == edited),
        "sent again: {:?}",
        index.files.keys().collect::<Vec<_>>()
    );
}

/// X-DELTA-AZDRIVE-FILES-8. The heal kept every base entry the restored index recorded a delete of
/// as "deleted elsewhere" - without asking whose version the tombstone is. `n.md` deleted at
/// generation 2, made again at generation 3 (the tombstone cleared), the drive restored to generation
/// 2: the NEW bytes read as deleted elsewhere and unchanged here, and went to the trash - on every
/// device that had pulled them, the only copies. A tombstone of another version is no delete of this
/// one: the file is lost to the restore and sent again.
#[test]
fn x_delta_azdrive_files_8_a_name_made_again_after_its_delete_is_not_deleted_by_the_restore() {
    let store = S3Bucket::new();
    let a = Device::new("dev-dx8-a");
    a.write("n.md", b"old text");
    a.write("keep.md", b"keep");
    a.sync(&store);
    a.remove("n.md");
    a.sync(&store);
    let backup = store.read(&index_key(PREFIX)).unwrap();
    assert!(
        index_of(&store).deleted.contains_key("n.md"),
        "the copy holds the tombstone of the old n.md"
    );
    a.write("n.md", b"new text, made after the copy");
    a.sync(&store);
    store.write(&index_key(PREFIX), backup);
    let mut opts = a.opts();
    opts.restore = Some(RestoreNotice {
        epoch: 1,
        prefix: String::new(),
        ..RestoreNotice::default()
    });
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(report.refused.is_none(), "{}", report.summary());
    assert_eq!(report.deleted_here, 0, "{}", report.summary());
    assert_eq!(
        a.read("n.md").as_deref(),
        Some(&b"new text, made after the copy"[..]),
        "the new n.md went to the trash as 'deleted elsewhere'"
    );
    assert!(
        index_of(&store)
            .files
            .get("n.md")
            .is_some_and(|f| f.hash == hash_bytes(b"new text, made after the copy")),
        "sent again from here"
    );
}

/// AZ-S3 (its second half), RF45 `baseline`. A pairing made after an announcement starts at that
/// epoch, not at 0: the announcement is not new to it, so it neither heals anything nor excuses
/// a LATER rollback.
#[test]
fn az_s3_a_pairing_made_after_an_announcement_starts_at_its_epoch() {
    let store = S3Bucket::new();
    let a = Device::new("dev-s3-baseline");
    a.write("a.md", b"a");
    let mut opts = a.opts();
    opts.restore = Some(RestoreNotice {
        epoch: 3,
        ..RestoreNotice::default()
    });
    let first = a.sync_with(&store, &opts).unwrap();
    assert!(
        !first
            .problems
            .iter()
            .any(|p| p.code == Code::ServerRestored),
        "a new pairing has nothing to heal: {:?}",
        first.problems
    );
    let kept = crate::sync::LocalIndex::load(&a.index())
        .unwrap()
        .expect("a base");
    assert_eq!(
        kept.restore_epoch, 3,
        "the pairing was born at the announcement's epoch"
    );
    let old = store.read(&index_key(PREFIX)).unwrap();
    a.write("b.md", b"b");
    a.sync_with(&store, &opts).unwrap();
    store.write(&index_key(PREFIX), old);
    let report = a.sync_with(&store, &opts).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.code == Code::RemoteRollback),
        "the old announcement does not excuse a rollback: {:?}",
        report.problems
    );
}

#[test]
fn garbage_collection_deletes_only_old_blobs_no_index_names() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("a.md", b"one");
    a.sync(&store);
    a.write("a.md", b"two");
    a.sync(&store);
    let report = collect_garbage(&store, PREFIX, 3600, false).unwrap();
    assert_eq!(report.deleted, 0, "young blobs stay: {report:?}");
    assert_eq!(report.kept_young, 1);
    let report = collect_garbage(&store, PREFIX, -1, false).unwrap();
    assert_eq!(report.deleted, 1, "{report:?}");
    assert!(store.read(&blob_key(PREFIX, &hash_bytes(b"one"))).is_none());
    assert!(store.read(&blob_key(PREFIX, &hash_bytes(b"two"))).is_some());
}

/// AZ-S14. An entry another writer made unreadable in ONE field (a size of -1) is kept as written
/// and can be healed; its blob is still the entry's content. The garbage collection counted
/// only the entries it could read, so after the grace period it deleted that blob and the entry
/// dangled for good. RED not run: the old code deletes `x.txt`'s blob (report.deleted is 2).
#[test]
fn az_s14_garbage_collection_keeps_the_blob_a_damaged_but_recoverable_entry_names() {
    let store = S3Bucket::new();
    let a = Device::new("dev-s14");
    a.write("x.txt", b"x");
    a.write("old.txt", b"old");
    a.sync(&store);
    a.write("old.txt", b"newer");
    a.sync(&store);
    let key = index_key(PREFIX);
    let mut whole: serde_json::Value = serde_json::from_slice(&store.read(&key).unwrap()).unwrap();
    whole["files"]["x.txt"]["size"] = serde_json::json!(-1);
    whole["generation"] = serde_json::json!(whole["generation"].as_u64().unwrap() + 1);
    store.write(&key, serde_json::to_vec_pretty(&whole).unwrap());
    let x = blob_key(PREFIX, &hash_bytes(b"x"));
    let old = blob_key(PREFIX, &hash_bytes(b"old"));
    assert!(store.read(&x).is_some() && store.read(&old).is_some());
    let report = collect_garbage(&store, PREFIX, -1, false).unwrap();
    assert!(
        store.read(&x).is_some(),
        "the blob the damaged entry names is kept: {report:?}"
    );
    assert!(
        store.read(&old).is_none(),
        "what no entry names, readable or not, still goes: {report:?}"
    );
    assert_eq!(report.deleted, 1, "{report:?}");
}

#[test]
fn the_azlin_tree_is_the_data_root_and_the_dot_azlin_folder_each_once() {
    let roots = azlin_roots(
        Path::new("/home/a/.azlin/data"),
        Path::new("/home/a/.azlin"),
    );
    assert_eq!(roots[0].1, DATA_PREFIX);
    assert_eq!(roots[1].1, HOME_PREFIX);
    assert!(roots[0].0.data_tree);
    assert_eq!(roots[1].0.json_merge, vec![String::from("config.json")]);
    assert!(
        roots[1].0.rules.excluded("data/notes/a.md").is_some(),
        "the .azlin folder leaves the data root inside it to its own sync"
    );
    let apart = azlin_roots(
        Path::new("/home/a/Library/Application Support/Azlin"),
        Path::new("/home/a/.azlin"),
    );
    assert!(apart[1].0.rules.excluded("data/notes/a.md").is_none());
}

/// A folder was left out on one device (selective sync, or the ignore file), its copy there removed to
/// save space, and later taken in again. The pass took the missing files for deleted by the user, and
/// deleted them on the drive, for every device.
#[test]
fn a_folder_left_out_and_removed_here_comes_back_when_it_is_taken_in_again() {
    for selective in [false, true] {
        let store = S3Bucket::new();
        let (a, b) = (Device::new("dev-a"), Device::new("dev-b"));
        for n in 0..6 {
            a.write(&format!("photos/{n}.jpg"), format!("photo {n}").as_bytes());
        }
        fs::create_dir_all(a.folder.path().join("photos/2027")).unwrap();
        a.write("top.txt", b"top");
        a.sync(&store);
        b.sync(&store);
        assert!(b.folder.path().join("photos/2027").is_dir());

        let mut without = b.root();
        if selective {
            without.rules.add("photos/", "left out on this device (selective sync)");
        } else {
            without.rules.add_ignore_file("photos/\n");
        }
        let pass = || sync_folder(&store, &without, &b.index(), &b.opts()).unwrap();
        pass();
        fs::remove_dir_all(b.folder.path().join("photos")).unwrap();
        pass();

        let back = b.sync(&store);
        assert_eq!(back.files_down, 6, "selective {selective}: {}", back.summary());
        for n in 0..6 {
            let key = format!("photos/{n}.jpg");
            let bytes = format!("photo {n}").into_bytes();
            assert!(index_of(&store).files.contains_key(&key), "{key} stays on the drive");
            assert_eq!(b.read(&key), Some(bytes.clone()), "{key} is here again");
            a.sync(&store);
            assert_eq!(a.read(&key), Some(bytes), "{key} stays on the other device");
        }
        assert!(b.folder.path().join("photos/2027").is_dir(), "the empty folder, too");
        assert!(a.folder.path().join("photos/2027").is_dir());

        // Synced again: a delete by the user is one.
        fs::remove_file(b.folder.path().join("photos/0.jpg")).unwrap();
        b.sync(&store);
        assert!(!index_of(&store).files.contains_key("photos/0.jpg"));
    }
}

/// What stayed here while it was left out keeps its history: an edit made meanwhile is sent as an edit,
/// without a conflict copy.
#[test]
fn an_edit_of_a_file_that_was_left_out_is_sent_when_it_is_taken_in_again() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("notes/a.txt", b"first");
    a.write("notes/b.txt", b"same");
    a.sync(&store);
    let mut without = a.root();
    without.rules.add_ignore_file("notes/\n");
    sync_folder(&store, &without, &a.index(), &a.opts()).unwrap();
    a.write("notes/a.txt", b"second, longer");
    sync_folder(&store, &without, &a.index(), &a.opts()).unwrap();
    let index = index_of(&store);
    assert_eq!(index.files["notes/a.txt"].hash, hash_bytes(b"first"), "left out: not sent");

    let back = a.sync(&store);
    let index = index_of(&store);
    assert_eq!(index.files["notes/a.txt"].hash, hash_bytes(b"second, longer"), "{}", back.summary());
    assert_eq!(index.files.len(), 2, "no conflict copy: {:?}", index.files.keys());
}

/// S16: Code::IgnoreChange existed but no pass ever listed it, so a synced file that an edit
/// of the ignore file (here, or by someone on another device) took out of the sync was
/// quietly left behind. It is listed - per file - and both copies stay; a file the rules
/// excluded from the start is no change and is not listed.
#[test]
fn a_synced_file_the_ignore_file_now_excludes_is_listed_and_kept_on_both_sides() {
    let store = S3Bucket::new();
    let a = Device::new("dev-a");
    a.write("notes/a.txt", b"a");
    a.write("notes/b.txt", b"b");
    a.write("other.txt", b"o");
    a.sync(&store);

    let mut root = a.root();
    root.rules.add_ignore_file("notes/\nnever-synced/\n");
    a.write("never-synced/x.txt", b"x");
    let report = sync_folder(&store, &root, &a.index(), &a.opts()).unwrap();

    let listed: Vec<&str> = report
        .problems
        .iter()
        .filter(|p| p.code == Code::IgnoreChange)
        .map(|p| p.key.as_str())
        .collect();
    assert_eq!(listed, ["notes/a.txt", "notes/b.txt"], "{report:?}");
    let index = index_of(&store);
    assert!(index.files.contains_key("notes/a.txt"), "the drive keeps it");
    assert_eq!(a.read("notes/a.txt").as_deref(), Some(&b"a"[..]), "this folder keeps it");
    assert!(!index.files.contains_key("never-synced/x.txt"));
}
