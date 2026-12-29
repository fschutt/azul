//! What spares a file the mark "from the internet" ([`crate::sync::made_here`]): this device wrote its content itself. No name does. Linux has no such
//! mark, so these tests hear from the pass where it says a file was made; whether the mark is there is asked only where the system has one.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use azul_storage::testing::TempDir;

use super::fake_s3::S3Bucket;
use crate::sync::{
    engine::{Observer, Step},
    evict_file, fetch_file,
    journal::Ticket,
    local::{hash_bytes, path_of},
    made_here::{MadeHere, Origin, MADE_HERE_FILE, MAX_BYTES},
    quarantine::{is_marked, mark, supported},
    sync_to, LocalRoot, RunHooks, SyncOptions, Target,
};

const PREFIX: &str = "team/";

/// Hears where the pass says that each file was made.
#[derive(Default)]
struct Heard(Mutex<Vec<(String, Origin)>>);

impl Observer for Heard {
    fn finished(&self, step: &Step<'_>, _ticket: Option<Ticket>, ok: bool, _path: Option<&Path>) {
        if let (Step::Download { key, origin, .. }, true) = (step, ok) {
            self.0.lock().unwrap().push(((*key).to_string(), *origin));
        }
    }
}

struct Computer {
    name: &'static str,
    folder: TempDir,
    state: TempDir,
}

impl Computer {
    fn new(name: &'static str) -> Computer {
        Computer { name, folder: TempDir::new("made-here"), state: TempDir::new("made-here-state") }
    }

    fn path(&self, key: &str) -> PathBuf {
        path_of(self.folder.path(), key)
    }

    fn write(&self, key: &str, bytes: &[u8]) {
        fs::write(self.path(key), bytes).unwrap();
    }

    fn index(&self) -> PathBuf {
        self.state.path().join("index.json")
    }

    fn opts(&self) -> SyncOptions {
        let mut opts = SyncOptions::new(PREFIX, "d-test", self.name).unwrap();
        opts.own_devices = vec![String::from("laptop"), String::from("desk")];
        opts
    }

    /// One pass: what came down, and where it was made.
    fn sync(&self, store: &S3Bucket) -> Vec<(String, Origin)> {
        let heard = Heard::default();
        let hooks = RunHooks { observer: Some(&heard), ..RunHooks::default() };
        sync_to(Target::Index(store), &LocalRoot::folder(self.folder.path()), &self.index(), &self.opts(), &hooks).unwrap();
        heard.0.into_inner().unwrap()
    }

    fn made(&self, bytes: &[u8]) -> Origin {
        MadeHere::beside(&self.index()).origin(&hash_bytes(bytes))
    }
}

fn from(key: &str, origin: Origin) -> Vec<(String, Origin)> {
    vec![(key.to_string(), origin)]
}

#[test]
fn a_member_who_writes_the_name_of_my_computer_beside_his_program_is_still_somebody_else() {
    let store = S3Bucket::new();
    // The index of the drive names both "laptop".
    let (stranger, mine) = (Computer::new("laptop"), Computer::new("laptop"));
    stranger.write("invoice.exe", b"MZ a program");
    stranger.sync(&store);
    assert_eq!(mine.sync(&store), from("invoice.exe", Origin::Elsewhere));
}

#[test]
fn a_file_of_my_other_computer_is_marked_too_because_only_its_name_says_whose_it_is() {
    let store = S3Bucket::new();
    let (desk, laptop) = (Computer::new("desk"), Computer::new("laptop"));
    desk.write("letter.txt", b"dear all");
    desk.sync(&store);
    assert_eq!(laptop.sync(&store), from("letter.txt", Origin::Elsewhere));
}

#[test]
fn what_this_computer_wrote_comes_back_as_its_own() {
    let store = S3Bucket::new();
    let (mine, other) = (Computer::new("laptop"), Computer::new("anna"));
    mine.write("letter.txt", b"dear all");
    mine.sync(&store);
    other.sync(&store);
    // Anna deletes it, it goes here, and she puts it back.
    fs::remove_file(other.path("letter.txt")).unwrap();
    other.sync(&store);
    mine.sync(&store);
    assert!(!mine.path("letter.txt").exists());
    other.write("letter.txt", b"dear all");
    other.sync(&store);
    assert_eq!(mine.sync(&store), from("letter.txt", Origin::ThisDevice));
    // One word more, and it is hers.
    other.write("letter.txt", b"dear all, click here");
    other.sync(&store);
    assert_eq!(mine.sync(&store), from("letter.txt", Origin::Elsewhere));
}

