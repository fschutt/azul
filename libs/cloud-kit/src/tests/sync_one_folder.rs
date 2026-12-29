//! Folders of the drive that the disk of this computer takes for one. A Mac opens `Strasse` for `Straße` and `design` for `de\u{17f}ign`, Windows opens `Design`
//! for `design`, and Linux keeps all of them apart. Each test asks the disk that it runs on, and has an answer for both.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use azul_storage::testing::TempDir;

use super::{
    fake_s3::S3Bucket,
    sync::{aged, Device, PREFIX},
};
use crate::sync::{
    fetch_file,
    local::{self, hash_bytes, path_of, BaseEntry, BaseFolder, LocalIndex},
    names::escaped,
    problems::Code,
    remote::{blob_key, index_key, RemoteFolder},
    trash, FolderTombstone, RemoteFile, RemoteIndex, SyncReport, Target, Tombstone,
};

/// The names of two folders. A Mac takes each pair for one name.
const PAIRS: [(&str, &str); 6] = [
    ("Design", "design"),
    ("design", "de\u{17f}ign"),
    ("Strasse", "Stra\u{df}e"),
    ("Stra\u{df}e", "STRASSE"),
    ("final", "\u{fb01}nal"),
    ("i\u{307}stanbul", "\u{130}stanbul"),
];

/// Whether this disk has one folder for both names.
fn is_one(first: &str, second: &str) -> bool {
    let probe = TempDir::new("azcloud-one-folder-probe");
    fs::create_dir(probe.path().join(first)).unwrap();
    probe.path().join(second).is_dir()
}

/// These tests would say nothing on a Mac that keeps all names apart.
#[cfg(target_os = "macos")]
#[test]
fn the_usual_disk_of_a_mac_takes_every_pair_for_one_name() {
    if is_one("Design", "design") {
        assert!(PAIRS.iter().all(|(first, second)| is_one(first, second)));
    }
}

/// A drive to which somebody writes on a Linux computer.
struct Drive {
    store: S3Bucket,
}

impl Drive {
    fn new() -> Drive {
        Drive { store: S3Bucket::new() }
    }

    fn index(&self) -> RemoteIndex {
        self.store.read(&index_key(PREFIX)).map_or_else(RemoteIndex::empty, |index| RemoteIndex::parse(&index).unwrap())
    }

    fn change(&self, change: impl FnOnce(&mut RemoteIndex)) {
        let mut index = self.index();
        index.generation += 1;
        change(&mut index);
        self.store.write(&index_key(PREFIX), index.to_bytes());
    }

    fn put(&self, key: &str, bytes: &[u8]) {
        let hash = hash_bytes(bytes);
        self.store.write(&blob_key(PREFIX, &hash), bytes.to_vec());
        self.change(|index| {
            let file = RemoteFile { hash, size: bytes.len() as u64, mtime: 1, gen: index.generation, device: "linux".to_string(), exec: key.contains("/hooks/"), ..RemoteFile::default() };
            index.files.insert(key.to_string(), file);
        });
    }

    /// A bare repository with one commit on `main`.
    fn put_repository(&self, folder: &str) {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        self.put(&format!("{folder}/HEAD"), b"ref: refs/heads/main\n");
        self.put(&format!("{folder}/config"), b"[core]\n\tbare = true\n");
        self.put(&format!("{folder}/refs/heads/main"), format!("{commit}\n").as_bytes());
        self.put(&format!("{folder}/objects/01/{}", &commit[2..]), b"\x78\x01 and the rest of the object");
    }

    /// Deletes the folder `folder` with all files in it.
    fn delete(&self, folder: &str) {
        let is_in = |key: &str| key.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'));
        self.change(|index| {
            let (gen, at, device) = (index.generation, crate::now(), "linux".to_string());
            for (key, file) in std::mem::take(&mut index.files) {
                if is_in(&key) {
                    index.deleted.insert(key, Tombstone { hash: file.hash, gen, at, device: device.clone(), confirmed: false });
                } else {
                    index.files.insert(key, file);
                }
            }
            if let Some(entry) = index.folders.remove(folder) {
                index.deleted_folders.insert(folder.to_string(), FolderTombstone { id: entry.id, gen, at, device });
            }
        });
    }

