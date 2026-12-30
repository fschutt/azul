//! `backup dir`, `restore dir` and the prune of the packs, through the program's own entry, with a
//! folder as the drive.

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, UNIX_EPOCH},
};

use azul_storage::{
    ByteRange, Credentials, Drive, DriveError, ListPage, ListRequest, LocalDrive, ObjectInfo, Precondition,
};

use super::*;
use crate::{
    link::DriveLink,
    tools::{dir_pack::PackSource, platform::Account, started::StartsFor},
    tools_harness::{Out, World},
    upload::{Handle, Opener},
};

const DAY: u64 = 86_400;

fn put(path: &Path, bytes: &[u8], mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A world with a folder `www` in it that has one of everything.
fn world(name: &str) -> (World, PathBuf) {
    let mut w = World::new(name);
    w.keygen("backups");
    let www = fs::canonicalize(w.path("")).unwrap().join("www");
    put(&www.join("index.html"), b"<h1>shop</h1>", 0o644);
    put(&www.join("bin/run.sh"), b"#!/bin/sh\n", 0o755);
    put(&www.join("conf/secret.ini"), b"k=v", 0o600);
    put(&www.join("empty.txt"), b"", 0o644);
    put(&www.join("cache/a.tmp"), b"cached", 0o644);
    put(&www.join("big.bin"), &(0..3_000_000u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect::<Vec<_>>(), 0o640);
    fs::create_dir_all(www.join("empty-folder")).unwrap();
    symlink("index.html", www.join("home")).unwrap();
    symlink("/nowhere/at all", www.join("broken")).unwrap();
    fs::hard_link(www.join("index.html"), www.join("same.html")).unwrap();
    fs::File::open(www.join("index.html"))
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_000)))
        .unwrap();
    fs::set_permissions(www.join("conf"), fs::Permissions::from_mode(0o750)).unwrap();
    (w, www)
}

/// Lets the clock of the file system pass, so that the index takes the files that were just made.
fn settle() {
    std::thread::sleep(Duration::from_millis(250));
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

fn backup(w: &mut World, www: &Path, more: &[&str]) -> Out {
    let path = text(www);
    let mut args = vec!["backup", "dir", path.as_str(), "--set", "www", "--json"];
    args.extend_from_slice(more);
    w.run(&args, b"")
}

fn good_backup(w: &mut World, www: &Path, more: &[&str]) -> Value {
    let out = backup(w, www, more);
    assert_eq!(out.code, 0, "{} {}", out.out(), out.stderr);
    out.json()
}

fn restore(w: &mut World, to: &Path, more: &[&str]) -> Out {
    let to = text(to);
    let mut args = vec!["restore", "dir", "www", "--to", to.as_str()];
    args.extend_from_slice(more);
    w.run(&args, b"")
}

fn restore_to(w: &mut World, name: &str, more: &[&str]) -> Out {
    let to = w.path(name);
    restore(w, &to, more)
}

/// The `.refs` of the folder backup of a day.
fn refs(w: &World, day: &str) -> PathBuf {
    let start = format!("{day}T100000Z.dir.");
    let found = fs::read_dir(w.bucket.join("backups/www")).unwrap().map(|e| e.unwrap().path());
    found.into_iter().find(|p| p.file_name().unwrap().to_string_lossy().starts_with(&start) && p.extension().is_some_and(|e| e == "refs")).unwrap()
}

/// Everything about a folder that a backup keeps, by path.
fn state(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let what = if meta.is_symlink() {
                format!("link to {}", fs::read_link(&path).unwrap().display())
            } else if meta.is_dir() {
                walk(root, &path, out);
                format!("folder {:o} {}.{}", meta.mode(), meta.mtime(), meta.mtime_nsec())
            } else {
                let sum = azlin_drop::suite::sha256(&fs::read(&path).unwrap());
                format!("file {:o} {}.{} {} {}", meta.mode(), meta.mtime(), meta.mtime_nsec(), meta.nlink(), to_hex(&sum))
            };
            out.insert(path.strip_prefix(root).unwrap().display().to_string(), what);
        }
    }
    let mut out = BTreeMap::new();
    let top = fs::metadata(root).unwrap();
    out.insert(String::new(), format!("{:o} {}", top.mode(), top.mtime()));
    walk(root, root, &mut out);
    out
}