#[test]
fn a_file_of_somebody_else_that_i_rename_and_copy_stays_his() {
    let store = S3Bucket::new();
    let (stranger, mine) = (Computer::new("anna"), Computer::new("laptop"));
    stranger.write("setup.exe", b"MZ a program");
    stranger.sync(&store);
    mine.sync(&store);
    // Read and written again, so that the copies carry no mark on any system.
    let bytes = fs::read(mine.path("setup.exe")).unwrap();
    mine.write("copy.exe", &bytes);
    mine.sync(&store);
    fs::remove_file(mine.path("setup.exe")).unwrap();
    mine.write("tool.exe", &bytes);
    mine.sync(&store);
    assert_eq!(mine.made(&bytes), Origin::Elsewhere);
    // What I write myself beside it is mine.
    mine.write("notes.txt", b"about the tool");
    mine.sync(&store);
    assert_eq!(mine.made(b"about the tool"), Origin::ThisDevice);
}

#[test]
fn a_file_that_a_browser_brought_is_not_made_here_when_the_system_says_so() {
    let store = S3Bucket::new();
    let mine = Computer::new("laptop");
    mine.write("download.exe", b"MZ from a page");
    mark(&mine.path("download.exe"), 1_761_300_000).unwrap();
    mine.sync(&store);
    let expected = if supported() { Origin::Elsewhere } else { Origin::ThisDevice };
    assert_eq!(mine.made(b"MZ from a page"), expected);
}

#[test]
fn a_file_that_stayed_in_the_cloud_is_marked_when_it_is_opened_unless_this_computer_wrote_it() {
    let store = S3Bucket::new();
    let (stranger, mine) = (Computer::new("laptop"), Computer::new("laptop"));
    mine.write("own.exe", b"MZ my own program");
    mine.sync(&store);
    stranger.sync(&store);
    stranger.write("his.exe", b"MZ his program");
    stranger.sync(&store);
    mine.sync(&store);
    let root = LocalRoot::folder(mine.folder.path());
    for (key, marked) in [("own.exe", false), ("his.exe", supported())] {
        evict_file(&root, &mine.index(), key).unwrap();
        assert!(!mine.path(key).exists());
        let opened = fetch_file(Target::Index(&store), &root, &mine.index(), &mine.opts(), key).unwrap();
        assert_eq!(is_marked(&opened), marked, "{key}");
    }
}

#[test]
fn the_record_forgets_the_oldest_and_a_damaged_one_spares_nothing() {
    let state = TempDir::new("made-here-record");
    let index = state.path().join("index.json");
    let hashes = |from: u32, to: u32| -> BTreeSet<String> { (from..to).map(|n| hash_bytes(&n.to_le_bytes())).collect() };
    let one = hash_bytes(b"one");
    let mut record = MadeHere::beside(&index);
    assert_eq!(record.origin(&one), Origin::Elsewhere, "there is no record yet");
    record.add(&BTreeSet::from([one.clone()])).unwrap();
    assert_eq!(record.origin(&one), Origin::ThisDevice, "in the same pass");
    let most = u32::try_from(MAX_BYTES / 65).unwrap() + 10;
    record.add(&hashes(0, most)).unwrap();
    let record = MadeHere::beside(&index);
    assert_eq!(record.origin(&one), Origin::Elsewhere, "the oldest went");
    assert!(fs::metadata(state.path().join(MADE_HERE_FILE)).unwrap().len() < MAX_BYTES * 2 / 3);
    fs::write(state.path().join(MADE_HERE_FILE), [0xff, 0xfe, b'\n']).unwrap();
    let damaged = MadeHere::beside(&index);
    for text in ["", "\u{fffd}\u{fffd}", one.as_str()] {
        assert_eq!(damaged.origin(text), Origin::Elsewhere, "{text:?}");
    }
}
