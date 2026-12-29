use super::*;
use crate::scratch::{write_exe, Held, Scratch};

fn store_in(name: &str) -> Held<Store> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-kept-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    let root = path.canonicalize().unwrap();
    Held::new(Store { root: root.clone() }, Scratch::new(root))
}

/// A drive for the tests: a folder of this machine behind a script with the exit codes of `azdrive`. It has room for `most` files.
fn drive(store: &Store, most: usize) -> (Folder, std::path::PathBuf) {
    let held = store.root.join("drive");
    fs::create_dir_all(&held).unwrap();
    let exe = store.root.join("azdrive");
    let text = format!(
        "#!/bin/sh\nD='{}'\ncase \"$1\" in\nput) for a in \"$@\"; do [ \"$a\" = --plain ] && {{ echo plain >&2; exit 64; }}; done\n  [ \"$(find \"$D\" -type f | wc -l)\" -ge {most} ] && [ ! -e \"$D/$3\" ] && {{ echo 'the drive is full' >&2; exit 11; }}\n  mkdir -p \"$(dirname \"$D/$3\")\"; cp \"$2\" \"$D/$3\";;\nget) [ -e \"$D/$2\" ] || exit 66; cp \"$D/$2\" \"$3\";;\nrm) [ -e \"$D/$2\" ] || exit 66; rm \"$D/$2\";;\n*) exit 64;;\nesac\n",
        held.display()
    );
    write_exe(&exe, &text).unwrap();
    (Folder::Drive { program: vec![exe.display().to_string()], folder: "ci".to_string() }, held)
}

fn file(store: &Store, text: &str) -> std::path::PathBuf {
    let file = store.root.join("file");
    fs::write(&file, text).unwrap();
    file
}

fn age(store: &Store, name: &str, at: u64) {
    change(store, |notes| notes.iter_mut().filter(|note| note.name == name).for_each(|note| note.at = at)).unwrap();
}

#[test]
fn a_note_comes_back_as_it_was() {
    let note = Note { at: 5, bytes: 7, place: "drive:a b".to_string(), name: "x/y z".to_string() };
    assert_eq!(Note::parse(note.line().trim_end()), Some(note));
    assert_eq!(Note::parse("junk"), None);
}

#[test]
fn a_file_on_a_drive_is_never_sent_plain() {
    let store = store_in("sealed");
    let (place, held) = drive(&store, 9);
    put(&store, &place, "r/a.log", &file(&store, "a"), 1).unwrap();
    assert_eq!(fs::read_to_string(held.join("ci/r/a.log")).unwrap(), "a");
}

#[test]
fn a_full_drive_that_may_evict_loses_its_oldest_azci_file_and_status_says_so() {
    let store = store_in("evict");
    let (place, held) = drive(&store, 3);
    fs::create_dir_all(held.join("ci")).unwrap();
    fs::write(held.join("ci/of-a-person"), "x").unwrap();
    for (n, name) in ["r/1", "r/2"].iter().enumerate() {
        put(&store, &place, name, &file(&store, "log"), 3).unwrap();
        age(&store, name, 1000 + n as u64);
    }
    assert_eq!(full_line(&store), None);
    put(&store, &place, "r/3", &file(&store, "log"), 3).unwrap();
    let there = |name: &str| held.join("ci").join(name).exists();
    assert!(!there("r/1") && there("r/2") && there("r/3"), "the oldest went for the new one");
    assert!(there("of-a-person"), "a file that azci did not put there stays");
    assert!(full_line(&store).unwrap().contains("1 old files of azci went"));
    // nothing of azci is left to remove: the file stays here and the reason is said
    change(&store, Vec::clear).unwrap();
    assert!(put(&store, &place, "r/4", &file(&store, "log"), 3).unwrap_err().contains("drive:ci is full"));
    assert!(full_line(&store).unwrap().contains("stay on this machine"));
}

#[test]
fn a_file_that_can_never_fit_and_a_file_of_the_same_run_remove_nothing() {
    let store = store_in("spare");
    let (place, held) = drive(&store, 2);
    let run = crate::job::Code::from_value(5).unwrap();
    for name in ["r/old", &format!("{run}/build.log")] {
        put(&store, &place, name, &file(&store, "log"), 3).unwrap();
    }
    // larger than everything azci has there
    assert!(put(&store, &place, "r/huge", &file(&store, "x"), 1000).unwrap_err().contains("is full"));
    assert!(held.join("ci/r/old").exists());
    // the older file of another run goes, then nothing but files of this run is left
    put(&store, &place, &format!("{run}/test.log"), &file(&store, "log"), 3).unwrap();
    assert!(!held.join("ci/r/old").exists());
    assert!(put(&store, &place, &format!("{run}/pack.log"), &file(&store, "log"), 3).is_err());
    assert!(held.join(format!("ci/{run}/build.log")).exists() && held.join(format!("ci/{run}/test.log")).exists());
}

#[test]
fn a_drive_that_does_not_take_files_of_this_size_is_not_full() {
    let store = store_in("toolarge");
    let exe = store.root.join("azdrive");
    write_exe(&exe, "#!/bin/sh\necho 'azdrive: put: the drive does not take an object this large (code file-too-large)' >&2\nexit 11\n").unwrap();
    let place = Folder::Drive { program: vec![exe.display().to_string()], folder: "ci".to_string() };
    assert!(matches!(place.put_sealed("a", &file(&store, "x"), crate::step_place::Whose::Azci), Err(PutError::Other(_))));
    assert!(put(&store, &place, "a", &file(&store, "x"), 1).is_err());
    assert_eq!(full_line(&store), None);
}

#[test]
fn a_full_drive_that_must_keep_its_files_refuses_the_new_one() {
    let store = store_in("fail");
    fs::write(settings::file(&store), "[storage]\nwhen_full = \"fail\"\n").unwrap();
    let (place, held) = drive(&store, 1);
    put(&store, &place, "r/1", &file(&store, "log"), 3).unwrap();
    let why = put(&store, &place, "r/2", &file(&store, "log"), 3).unwrap_err();
    assert!(why.contains("drive:ci is full"), "{why}");
    assert!(held.join("ci/r/1").exists());
    assert!(full_line(&store).unwrap().starts_with("drive:ci was full at"));
}

#[test]
fn files_go_after_their_days_and_only_when_the_person_said_so() {
    let store = store_in("days");
    let place = Folder::Disk(store.root.join("place"));
    for name in ["r/old", "r/new"] {
        put(&store, &place, name, &file(&store, "x"), 1).unwrap();
    }
    age(&store, "r/old", 1000);
    assert_eq!(sweep(&store, now_ms()), Kept::default(), "without the setting everything stays");
    fs::write(settings::file(&store), "[storage]\nkeep_days = 30\n").unwrap();
    assert_eq!(sweep(&store, now_ms()), Kept { count: 1, bytes: 1 });
    assert!(!store.root.join("place/r/old").exists() && store.root.join("place/r/new").exists());
    assert_eq!(read(&store).len(), 1);
}