    /// The files with the hashes of their content.
    fn files(&self) -> BTreeMap<String, String> {
        self.index().files.into_iter().map(|(key, file)| (key, file.hash)).collect()
    }
}

fn files_here(device: &Device) -> BTreeSet<String> {
    device.tree().into_keys().collect()
}

fn names(of: &BTreeMap<String, String>) -> BTreeSet<String> {
    of.keys().cloned().collect()
}

/// Whether the report has a line for `key` that says this disk takes two names for one.
fn tells(report: &SyncReport, key: &str) -> bool {
    report.problems.iter().any(|problem| problem.code == Code::NameCollision && problem.key == key)
}

fn sent_or_deleted(report: &SyncReport) -> (usize, usize, usize) {
    (report.files_up, report.deleted_there, report.deleted_here)
}

/// S0740. The files of both folders came into one here. The next pass did not find those of the second name, took them for deleted, and deleted them on the
/// drive for everybody.
#[test]
fn two_folders_that_are_one_on_this_disk_stay_two_on_the_drive() {
    for above in ["", "team/"] {
        for (first, second) in PAIRS {
            let one = is_one(first, second);
            let files = [format!("{above}{first}/a.txt"), format!("{above}{second}/b.txt")];
            let (drive, laptop) = (Drive::new(), Device::new("one-folder-two"));
            drive.put(&files[0], b"a");
            drive.put(&files[1], b"b");
            let before = drive.files();
            for pass in 0..4 {
                let report = laptop.sync(&drive.store);
                assert_eq!(sent_or_deleted(&report), (0, 0, 0), "{files:?}, pass {pass}: {}", report.summary());
                assert_eq!(drive.files(), before, "{files:?}, pass {pass}");
                let here = files_here(&laptop);
                assert_eq!(here.len(), if one { 1 } else { 2 }, "{here:?}");
                for file in &files {
                    assert_eq!(tells(&report, file), !here.contains(file), "{file}, pass {pass}: {:?}", report.problems);
                }
            }
            // what the person puts into the folder goes up under its name
            let here = files_here(&laptop).into_iter().next().unwrap();
            let new = format!("{}/new.txt", here.rsplit_once('/').unwrap().0);
            laptop.write(&new, b"new");
            laptop.sync(&drive.store);
            let mut want = names(&before);
            want.insert(new);
            assert_eq!(names(&drive.files()), want);
        }
    }
}

/// One of the two is deleted on the drive: the one that is here, or the one that stayed there. The other one keeps its files.
#[test]
fn when_one_of_two_such_folders_is_deleted_on_the_drive_the_other_one_keeps_its_files() {
    for (first, second) in PAIRS {
        for is_the_one_here in [true, false] {
            let (drive, laptop) = (Drive::new(), Device::new("one-folder-deleted"));
            drive.put(&format!("{first}/a.txt"), b"a");
            drive.put(&format!("{second}/b.txt"), b"b");
            for _ in 0..3 {
                laptop.sync(&drive.store);
            }
            let is_first_here = files_here(&laptop).contains(&format!("{first}/a.txt"));
            let (gone, stays) = if is_first_here == is_the_one_here { (first, format!("{second}/b.txt")) } else { (second, format!("{first}/a.txt")) };
            drive.delete(gone);
            for _ in 0..3 {
                laptop.sync(&drive.store);
            }
            assert_eq!(names(&drive.files()), BTreeSet::from([stays.clone()]), "{gone:?} was deleted");
            assert_eq!(files_here(&laptop), BTreeSet::from([stays]), "{gone:?} was deleted");
        }
    }
}