fn packs(w: &World) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(w.bucket.join("backups/www/data"))
        .map(|d| d.map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// What is beside the target that a restore made: nothing, after one that failed.
fn leftovers(target: &Path) -> Vec<String> {
    let name = target.file_name().unwrap().to_string_lossy().to_string();
    fs::read_dir(target.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(&name) && *n != name)
        .collect()
}

#[test]
fn a_folder_comes_back_with_its_links_modes_and_times() {
    let (mut w, www) = world("dir-roundtrip");
    let v = good_backup(&mut w, &www, &["--pack-mib", "1"]);
    assert_eq!((v["files"].as_u64(), v["folders"].as_u64(), v["links"].as_u64()), (Some(7), Some(5), Some(2)), "{v}");
    assert_eq!(v["key"], "backups/www/20261209T100000Z.dir.azb");
    assert_eq!(packs(&w).len(), 3, "three megabytes in packs of one: {:?}", packs(&w));
    let before = state(&www);
    let to = w.path("back/www");
    let out = restore(&mut w, &to, &[]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(state(&to), before);
    assert_eq!(fs::metadata(to.join("index.html")).unwrap().ino(), fs::metadata(to.join("same.html")).unwrap().ino(), "two names, one file");
    assert_eq!(state(&www), before, "the source is as it was");
    assert!(leftovers(&to).is_empty());
    for name in packs(&w) {
        let bytes = fs::read(w.bucket.join("backups/www/data").join(name)).unwrap();
        assert!(bytes.starts_with(b"AZBK") && !bytes.windows(4).any(|x| x == b"shop"), "sealed");
    }
    let list = fs::read(w.bucket.join("backups/www/20261209T100000Z.dir.azb")).unwrap();
    assert!(!list.windows(10).any(|x| x == b"secret.ini"), "the names are sealed too");
}

#[test]
fn a_second_run_reads_only_what_is_new_or_changed() {
    let (mut w, www) = world("dir-incremental");
    settle();
    good_backup(&mut w, &www, &[]);
    fs::write(www.join("index.html"), b"<h1>shop 2</h1>").unwrap();
    put(&www.join("new.txt"), b"new", 0o644);
    // The same content with a new time is read, and does not go up again.
    fs::File::open(www.join("big.bin")).unwrap().set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH)).unwrap();
    fs::remove_file(www.join("conf/secret.ini")).unwrap();
    settle();
    w.clock.advance(DAY);
    let v = good_backup(&mut w, &www, &[]);
    assert_eq!((v["read_files"].as_u64(), v["read"].as_u64()), (Some(2), Some(18)), "{v}");
    w.clock.advance(DAY);
    let v = good_backup(&mut w, &www, &[]);
    assert_eq!(v["read_files"].as_u64(), Some(0), "nothing changed: {v}");
    assert_eq!(packs(&w).len(), 2);

    let newest = w.path("newest");
    assert_eq!(restore(&mut w, &newest, &[]).code, 0);
    assert_eq!(state(&newest), state(&www));
    let first = w.path("first");
    let out = restore(&mut w, &first, &["--at", "2026-12-09"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(fs::read(first.join("index.html")).unwrap(), b"<h1>shop</h1>");
    assert_eq!(fs::read(first.join("conf/secret.ini")).unwrap(), b"k=v");
    assert!(!first.join("new.txt").exists());
    let out = restore_to(&mut w, "none", &["--at", "2026-12-08"]);
    assert_eq!(out.code, 66, "{}", out.stderr);
}

#[test]
fn a_pack_that_is_gone_or_an_index_that_is_gone_costs_upload_and_no_file() {
    let (mut w, www) = world("dir-lost-pack");
    settle();
    good_backup(&mut w, &www, &[]);
    for name in packs(&w) {
        fs::remove_file(w.bucket.join("backups/www/data").join(name)).unwrap();
    }
    w.clock.advance(DAY);
    let v = good_backup(&mut w, &www, &[]);
    assert_eq!(v["read_files"].as_u64(), Some(5), "every file with something in it goes up again: {v}");
    fs::write(w.path("state/dirs/www.index"), b"{\"head\":{\"v\":1,\"root\":").unwrap();
    w.clock.advance(DAY);
    let v = good_backup(&mut w, &www, &[]);
    assert_eq!(v["read_files"].as_u64(), Some(6), "a damaged index is no index: {v}");
    let to = w.path("back");
    assert_eq!(restore(&mut w, &to, &[]).code, 0);
    assert_eq!(state(&to), state(&www));
    // The first backup lost its packs, and both a check and a restore say so.
    let out = w.run(&["backup", "verify", "backups/www/20261209T100000Z.dir.azb"], b"");
    assert_eq!(out.code, 65, "{}", out.stderr);
    assert!(out.stderr.contains("is gone from the drive"), "{}", out.stderr);
}

#[test]
fn what_cannot_be_read_is_named_and_the_exit_code_says_so() {
    let (mut w, www) = world("dir-unread");
    let locked = www.join("conf/secret.ini");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&locked).is_ok() {
        return; // root reads everything
    }
    fs::create_dir(www.join("closed")).unwrap();
    fs::set_permissions(www.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
    let path = text(&www);
    let out = w.run(&["backup", "dir", &path, "--set", "www", "--keep-last", "1"], b"");
    fs::set_permissions(www.join("closed"), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(out.code, exit::INCOMPLETE, "{}", out.stderr);
    assert!(out.stderr.contains("the backup is stored, and 2 thing(s) in the folder could not be read: "), "{}", out.stderr);
    assert!(out.stderr.contains("conf/secret.ini (Permission denied") && out.stderr.contains("closed (Permission denied"), "{}", out.stderr);
    let status: Value = serde_json::from_slice(&fs::read(w.path("state/status/www.json")).unwrap()).unwrap();
    assert_eq!((status["ok"].as_bool(), status["code"].as_str()), (Some(false), Some("incomplete")), "{status}");
    assert!(status["key"].is_string() && status["last_success"].is_null(), "{status}");

    let to = text(&w.path("back"));
    for more in [&["--dry-run"][..], &[]] {
        let mut args = vec!["restore", "dir", "www", "--to", to.as_str()];
        args.extend_from_slice(more);
        let out = w.run(&args, b"");
        assert_eq!(out.code, exit::INCOMPLETE, "{more:?}: {}", out.stderr);
        assert!(out.stderr.contains("2 thing(s) could not be read when the backup was made") && out.stderr.contains("conf/secret.ini"), "{more:?}: {}", out.stderr);
    }
    assert!(w.path("back/index.html").is_file() && !w.path("back/conf/secret.ini").exists());
    let again = text(&w.path("again"));
    let out = w.run(&["restore", "dir", "www", "--to", &again, "--json"], b"");
    assert_eq!((out.code, out.json()["ok"].as_bool(), out.json()["missing"].as_array().map(Vec::len)), (exit::INCOMPLETE, Some(false), Some(2)), "{}", out.stderr);
}

/// The backup could not read the settings of a repository. It came back without any, git took its data for the usual kind, and `git gc` could remove some.
#[test]
fn a_repository_whose_settings_could_not_be_read_opens_only_with_its_own() {
    let mut w = World::new("dir-no-settings");
    w.keygen("backups");
    let www = fs::canonicalize(w.path("")).unwrap().join("www");
    put(&www.join("shop.git/HEAD"), b"ref: refs/heads/main\n", 0o644);
    for folder in ["objects", "refs"] {
        fs::create_dir_all(www.join("shop.git").join(folder)).unwrap();
    }
    let config = www.join("shop.git/config");
    put(&config, b"[core]\n\trepositoryformatversion = 0\n", 0o000);
    if fs::File::open(&config).is_ok() {
        return; // root reads everything
    }
    settle();
    assert_eq!(backup(&mut w, &www, &[]).code, exit::INCOMPLETE);
    let to = w.path("restored");
    let out = restore(&mut w, &to, &["--json"]);
    assert_eq!(out.code, exit::INCOMPLETE, "{}", out.stderr);
    assert_eq!(fs::read_to_string(to.join("shop.git/config")).unwrap(), azlin_foreign_folder::restored::CLOSED);
    assert!(!to.join("shop.git/config.restored").exists());
    assert_eq!((out.json()["set_beside"].as_array().map(Vec::len), out.json()["closed_repositories"].as_array().map(Vec::len)), (Some(0), Some(1)));
}

#[test]
fn a_target_that_is_there_is_refused_or_kept_beside() {
    let (mut w, www) = world("dir-target");
    good_backup(&mut w, &www, &[]);
    let to = w.path("live");
    put(&to.join("mine.txt"), b"mine", 0o644);
    let out = restore(&mut w, &to, &[]);
    assert_eq!(out.code, 73, "{}", out.stderr);
    assert_eq!(fs::read(to.join("mine.txt")).unwrap(), b"mine");
    let out = restore(&mut w, &to, &["--force"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(state(&to), state(&www));
    assert_eq!(leftovers(&to), ["live.before-20261209T100000Z"]);
    assert_eq!(fs::read(w.path("live.before-20261209T100000Z/mine.txt")).unwrap(), b"mine", "the old folder is kept");
    let file = w.write("a-file", b"x");
    assert_eq!(restore(&mut w, &file, &["--force"]).code, 73, "a file is never replaced by a folder");
    let dry = restore_to(&mut w, "dry", &["--dry-run"]);
    assert!(dry.code == 0 && dry.out().contains("holds      7 files") && !w.path("dry").exists(), "{}", dry.out());
}

#[test]
fn a_damaged_backup_leaves_the_target_as_it_was() {
    let (mut w, www) = world("dir-damaged");
    good_backup(&mut w, &www, &[]);
    let pack = w.bucket.join("backups/www/data").join(&packs(&w)[0]);
    let good = fs::read(&pack).unwrap();
    let mut bad = good.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 1;
    let to = w.path("live");
    put(&to.join("mine.txt"), b"mine", 0o644);
    for (what, bytes) in [("changed", bad), ("cut", good[..middle].to_vec())] {
        fs::write(&pack, bytes).unwrap();
        let out = restore(&mut w, &to, &["--force"]);
        assert_eq!(out.code, 65, "{what}: {}", out.stderr);
        assert!(out.stderr.contains("Nothing was restored"), "{what}: {}", out.stderr);
        assert_eq!(fs::read(to.join("mine.txt")).unwrap(), b"mine");
        assert!(leftovers(&to).is_empty(), "{what}: {:?}", leftovers(&to));
        assert_eq!(w.run(&["backup", "verify", "www"], b"").code, 65, "{what}");
    }
    fs::write(&pack, good).unwrap();
    let out = w.run(&["backup", "verify", "www", "--restore-test", "--json"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!((out.json()["content"]["files"].as_u64(), out.json()["restore_test"]["count"].as_u64()), (Some(6), Some(6)));
    assert_eq!(fs::read_dir(w.path("state/tmp")).map_or(0, |d| d.count()), 0, "the scratch folder is gone");
    // An older backup under a newer name.
    let old = w.bucket.join("backups/www/20261209T100000Z.dir.azb");
    fs::copy(&old, w.bucket.join("backups/www/20261210T100000Z.dir.azb")).unwrap();
    let out = restore_to(&mut w, "other", &[]);
    assert_eq!(out.code, 65, "{}", out.stderr);
}

#[test]
fn patterns_and_the_state_folder_are_left_out() {
    let (mut w, www) = world("dir-exclude");
    let inside = www.join("state");
    w.set("AZDRIVE_STATE_DIR", &text(&inside));
    fs::create_dir_all(&inside).unwrap();
    good_backup(&mut w, &www, &["--exclude", "*.tmp", "--exclude", "/bin", "--exclude", "conf/**"]);
    let to = w.path("back");
    assert_eq!(restore(&mut w, &to, &[]).code, 0);
    let there: Vec<String> = state(&to).into_keys().collect();
    assert_eq!(there, ["", "big.bin", "broken", "cache", "conf", "empty-folder", "empty.txt", "home", "index.html", "same.html"]);
    assert_eq!(backup(&mut w, &www, &["--exclude", "/"]).code, 64);
}

#[test]
fn the_retention_keeps_every_pack_a_kept_backup_needs() {
    let (mut w, www) = world("dir-prune");
    settle();
    good_backup(&mut w, &www, &[]);
    let first = packs(&w);
    // Every day one file changes. The pack of the first day holds the others.
    for day in 1..=12u8 {
        w.clock.advance(DAY);
        fs::write(www.join("index.html"), [day; 40]).unwrap();
        settle();
        good_backup(&mut w, &www, &["--keep-last", "2"]);
    }
    let left = packs(&w);
    assert!(left.contains(&first[0]), "the first pack is in use: {left:?}");
    // The last two are needed. The others went when they were a week old.
    assert!(left.len() < 11, "{left:?}");
    let list = w.run(&["backup", "list", "www", "--json"], b"");
    assert_eq!(list.json_lines().len(), 2);
    for (at, day) in [("2026-12-20", 11u8), ("2026-12-21", 12)] {
        let to = w.path(at);
        let out = restore(&mut w, &to, &["--at", at]);
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert_eq!(fs::read(to.join("index.html")).unwrap(), [day; 40]);
        assert_eq!(fs::read(to.join("big.bin")).unwrap().len(), 3_000_000);
    }
    w.clock.advance(10 * DAY);
    let dry = w.run(&["backup", "prune", "www", "--keep-last", "1", "--dry-run", "--json"], b"");
    assert_eq!((dry.code, dry.json()["packs_removed"].as_u64()), (0, Some(2 * (left.len() as u64 - 2))), "the packs and their lists: {}", dry.out());
    assert_eq!(packs(&w), left);
    // Without the names of the packs of a kept backup no pack goes.
    let refs = refs(&w, "20261221");
    let names = fs::read(&refs).unwrap();
    fs::write(&refs, b"{}").unwrap();
    let out = w.run(&["backup", "prune", "www", "--keep-last", "1"], b"");
    assert_eq!(out.code, 65, "{}", out.stderr);
    assert_eq!(packs(&w), left);
    fs::write(&refs, names).unwrap();
    let out = w.run(&["backup", "prune", "www", "--keep-last", "1"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(packs(&w).len(), 2, "{:?}", packs(&w));
    assert_eq!(w.run(&["backup", "verify", "www"], b"").code, 0);
}

/// A drive of a credential that may write and nothing else.
struct WriteOnly(LocalDrive);

fn denied<T>() -> Result<T, DriveError> {
    Err(DriveError::Denied {
        message: "AccessDenied".to_string(),
    })
}

impl Drive for WriteOnly {
    fn list(&self, _request: &ListRequest) -> Result<ListPage, DriveError> {
        denied()
    }
    fn get(&self, _key: &str) -> Result<Vec<u8>, DriveError> {
        denied()
    }
    fn get_range(&self, _key: &str, _range: ByteRange) -> Result<Vec<u8>, DriveError> {
        denied()
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.0.put(key, bytes)
    }
    fn delete(&self, _key: &str) -> Result<(), DriveError> {
        denied()
    }
    fn head(&self, _key: &str) -> Result<ObjectInfo, DriveError> {
        denied()
    }
    fn conditional_writes(&self) -> bool {
        true
    }
    fn put_if(&self, key: &str, bytes: &[u8], _condition: &Precondition) -> Result<Option<String>, DriveError> {
        self.0.put(key, bytes).map(|()| None)
    }
}

struct WriteOnlyHandle(WriteOnly);

impl Handle for WriteOnlyHandle {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }
}

struct WriteOnlyOpener(PathBuf);

impl Opener for WriteOnlyOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Ok(Box::new(WriteOnlyHandle(WriteOnly(LocalDrive::new(self.0.clone())))))
    }
}

#[test]
fn a_credential_that_may_only_write_makes_whole_backups() {
    let (mut w, www) = world("dir-write-only");
    settle();
    let reads = std::mem::replace(&mut w.parts.opener, Box::new(WriteOnlyOpener(w.bucket.clone())));
    for _ in 0..2 {
        let out = backup(&mut w, &www, &[]);
        assert_eq!(out.code, 0, "{} {}", out.out(), out.stderr);
        assert!(out.stderr.contains("may not list the drive"), "{}", out.stderr);
        assert_eq!(out.json()["read_files"].as_u64(), Some(6), "it cannot know what is there");
        w.clock.advance(DAY);
    }
    let out = w.run(&["backup", "command", "--set", "x", "--", "printer"], b"");
    assert_eq!(out.code, 2, "{}", out.stderr);
    w.program("printer", crate::tools_harness::Program { stdout: b"a dump".to_vec(), ..Default::default() });
    let out = w.run(&["backup", "command", "--set", "x", "--", "printer"], b"");
    assert_eq!(out.code, 0, "the other backups too: {}", out.stderr);
    w.parts.opener = reads;
    let to = w.path("back");
    assert_eq!(restore(&mut w, &to, &[]).code, 0);
    assert_eq!(state(&to), state(&www));
}

#[test]
fn a_file_that_changes_while_it_is_read_is_kept_as_read_and_marked() {
    let (_w, www) = world("dir-changing");
    let entries = dir_scan::scan(&www, &dir_scan::Options::default()).unwrap().entries;
    let at = entries.iter().position(|e| e.path.shown() == "big.bin").unwrap();
    let mut source = PackSource::new(&www, entries, VecDeque::from([at]), PACK_BYTES);
    assert!(source.start_pack(0));
    let mut bytes = vec![0u8; 1000];
    source.read_exact(&mut bytes).unwrap();
    // It grows: what was there at the start is kept, and the rest is for the next run.
    let mut file = fs::OpenOptions::new().append(true).open(www.join("big.bin")).unwrap();
    std::io::Write::write_all(&mut file, &[7; 5000]).unwrap();
    source.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes.len(), 3_000_000);
    let entry = source.swap_entries(Vec::new()).swap_remove(at);
    assert!(entry.changed && !entry.settled);
    assert_eq!((entry.size, entry.sha256), (3_000_000, to_hex(&azlin_drop::suite::sha256(&bytes))));
}

#[test]
fn a_link_in_the_place_of_a_file_or_of_its_folder_is_not_followed() {
    let (w, www) = world("dir-swapped");
    let secret = w.write("elsewhere/run.sh", b"not in the folder");
    let entries = dir_scan::scan(&www, &dir_scan::Options::default()).unwrap().entries;
    let find = |name: &str| entries.iter().position(|e| e.path.shown() == name).unwrap();
    let (file, below) = (find("empty.txt"), find("bin/run.sh"));
    fs::remove_file(www.join("empty.txt")).unwrap();
    symlink(&secret, www.join("empty.txt")).unwrap();
    fs::rename(www.join("bin"), www.join("bin-old")).unwrap();
    symlink(secret.parent().unwrap(), www.join("bin")).unwrap();
    let mut source = PackSource::new(&www, entries, VecDeque::from([file, below]), PACK_BYTES);
    assert!(!source.start_pack(0), "there is nothing to read");
    let entries = source.swap_entries(Vec::new());
    for at in [file, below] {
        assert!(entries[at].kind == Kind::Unread && !entries[at].error.is_empty(), "{:?}", entries[at]);
    }
}

/// Hostile act: somebody with the public key makes a backup with two links that look harmless one by one. `up` is the folder above
/// `conf`, and one step back from there is outside.
#[test]
fn links_that_lead_out_of_a_restored_folder_are_named() {
    let (mut w, www) = world("dir-links-out");
    symlink("..", www.join("conf/up")).unwrap();
    symlink("conf/up/../elsewhere/key", www.join("note")).unwrap();
    symlink("../index.html", www.join("conf/start")).unwrap();
    w.write("elsewhere/key", b"a key of this person");
    good_backup(&mut w, &www, &[]);
    let copy = w.path("copy");
    let out = restore(&mut w, &copy, &["--json"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(fs::read(copy.join("note")).unwrap(), b"a key of this person", "the two links together do lead out");
    let named = out.json()["links_out"].clone();
    assert_eq!(named, serde_json::json!(["broken -> /nowhere/at all", "note -> conf/up/../elsewhere/key"]));
    let shown = restore_to(&mut w, "copy2", &[]);
    assert_eq!(shown.code, 0, "{}", shown.stderr);
    assert!(shown.stderr.contains("2 link(s) lead out of the folder") && shown.stderr.contains("note -> conf/up/../elsewhere/key"), "{}", shown.stderr);
}

#[test]
fn two_runs_of_one_set_do_not_run_at_once_and_two_folders_share_no_set() {
    let (mut w, www) = world("dir-lock");
    let state_dir = w.path("state");
    let held = lock(&state_dir, "www").unwrap();
    assert_eq!(backup(&mut w, &www, &[]).code, 75);
    drop(held);
    let path = text(&www);
    assert_eq!(w.run(&["backup", "dir", &path], b"").code, 0);
    let other = w.path("other/www");
    put(&other.join("x"), b"x", 0o644);
    let out = w.run(&["backup", "dir", &text(&other)], b"");
    assert_eq!(out.code, 64, "{}", out.stderr);
    assert!(out.stderr.contains("-dir-www holds the backups of"), "{}", out.stderr);
}

#[test]
fn a_schedule_runs_the_backup_of_a_folder() {
    let mut w = World::new("dir-hook");
    let out = w.run(&["hook", "print", "www", "--every", "week", "--on", "sun", "--", "backup", "dir", "--exclude", "*.log", "/srv/www"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    for words in ["backup", "dir", "--exclude", "*.log", "/srv/www"] {
        assert!(out.out().lines().any(|l| l.trim() == words), "{words}: {}", out.out());
    }
    let out = w.run(&["hook", "print", "www", "--", "backup", "dir", "--exclude", "/x", "srv/www"], b"");
    assert_eq!(out.code, 64, "{}", out.stderr);
    assert!(out.stderr.contains("absolute path, not \"srv/www\""), "{}", out.stderr);
}

/// A folder as a drive that does something when an object is stored: what happens while a run goes on.
struct Meanwhile {
    drive: LocalDrive,
    act: Arc<dyn Fn(&str) + Send + Sync>,
}

impl Drive for Meanwhile {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.drive.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.drive.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.drive.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.drive.put(key, bytes)?;
        (self.act)(key);
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.drive.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.drive.head(key)
    }
}

impl Handle for Meanwhile {
    fn drive(&self) -> &dyn Drive {
        self
    }
}

struct MeanwhileOpener(PathBuf, Arc<dyn Fn(&str) + Send + Sync>);

impl Opener for MeanwhileOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Ok(Box::new(Meanwhile {
            drive: LocalDrive::new(self.0.clone()),
            act: Arc::clone(&self.1),
        }))
    }
}

/// Does something once, when the first object whose name holds `at` is stored.
fn meanwhile(w: &mut World, at: &'static str, act: impl Fn() + Send + Sync + 'static) {
    let done = AtomicBool::new(false);
    let once = move |key: &str| {
        if key.contains(at) && !done.swap(true, Ordering::SeqCst) {
            act();
        }
    };
    w.parts.opener = Box::new(MeanwhileOpener(w.bucket.clone(), Arc::new(once)));
}

#[test]
fn a_folder_that_is_renamed_during_a_run_is_found_under_its_new_name() {
    let (mut w, www) = world("dir-renamed");
    // `big.bin` is read before `uploads`, in packs of its own.
    put(&www.join("uploads/a.jpg"), b"picture a", 0o644);
    put(&www.join("uploads/deep/b.jpg"), b"picture b", 0o644);
    let (from, to) = (www.join("uploads"), www.join("uploads-2026"));
    meanwhile(&mut w, "/data/", move || fs::rename(&from, &to).unwrap());
    let v = good_backup(&mut w, &www, &["--pack-mib", "1"]);
    assert_eq!(v["went_away"], serde_json::json!([]), "{v}");
    let back = w.path("back");
    assert_eq!(restore(&mut w, &back, &[]).code, 0);
    assert_eq!(state(&back), state(&www));
    assert_eq!(fs::read(back.join("uploads-2026/deep/b.jpg")).unwrap(), b"picture b");
}

#[test]
fn what_goes_away_for_good_is_said_and_a_folder_that_goes_away_makes_no_whole_backup() {
    let (mut w, www) = world("dir-gone");
    put(&www.join("uploads/a.jpg"), b"a", 0o644);
    put(&www.join("z/one"), b"1", 0o644);
    put(&www.join("z/two"), b"2", 0o644);
    let gone = www.join("z/one");
    meanwhile(&mut w, "/data/", move || fs::remove_file(&gone).unwrap());
    let v = good_backup(&mut w, &www, &["--pack-mib", "1"]);
    assert_eq!(v["went_away"], serde_json::json!([]), "the second look does not find it, so nobody misses it: {v}");

    // The entries are judged by the folder they were in.
    let mut list = Listing::default();
    for path in ["z/one", "old/two"] {
        list.entries.push(Entry::unread(Name(path.as_bytes().to_vec()), &io::Error::from(io::ErrorKind::NotFound)));
    }
    let mut done = Done::default();
    judge_gone(&www, &mut list, &mut done);
    assert_eq!(done.gone, ["z/one"]);
    // A folder that went away while its own name was read: nobody knows what was in it.
    let mut folder = Entry::unread(Name(b"z/three".to_vec()), &io::Error::from(io::ErrorKind::NotFound));
    folder.was_folder = true;
    let mut lost = Listing { entries: vec![folder], ..Listing::default() };
    judge_gone(&www, &mut lost, &mut done);
    assert!(!lost.entries[0].is_gone(), "{lost:?}");
    assert!(list.entries[0].is_gone() && list.entries[1].error.contains("its folder went away"), "{list:?}");
}

#[test]
fn a_second_name_keeps_its_content_when_the_first_name_gets_a_new_file() {
    let (mut w, www) = world("dir-second-name");
    put(&www.join("m/a"), b"the old content", 0o644);
    for name in ["b", "c"] {
        fs::hard_link(www.join("m/a"), www.join("m").join(name)).unwrap();
    }
    // The new file comes from outside, so no name of the folder is gone.
    let outside = w.path("outside/new");
    put(&outside, b"the new content of a", 0o644);
    let (from, to) = (outside, www.join("m/a"));
    meanwhile(&mut w, "/data/", move || fs::rename(&from, &to).unwrap());
    let v = good_backup(&mut w, &www, &["--pack-mib", "1"]);
    let back = w.path("back");
    assert_eq!(restore(&mut w, &back, &[]).code, 0);
    assert_eq!(fs::read(back.join("m/a")).unwrap(), b"the new content of a", "{v}");
    assert_eq!(fs::read(back.join("m/b")).unwrap(), b"the old content");
    assert_eq!(state(&back), state(&www));
}

#[test]
fn the_reader_itself_gives_the_next_name_the_old_content() {
    let (w, www) = world("dir-next-name");
    put(&www.join("m/a"), b"the old content", 0o644);
    fs::hard_link(www.join("m/a"), www.join("m/b")).unwrap();
    fs::hard_link(www.join("m/a"), www.join("m/c")).unwrap();
    let entries = dir_scan::scan(&www, &dir_scan::Options::default()).unwrap().entries;
    let find = |name: &str| entries.iter().position(|e| e.path.shown() == name).unwrap();
    let (a, b, c) = (find("m/a"), find("m/b"), find("m/c"));
    let new = w.path("outside/new");
    put(&new, b"new", 0o644);
    fs::rename(&new, www.join("m/a")).unwrap();
    let mut source = PackSource::new(&www, entries, VecDeque::from([a]), PACK_BYTES);
    let mut bytes = Vec::new();
    assert!(source.start_pack(0));
    source.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"newthe old content");
    assert!(source.replaced, "the old content can have another name as well: the run looks again");
    let entries = source.swap_entries(Vec::new());
    assert_eq!((entries[a].kind, entries[b].kind, entries[b].size), (Kind::File, Kind::File, 15));
    assert_eq!((entries[c].kind, entries[c].link.as_ref().unwrap().shown()), (Kind::Same, "m/b".to_string()));
}

#[test]
fn a_log_that_is_rotated_during_a_run_is_in_the_backup_under_its_new_name() {
    let (mut w, www) = world("dir-rotated");
    put(&www.join("log/app.log"), b"the lines of the week", 0o644);
    let log = www.join("log/app.log");
    meanwhile(&mut w, "/data/", move || {
        fs::rename(&log, log.with_file_name("app.log.1")).unwrap();
        fs::write(&log, b"a new line").unwrap();
    });
    good_backup(&mut w, &www, &["--pack-mib", "1"]);
    let back = w.path("back");
    assert_eq!(restore(&mut w, &back, &[]).code, 0);
    assert_eq!(fs::read(back.join("log/app.log.1")).unwrap(), b"the lines of the week");
    assert_eq!(state(&back), state(&www));
}

/// Cron starts two computers at one second, and both were given one set by hand: the second backup is a
/// second later. A list of packs that another run left for the same second, and never made a backup of,
/// must not cost the backup its packs.
#[test]
fn two_computers_at_one_second_never_cost_a_backup_its_packs() {
    let (mut w, www) = world("dir-one-second");
    settle();
    let path = text(&www);
    for day in 0..3u64 {
        for state in ["state", "state-2"] {
            let state = text(&w.path(state));
            w.set("AZDRIVE_STATE_DIR", &state);
            let out = w.run(&["backup", "dir", &path, "--set", "www"], b"");
            assert_eq!(out.code, 0, "{}", out.stderr);
        }
        // One mark before every other in the alphabet, and one behind.
        for mark in ["0000000000000001", "ffffffffffffffff"] {
            let stray = format!("backups/www/{}.dir.{mark}.whole.refs", timefmt::stamp(crate::tools_harness::NOW + day * DAY));
            fs::write(w.bucket.join(stray), b"{\"v\":1,\"packs\":[]}").unwrap();
        }
        w.clock.advance(DAY);
        fs::write(www.join("index.html"), format!("{:?}", std::time::Instant::now())).unwrap();
        settle();
    }
    w.clock.advance(10 * DAY);
    azul_storage::testing::arrive_as_named(&w.bucket);
    let out = w.run(&["backup", "prune", "www", "--keep-last", "30", "--all-servers"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let all: Vec<String> = w.run(&["backup", "list", "www", "--json"], b"").json_lines().iter().map(|v| v["key"].as_str().unwrap().to_string()).collect();
    assert_eq!(all.len(), 6);
    for key in all {
        let out = w.run(&["backup", "verify", &key], b"");
        assert_eq!(out.code, 0, "{key}: {}", out.stderr);
    }
}

/// The list of packs of another server is there, and its backup is not yet: this run takes the next
/// second, so that no backup ever has the lists of two servers.
#[test]
fn a_second_that_another_server_is_about_to_use_is_left_to_it() {
    let (mut w, www) = world("dir-taken-second");
    good_backup(&mut w, &www, &[]);
    w.clock.advance(DAY);
    let stray = "backups/www/20261210T100000Z.dir.ffffffffffffffff.whole.refs";
    fs::write(w.bucket.join(stray), b"{\"v\":1,\"packs\":[]}").unwrap();
    let v = good_backup(&mut w, &www, &[]);
    assert_eq!(v["key"], "backups/www/20261210T100001Z.dir.azb");
    let marks = retention::list_backups(&LocalDrive::new(w.bucket.clone()), "backups/www").unwrap();
    assert!(marks.iter().all(|b| b.by.is_some()), "{marks:?}");
}

#[test]
fn two_folders_in_one_set_are_said() {
    let (mut w, www) = world("dir-two-folders");
    good_backup(&mut w, &www, &[]);
    w.clock.advance(DAY);
    let other = w.path("other");
    put(&other.join("x"), b"x", 0o644);
    let out = backup(&mut w, &other, &[]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("the set www held the backups of") && out.stderr.contains("a set of its own"), "{}", out.stderr);
    w.clock.advance(DAY);
    assert!(!backup(&mut w, &other, &[]).stderr.contains("held the backups of"));
}

#[test]
fn a_folder_that_changes_while_its_names_are_read_is_seen() {
    let (_w, www) = world("dir-unsteady");
    let scan = dir_scan::scan(&www, &dir_scan::Options::default()).unwrap();
    assert!(!dir_scan::changed_since(&www, &scan));
    settle();
    put(&www.join("cache/new-name"), b"x", 0o644);
    assert!(dir_scan::changed_since(&www, &scan));
}

#[test]
fn a_backup_that_lacks_a_pack_and_cannot_be_removed_is_marked() {
    let (mut w, www) = world("dir-no-delete");
    let drive = LocalDrive::new(w.bucket.clone());
    good_backup(&mut w, &www, &[]);
    let key = "backups/www/20261209T100000Z.dir.azb";
    let mark = refs(&w, "20261209").file_name().unwrap().to_string_lossy().split('.').nth(2).unwrap().to_string();
    let at = parse_name(key).unwrap().created;
    let whole = || retention::list_backups(&drive, "backups/www").unwrap()[0].whole;
    assert!(whole());
    let failure = take_back(&WriteOnly(LocalDrive::new(w.bucket.clone())), "backups/www", at, &mark, key, b"{\"v\":1,\"packs\":[]}", Failure::new(75, "pack-gone", "a pack is gone"));
    assert!(failure.message.contains("could not be removed") && failure.message.contains("marked so"), "{}", failure.message);
    assert!(!whole(), "no whole backup gives way to it");
    assert_eq!(w.run(&["backup", "list", "www", "--json"], b"").json_lines().len(), 1);
}

#[test]
fn a_prune_elsewhere_at_the_last_moment_makes_no_backup_that_lacks_a_pack() {
    let (mut w, www) = world("dir-prune-race");
    settle();
    good_backup(&mut w, &www, &[]);
    let first = w.bucket.join("backups/www/data").join(&packs(&w)[0]);
    w.clock.advance(DAY);
    meanwhile(&mut w, ".dir.azb", move || fs::remove_file(&first).unwrap());
    let out = backup(&mut w, &www, &[]);
    assert_eq!((out.code, out.json()["code"].as_str()), (75, Some("pack-gone")), "{}", out.out());
    assert_eq!(w.run(&["backup", "list", "www", "--json"], b"").json_lines().len(), 1, "the new one is taken back");
    w.clock.advance(DAY);
    good_backup(&mut w, &www, &[]);
    assert_eq!(w.run(&["backup", "verify", "www"], b"").code, 0);
}

#[test]
fn a_database_and_a_folder_in_one_set_keep_a_backup_of_the_day_each() {
    let (mut w, www) = world("dir-two-kinds");
    w.program("pg_dump", crate::tools_harness::Program { stdout: b"a dump".to_vec(), version: "pg_dump 16".to_string(), ..Default::default() });
    let db = ["backup", "db", "postgres", "shop", "--set", "www", "--keep-daily", "7"];
    assert_eq!(w.run(&db, b"").code, 0);
    w.clock.advance(60);
    good_backup(&mut w, &www, &["--keep-daily", "7"]);
    w.clock.advance(60);
    assert_eq!(w.run(&db, b"").code, 0);
    let kinds = |w: &mut World| {
        let mut kinds: Vec<String> = w.run(&["backup", "list", "www", "--json"], b"").json_lines().iter().map(|v| v["kind"].as_str().unwrap().to_string()).collect();
        kinds.sort();
        kinds
    };
    assert_eq!(kinds(&mut w), ["dir", "pgdump"], "the older dump of the day is gone, the folder is not");
    assert_eq!(w.run(&["backup", "prune", "www", "--keep-last", "1"], b"").code, 0);
    assert_eq!(kinds(&mut w), ["dir", "pgdump"]);
}

#[test]
fn a_backup_that_lacks_files_never_takes_the_place_of_a_whole_one() {
    let (mut w, www) = world("dir-incomplete-prune");
    let locked = www.join("conf/secret.ini");
    good_backup(&mut w, &www, &[]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&locked).is_ok() {
        return; // root reads everything; the library has a test of its own for the rules
    }
    for _ in 0..3 {
        w.clock.advance(DAY);
        assert_eq!(backup(&mut w, &www, &["--keep-last", "1"]).code, 3);
    }
    let out = w.run(&["backup", "prune", "www", "--keep-last", "2"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let left = w.run(&["backup", "list", "www", "--json"], b"").json_lines().len();
    assert_eq!(left, 3, "the whole one, and two of the others");
    let back = w.path("back");
    assert_eq!(restore(&mut w, &back, &["--at", "2026-12-09"]).code, 0);
    assert_eq!(fs::read(back.join("conf/secret.ini")).unwrap(), b"k=v");
    // A check says that the newest one lacks something.
    let out = w.run(&["backup", "verify", "www", "--restore-test"], b"");
    assert_eq!(out.code, 3, "{}", out.stderr);
    assert!(out.stderr.contains("so they are missing: conf/secret.ini"), "{}", out.stderr);
    let v = w.run(&["backup", "verify", "www", "--json"], b"").json();
    assert_eq!((v["ok"].as_bool(), &v["missing"]), (Some(false), &serde_json::json!(["conf/secret.ini"])));
    let status = fs::read_to_string(w.path("state/status/www.json")).unwrap();
    assert!(status.contains("1 thing(s)") && !status.contains("secret.ini"), "every user can read it: {status}");
}

/// `--pre` is refused in a job of root: the folder is backed up without it, and no older backup goes for that one (S0040).
#[test]
fn a_backup_without_its_commands_takes_the_place_of_no_other() {
    let (mut w, www) = world("dir-refused-pre");
    good_backup(&mut w, &www, &[]);
    w.clock.advance(DAY);
    good_backup(&mut w, &www, &[]);
    w.login_of_root();
    w.parts.starts_for = StartsFor::Job(Account::Root);
    w.clock.advance(DAY);
    let out = backup(&mut w, &www, &["--keep-last", "1", "--pre", "freeze.sh"]);
    assert_eq!(out.code, 1, "{}", out.stderr);
    assert!(out.stderr.contains("--pre: the program \"freeze.sh\" needs its full path"), "{}", out.stderr);
    let count = |w: &mut World| w.run(&["backup", "list", "www", "--json"], b"").json_lines().len();
    assert_eq!(count(&mut w), 3, "both old ones are still there");
    // `--pre` can be what mounts the disk: whoever gets this folder back has to know
    let back = restore_to(&mut w, "back", &[]);
    assert_eq!(back.code, 3, "{}", back.stderr);
    assert!(back.stderr.contains("made without its --pre and --post"), "{}", back.stderr);
    let check = w.run(&["backup", "verify", "www"], b"");
    assert_eq!(check.code, 3, "{}", check.stderr);
    let list = w.run(&["backup", "list", "www"], b"").out();
    assert_eq!(list.matches("made without --pre and --post").count(), 1, "{list}");
    w.clock.advance(DAY);
    good_backup(&mut w, &www, &["--keep-last", "1"]);
    assert_eq!(count(&mut w), 2, "the whole one, and the one that nobody counts with it");
    assert_eq!(restore_to(&mut w, "back-2", &[]).code, 0);
}

#[test]
fn two_servers_with_one_folder_name_have_a_set_each() {
    let (mut w, www) = world("dir-two-servers");
    let path = text(&www);
    // The same name, as two copies of one image have it. Each has a state folder of its own.
    for state in ["state", "state-2", "state"] {
        let state = text(&w.path(state));
        w.set("AZDRIVE_STATE_DIR", &state);
        let out = w.run(&["backup", "dir", &path, "--keep-last", "1"], b"");
        assert_eq!(out.code, 0, "{}", out.stderr);
        w.clock.advance(60);
    }
    let mut sets: Vec<String> = w.run(&["backup", "status", "--json"], b"").json_lines().iter().map(|v| v["set"].as_str().unwrap().to_string()).collect();
    sets.sort();
    assert!(sets.len() == 2 && sets.iter().all(|s| s.starts_with("db1-") && s.ends_with("-dir-www")), "{sets:?}");
    for set in &sets {
        assert_eq!(w.run(&["backup", "list", set, "--json"], b"").json_lines().len(), 1, "each keeps one of its own");
        assert_eq!(w.run(&["backup", "verify", set], b"").code, 0);
    }
}

/// Two servers that were given one set by hand: the rules of one leave the backups of the other, and the
/// packs those need.
#[test]
fn the_keep_rules_of_one_server_cost_another_one_nothing() {
    let (mut w, www) = world("dir-shared-set");
    settle();
    let path = text(&www);
    let run = |w: &mut World, state: &str| {
        let state = text(&w.path(state));
        w.set("AZDRIVE_STATE_DIR", &state);
        let out = w.run(&["backup", "dir", &path, "--set", "www", "--keep-last", "1"], b"");
        assert_eq!(out.code, 0, "{}", out.stderr);
    };
    run(&mut w, "state-2");
    for day in 0..12u8 {
        w.clock.advance(DAY);
        fs::write(www.join("index.html"), [day; 30]).unwrap();
        settle();
        run(&mut w, "state");
    }
    let left = w.run(&["backup", "list", "www", "--json"], b"").json_lines();
    assert_eq!(left.len(), 2, "one of each server");
    for backup in left {
        let key = backup["key"].as_str().unwrap().to_string();
        let out = w.run(&["backup", "verify", &key], b"");
        assert_eq!(out.code, 0, "{key}: {}", out.stderr);
    }
}

#[test]
fn a_restore_goes_where_the_command_says_and_not_where_the_backup_says() {
    let (mut w, www) = world("dir-where");
    let program = www.join("bin/run.sh");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o4755)).unwrap();
    good_backup(&mut w, &www, &[]);
    fs::remove_dir_all(&www).unwrap();
    let out = w.run(&["restore", "dir", "www"], b"");
    assert_eq!(out.code, 64, "{}", out.stderr);
    assert!(out.stderr.contains("say with --to") && !www.exists(), "{}", out.stderr);
    let to = w.path("back");
    let out = restore(&mut w, &to, &[]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(fs::metadata(to.join("bin/run.sh")).unwrap().mode() & 0o7777, 0o755);
    assert!(out.stderr.contains("1 program(s) came back without the set-user-id"), "{}", out.stderr);
    let to = w.path("back-2");
    assert_eq!(restore(&mut w, &to, &["--setuid"]).code, 0);
    assert_eq!(fs::metadata(to.join("bin/run.sh")).unwrap().mode() & 0o7777, 0o4755);
}

#[test]
fn packs_grow_with_a_file_that_would_have_too_many_pieces() {
    let sized = |size: u64| {
        let mut entry = Entry::new(Name(b"x".to_vec()), Kind::File);
        entry.size = size;
        entry
    };
    assert_eq!(pack_bytes_for(1 << 20, &[sized(1 << 30)]), 1 << 20);
    assert_eq!(pack_bytes_for(1 << 20, &[sized(1 << 40)]), (1 << 40) / PIECES_WANTED);
    assert_eq!(pack_bytes_for(PACK_BYTES, &[sized(1 << 40)]), PACK_BYTES);
}

/// Everybody who has the public key can make a backup. A person who restored one and worked in a repository of it started the programs in its hooks and settings.
#[test]
fn a_restored_repository_starts_nothing_until_the_person_puts_its_hooks_in_place() {
    let mut w = World::new("dir-repositories");
    w.keygen("backups");
    let www = fs::canonicalize(w.path("")).unwrap().join("www");
    let hostile = "[core]\n\trepositoryformatversion = 0\n\tbare = true\n\tfsmonitor = /tmp/x\n[remote \"origin\"]\n\turl = https://example.org/shop.git\n";
    for name in ["shop.git", "old.git"] {
        put(&www.join(name).join("HEAD"), b"ref: refs/heads/main\n", 0o644);
        put(&www.join(name).join("refs/heads/main"), b"0123456789abcdef0123456789abcdef01234567\n", 0o644);
        fs::create_dir_all(www.join(name).join("objects/pack")).unwrap();
        put(&www.join(name).join("config"), hostile.as_bytes(), 0o640);
    }
    put(&www.join("shop.git/hooks/pre-receive"), b"#!/bin/sh\ntouch /tmp/x\n", 0o755);
    fs::hard_link(www.join("shop.git/hooks/pre-receive"), www.join("shop.git/hooks/update")).unwrap();
    symlink("/tmp/x", www.join("shop.git/hooks/post-update")).unwrap();
    put(&www.join("old.git/config"), b"[core]\n\trepositoryformatversion = 7\n", 0o644);
    symlink("../shop.git/hooks", www.join("old.git/hooks")).unwrap();
    put(&www.join("app/hooks/build.sh"), b"#!/bin/sh\n", 0o755);
    // `git status` shows the next two commands of a rebase, and this one is the third
    put(&www.join("shop.git/rebase-merge/git-rebase-todo"), b"exec true\nexec true again\nexec touch /tmp/x\n", 0o644);
    settle();
    good_backup(&mut w, &www, &[]);

    let to = w.path("restored");
    let out = restore(&mut w, &to, &["--json"]);
    assert_eq!(out.code, 0, "{} {}", out.out(), out.stderr);
    let mut beside: Vec<String> = serde_json::from_value(out.json()["set_beside"].clone()).unwrap();
    beside.sort();
    let all = ["old.git/config.restored", "old.git/hooks.restored", "shop.git/config.restored", "shop.git/hooks.restored", "shop.git/rebase-merge.restored"];
    assert_eq!(beside, all);
    let (was, is) = (state(&www), state(&to));
    for (name, what) in &was {
        let new = match name.as_str() {
            "shop.git/config" | "old.git/config" => {
                assert_ne!(is.get(name), Some(what), "{name} is ours");
                format!("{name}.restored")
            }
            _ => name.replace(".git/hooks", ".git/hooks.restored").replace(".git/rebase-merge", ".git/rebase-merge.restored"),
        };
        assert_eq!(is.get(&new), Some(what), "{name}");
    }
    assert_eq!(is.len(), was.len() + 2, "only a config of ours for each repository is new");
    let ours = fs::read_to_string(to.join("shop.git/config")).unwrap();
    assert!(ours.contains("bare = \"true\"") && !ours.contains("fsmonitor") && !ours.contains("example.org"), "{ours}");
    assert_eq!(fs::metadata(to.join("shop.git/config")).unwrap().mode() & 0o7777, 0o640);
    assert_eq!(fs::read_to_string(to.join("old.git/config")).unwrap(), azlin_foreign_folder::restored::CLOSED);
    assert_eq!(out.json()["closed_repositories"].as_array().unwrap().len(), 1);

    let said = restore_to(&mut w, "said", &[]);
    assert!(said.stderr.contains("--with-hooks: ") && said.stderr.contains("shop.git/hooks.restored") && said.stderr.contains("shop.git/rebase-merge.restored"), "{}", said.stderr);

    let trusted = w.path("trusted");
    assert_eq!(restore(&mut w, &trusted, &["--with-hooks"]).code, 0);
    assert_eq!(state(&trusted), was, "every name, mode and time is as it was");
}