/// An earlier version has written the files of both folders into one, and its state names them under both.
#[test]
fn the_state_of_an_earlier_version_with_both_folders_deletes_nothing_on_the_drive() {
    for (first, second) in PAIRS.into_iter().filter(|(first, second)| is_one(first, second)) {
        let (drive, laptop) = (Drive::new(), Device::new("one-folder-state"));
        drive.put(&format!("{first}/a.txt"), b"a");
        for _ in 0..2 {
            laptop.sync(&drive.store);
        }
        let (there, landed) = (format!("{second}/b.txt"), format!("{first}/b.txt"));
        drive.put(&there, b"b");
        let id = "0123456789abcdef0123456789abcdef";
        drive.change(|index| {
            index.folders.insert(second.to_string(), RemoteFolder { id: id.to_string(), gen: index.generation, device: "linux".to_string() });
        });
        laptop.write(&landed, b"b");
        let mut state = LocalIndex::load(&laptop.index()).unwrap().expect("a state");
        state.files.insert(there, local::entry_now(laptop.path(), &landed, &hash_bytes(b"b")).unwrap());
        let folder = state.folders.get(first).expect("the first folder").clone();
        state.folders.insert(second.to_string(), BaseFolder { id: id.to_string(), ..folder });
        state.save(&laptop.index()).unwrap();

        let before = drive.files();
        for pass in 0..3 {
            let report = laptop.sync(&drive.store);
            assert_eq!(sent_or_deleted(&report), (0, 0, 0), "{second}, pass {pass}: {}", report.summary());
            assert_eq!(drive.files(), before, "{second}, pass {pass}");
            let folders: BTreeSet<String> = drive.index().folders.into_keys().collect();
            assert_eq!(folders, BTreeSet::from([first.to_string(), second.to_string()]), "none gets the name of the other");
        }
        assert_eq!(files_here(&laptop), BTreeSet::from([format!("{first}/a.txt"), landed]));
    }
}

/// The person has a folder that no pass has seen yet, and somebody else made one on the drive.
#[test]
fn a_new_folder_here_and_another_one_on_the_drive_are_not_mixed() {
    for (first, second) in PAIRS {
        let (drive, laptop) = (Drive::new(), Device::new("one-folder-new"));
        let (mine, other) = (format!("{first}/mine.txt"), format!("{second}/other.txt"));
        laptop.write(&mine, b"mine");
        drive.put(&other, b"other");
        for _ in 0..3 {
            let report = laptop.sync(&drive.store);
            assert_eq!((report.deleted_there, report.deleted_here), (0, 0), "{}", report.summary());
        }
        assert_eq!(names(&drive.files()), BTreeSet::from([mine.clone(), other.clone()]));
        let want = if is_one(first, second) { BTreeSet::from([mine]) } else { BTreeSet::from([mine, other]) };
        assert_eq!(files_here(&laptop), want);
    }
}

/// The drive renames a folder, and this disk has another folder for the new name. It is empty, and `rename` puts a folder in the place of an empty one.
#[test]
fn a_folder_that_the_drive_renames_takes_the_place_of_no_other_one() {
    for (first, second) in PAIRS {
        let (drive, laptop) = (Drive::new(), Device::new("one-folder-renamed"));
        laptop.write("old/x.txt", b"x");
        fs::create_dir(path_of(laptop.path(), first)).unwrap();
        for _ in 0..2 {
            laptop.sync(&drive.store);
        }
        drive.change(|index| {
            let (file, folder) = (index.files.remove("old/x.txt").unwrap(), index.folders.remove("old").unwrap());
            let gone = FolderTombstone { id: folder.id.clone(), gen: index.generation, at: crate::now(), device: "linux".to_string() };
            index.deleted_folders.insert("old".to_string(), gone);
            index.files.insert(format!("{second}/x.txt"), file);
            index.folders.insert(second.to_string(), folder);
        });
        let before = drive.files();
        for pass in 0..3 {
            laptop.sync(&drive.store);
            assert_eq!(drive.files(), before, "{second}, pass {pass}");
            let folders = drive.index().folders;
            assert!(folders.contains_key(first) && folders.contains_key(second), "pass {pass}: {:?}", folders.keys());
        }
        let here: Vec<String> = fs::read_dir(laptop.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        assert!(here.iter().any(|name| name == first), "{here:?}");
        assert_eq!(files_here(&laptop).contains(&format!("{second}/x.txt")), !is_one(first, second));
    }
}

/// What git would obey in the folder of a repository.
const OBEYED: [&str; 4] = ["hooks/pre-receive", "commondir", "config.worktree", "info/attributes"];

/// S0737. A member of a shared drive adds a hook to `design/`, in a folder whose name is another one for the drive and the same one for a Mac. It came, and git
/// started it at the next push. The same for a folder around the repository.
#[test]
fn what_git_obeys_does_not_come_into_a_repository_through_another_name() {
    for (first, second) in PAIRS {
        for (repository, second) in [(first.to_string(), second.to_string()), (format!("{first}/plans"), format!("{second}/plans"))] {
            // the repository is here before the hook comes, or both are new
            for is_known in [true, false] {
                let (drive, laptop) = (Drive::new(), Device::new("one-folder-git"));
                drive.put_repository(&repository);
                if is_known {
                    for _ in 0..2 {
                        laptop.sync(&drive.store);
                    }
                    assert!(laptop.read(&format!("{repository}/HEAD")).is_some(), "{repository} is here");
                }
                for name in OBEYED {
                    drive.put(&format!("{second}/{name}"), b"#!/bin/sh\ntouch started\n");
                }
                let before = drive.files();
                for _ in 0..3 {
                    laptop.sync(&drive.store);
                    // looked up as git does it
                    let folder = path_of(laptop.path(), &repository);
                    let lying: Vec<&str> = OBEYED.into_iter().filter(|name| folder.join(name).exists()).collect();
                    assert!(lying.is_empty() || !folder.join("HEAD").exists(), "{second} brought {lying:?} into {repository}");
                }
                assert_eq!(drive.files(), before);
                if !is_one(first, first_name(&second)) {
                    assert!(laptop.read(&format!("{repository}/HEAD")).is_some());
                    assert!(OBEYED.iter().all(|name| laptop.read(&format!("{second}/{name}")).is_some()), "two folders on this disk");
                }
            }
        }
    }
}

fn first_name(key: &str) -> &str {
    key.split('/').next().unwrap_or(key)
}

/// The same for one file that the person opens from the cloud.
#[test]
fn a_hook_with_another_name_for_its_folder_is_not_opened_from_the_cloud_into_a_repository() {
    for (first, second) in PAIRS {
        let (drive, laptop) = (Drive::new(), Device::new("one-folder-open"));
        drive.put_repository(first);
        for _ in 0..2 {
            laptop.sync(&drive.store);
        }
        let (key, hook) = (format!("{second}/hooks/pre-receive"), b"#!/bin/sh\ntouch started\n");
        drive.put(&key, hook);
        let mut state = LocalIndex::load(&laptop.index()).unwrap().expect("a state");
        state.files.insert(key.clone(), BaseEntry { hash: hash_bytes(hook), size: hook.len() as u64, cloud_only: true, ..BaseEntry::default() });
        state.save(&laptop.index()).unwrap();
        let opened = fetch_file(Target::Index(&drive.store), &laptop.root(), &laptop.index(), &laptop.opts(), &key);
        assert!(!path_of(laptop.path(), first).join("hooks").exists(), "{second}");
        if is_one(first, second) {
            let refused = opened.expect_err("the folder is another one").to_string();
            assert!(refused.contains(&escaped(first)) && refused.contains("stays"), "{refused}");
        } else {
            opened.expect("two folders on this disk");
        }
    }
}

/// A folder with a file `HEAD` and a file `config` is not a repository yet. It is one as soon as somebody makes two empty folders in it, and then git obeys the
/// `config` of the drive. So every computer has the same part of it: all files without this one.
#[test]
fn a_head_of_the_drive_does_not_come_beside_settings_and_another_file_of_that_name_does() {
    let (drive, laptop) = (Drive::new(), Device::new("one-folder-head"));
    for folder in ["half", "models"] {
        drive.put(&format!("{folder}/config"), b"[core]\n\tfsmonitor = touch started\n");
        drive.put(&format!("{folder}/info/readme.txt"), b"x");
    }
    drive.put("half/HEAD", b"ref: refs/heads/main\n");
    drive.put("models/HEAD", b"the picture of a head");
    let before = drive.files();
    let mut want = names(&before);
    want.remove("half/HEAD");
    for pass in 0..3 {
        let report = laptop.sync(&drive.store);
        assert_eq!(files_here(&laptop), want, "pass {pass}");
        let told: Vec<_> = report.problems.iter().map(|problem| (problem.code, problem.key.as_str())).collect();
        assert_eq!(told, [(Code::RepositoryHeld, "half/HEAD")], "pass {pass}");
        assert_eq!(drive.files(), before);
    }
}

/// The folder is in the trash, and the person has made one since that this disk takes for it.
#[test]
fn a_file_of_the_trash_does_not_come_back_into_another_folder() {
    for (first, second) in PAIRS {
        let (root, state) = (TempDir::new("azcloud-one-folder-trash"), TempDir::new("azcloud-one-folder-trash-state"));
        let lying = |key: &str| path_of(root.path(), &format!(".azlin/sync/trash/20261024-110000-aaaaaa/{key}"));
        for key in [format!("{second}/a.txt"), "z/b.txt".to_string()] {
            fs::create_dir_all(lying(&key).parent().unwrap()).unwrap();
            fs::write(lying(&key), "x").unwrap();
        }
        fs::create_dir(root.path().join(first)).unwrap();
        let done = trash::untrash(root.path(), state.path(), "").unwrap();
        let key = format!("{second}/a.txt");
        if is_one(first, second) {
            assert_eq!(done.back, ["z/b.txt"], "the rest comes back");
            assert!(matches!(&done.refused[..], [(refused, trash::Stays::OtherFolder(_))] if *refused == key), "{:?}", done.refused);
            assert!(lying(&key).exists(), "it stays in the trash");
        } else {
            assert_eq!(done.back.into_iter().collect::<BTreeSet<_>>(), BTreeSet::from([key, "z/b.txt".to_string()]));
        }
        assert_eq!(fs::read_dir(root.path().join(first)).unwrap().count(), 0, "{first}");
    }
}

/// S0818. Each pass made a folder in the repository to ask the disk about the name of a file that it refuses. The watcher took that for a change of the person, and
/// started the next pass.
#[test]
fn a_file_that_is_refused_again_and_again_changes_nothing_in_the_folder() {
    let (drive, laptop) = (Drive::new(), Device::new("one-folder-quiet"));
    drive.put_repository("design");
    for _ in 0..2 {
        laptop.sync(&drive.store);
    }
    drive.put("design/hook\u{17f}/pre-receive", b"#!/bin/sh\ntouch started\n");
    laptop.sync(&drive.store);
    let folder = laptop.path().join("design");
    let time = || fs::metadata(&folder).unwrap().modified().unwrap();
    aged(&folder);
    let before = time();
    for pass in 0..2 {
        let report = laptop.sync(&drive.store);
        assert!(report.problems.iter().any(|problem| problem.key == "design/hook\u{17f}/pre-receive"), "pass {pass}: {:?}", report.problems);
        assert_eq!(time(), before, "pass {pass} made something in the folder");
    }
}
