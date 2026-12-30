//! Anna and Ben have one drive in a folder that a sync program carries between their computers. Each worked without a
//! connection, and then the folder of one comes to lie in the folder of the other, while the program is open there.

use std::collections::BTreeMap;

use super::{MetaRepo, RepoOptions, MAIN};
use crate::{
    meta::{
        keys,
        merge::keep_both,
        tree::walk,
        wal::{Publish, RefUpdate},
        Bucket, Change, MemoryBucket, MetaError, Mode, TestSealer,
    },
    testing::TempDir,
};

type Repo = MetaRepo<MemoryBucket, TestSealer>;

fn key() -> TestSealer {
    TestSealer::new([7; 32])
}

fn add(repo: &mut Repo, path: &str) {
    let change = Change::Put { path: path.to_string(), id: repo.write_blob(path.as_bytes()) };
    repo.commit(&[change], "a change", &mut keep_both).unwrap();
}

fn files(repo: &Repo) -> Vec<String> {
    let root = repo.root().unwrap().unwrap();
    let all: BTreeMap<_, _> = walk(repo.objects(), &root).unwrap().into_iter().collect();
    all.into_iter().filter(|(_, (mode, _))| *mode == Mode::File).map(|(path, _)| path).collect()
}

/// The files of the index in `bucket`, as a device sees them that opens it for the first time.
fn files_in(bucket: &MemoryBucket) -> Vec<String> {
    files(&Repo::open(bucket.clone(), key(), "new", "New").unwrap())
}

fn manifest(bucket: &MemoryBucket) -> Vec<u8> {
    bucket.read(keys::MANIFEST).unwrap().unwrap().0
}

/// The files of `from` come to lie in `to`, and where both have one, that of `from` stays.
fn carry(from: &MemoryBucket, to: &MemoryBucket) {
    for (at, bytes) in from.objects() {
        to.overwrite(&at, &bytes);
    }
}

/// What Ben's computer does while it has no connection.
#[derive(Debug, Clone, Copy)]
enum Ben {
    /// He adds three files, and his program writes a checkpoint.
    Works,
    /// He adds no file. His program moves another branch three times and writes a checkpoint, so its index has higher numbers
    /// than Anna's and an older state of the files.
    AddsNoFile,
}

/// Anna's program with "letter.txt", which Ben's index does not know, and Ben's folder.
fn apart(ben_does: Ben, options: &RepoOptions) -> (Repo, MemoryBucket, MemoryBucket) {
    let (hers, his) = (MemoryBucket::new(), MemoryBucket::new());
    let mut anna = Repo::create_with(hers.clone(), key(), "a", "Anna", options).unwrap();
    add(&mut anna, "same.txt");
    carry(&hers, &his);
    let mut ben = Repo::open(his.clone(), key(), "b", "Ben").unwrap();
    add(&mut anna, "letter.txt");
    for n in 1..=3 {
        match ben_does {
            Ben::Works => add(&mut ben, &format!("plan {n}.txt")),
            Ben::AddsNoFile => {
                let update = |old: Option<String>| Publish {
                    pack: None,
                    updates: vec![RefUpdate {
                        name: String::from("refs/heads/other"),
                        old,
                        new: Some(n.to_string()),
                    }],
                    message: String::from("another branch"),
                };
                let store = ben.store_mut();
                store.publish(|state| Ok(Some(update(state.refs.get("refs/heads/other").cloned())))).unwrap();
            }
        }
    }
    ben.store_mut().checkpoint().unwrap();
    (anna, hers, his)
}

fn of_both(ben_did: Ben) -> Vec<String> {
    let names: &[&str] = match ben_did {
        Ben::Works => &["letter.txt", "plan 1.txt", "plan 2.txt", "plan 3.txt", "same.txt"],
        Ben::AddsNoFile => &["letter.txt", "same.txt"],
    };
    names.iter().map(ToString::to_string).collect()
}

fn lazy() -> RepoOptions {
    RepoOptions { lazy: true, ..RepoOptions::default() }
}

/// Whatever Anna's program does first with the index of Ben, "letter.txt" is in the list for both afterwards.
#[test]
fn a_folder_that_syncs_while_the_program_is_open_loses_no_file() {
    for ben_does in [Ben::Works, Ben::AddsNoFile] {
        for options in [RepoOptions::default(), lazy()] {
            let what = format!("{ben_does:?}, lazy: {}", options.lazy);

            // It polls.
            let (mut anna, hers, his) = apart(ben_does, &options);
            carry(&his, &hers);
            assert!(anna.pull().unwrap(), "{what}");
            assert_eq!(files_in(&hers), of_both(ben_does), "{what}");
            let done = manifest(&hers);
            assert!(!anna.pull().unwrap(), "{what}");
            assert_eq!(manifest(&hers), done, "{what}");
            anna.fetch_all().unwrap();
            assert_eq!(files(&anna), of_both(ben_does), "{what}");
            // The index goes back to Ben's computer, and his program reads on.
            carry(&hers, &his);
            let mut ben = Repo::open(his.clone(), key(), "b", "Ben").unwrap();
            add(&mut ben, "zebra.txt");
            assert_eq!(files_in(&his).len(), of_both(ben_does).len() + 1, "{what}");

            // It adds a file.
            let (mut anna, hers, his) = apart(ben_does, &options);
            carry(&his, &hers);
            add(&mut anna, "zebra.txt");
            let mut want = of_both(ben_does);
            want.push(String::from("zebra.txt"));
            assert_eq!(files_in(&hers), want, "{what}");
        }
    }
}

/// The same for a change that is written straight on top of the head of the index.
#[cfg(feature = "encryption")]
#[test]
fn a_change_of_the_index_goes_on_top_of_what_both_did() {
    use crate::encrypted::{Content, Expect, IndexChange, IndexEntry};
    for ben_does in [Ben::Works, Ben::AddsNoFile] {
        for options in [RepoOptions::default(), lazy()] {
            let (mut anna, hers, his) = apart(ben_does, &options);
            carry(&his, &hers);
            let folder = IndexChange::Put {
                path: String::from("photos/"),
                entry: IndexEntry { size: 0, modified: None, content: Content::Folder },
                expect: Expect::Absent,
            };
            anna.apply_index(&[folder]).unwrap();
            assert_eq!(files_in(&hers), of_both(ben_does), "{ben_does:?}, lazy: {}", options.lazy);
            assert!(anna.ensure_folder("photos", false).unwrap().is_some());

            // A change that is refused brings the index of both to this device, too.
            let (mut anna, hers, his) = apart(ben_does, &options);
            carry(&his, &hers);
            let gone = IndexChange::Remove { path: String::from("nowhere.txt"), expect: Expect::Present };
            assert!(matches!(anna.apply_index(&[gone]), Err(MetaError::Conflict { .. })));
            assert_eq!(files_in(&hers), of_both(ben_does), "{ben_does:?}, lazy: {}", options.lazy);
        }
    }
}

/// The program was closed while the folder came: its copy on the disk says which head it was at.
#[test]
fn a_folder_that_synced_while_the_program_was_closed_loses_no_file() {
    for lazy in [false, true] {
        let dir = TempDir::new("meta-apart-closed");
        let options = RepoOptions { cache_dir: Some(dir.path().to_path_buf()), lazy, ..RepoOptions::default() };
        let (anna, hers, his) = apart(Ben::Works, &options);
        drop(anna);
        carry(&his, &hers);
        let mut anna = Repo::open_with(hers.clone(), key(), "a", "Anna", &options).unwrap();
        anna.fetch_all().unwrap();
        assert_eq!(files(&anna), of_both(Ben::Works), "lazy: {lazy}");
        assert_eq!(files_in(&hers), of_both(Ben::Works), "lazy: {lazy}");
    }
}

/// Another device that shares the bucket wrote a checkpoint: its head goes on from Anna's, and her poll writes nothing.
#[test]
fn an_index_that_goes_on_is_read_and_left_as_it_is() {
    for options in [RepoOptions::default(), lazy()] {
        let bucket = MemoryBucket::new();
        let mut anna = Repo::create_with(bucket.clone(), key(), "a", "Anna", &options).unwrap();
        add(&mut anna, "same.txt");
        let mut ben = Repo::open(bucket.clone(), key(), "b", "Ben").unwrap();
        for n in 1..=3 {
            add(&mut ben, &format!("plan {n}.txt"));
        }
        ben.store_mut().checkpoint().unwrap();
        let before = manifest(&bucket);
        assert!(anna.pull().unwrap(), "lazy: {}", options.lazy);
        assert_eq!(anna.head(), ben.head(), "lazy: {}", options.lazy);
        assert_eq!(manifest(&bucket), before, "lazy: {}", options.lazy);
    }
}

/// The objects that only Anna's index named were cleared away. Her open program keeps the state it has and says so every time; it does not
/// take the index without her file as if nothing had happened. A program that starts then opens the index that is there.
#[test]
fn an_index_that_cannot_be_joined_is_said_and_not_taken() {
    let dir = TempDir::new("meta-apart-gone");
    let options = RepoOptions { cache_dir: Some(dir.path().to_path_buf()), ..RepoOptions::default() };
    let (mut anna, hers, his) = apart(Ben::Works, &options);
    carry(&his, &hers);
    for (at, _) in hers.objects() {
        if his.read(&at).unwrap().is_none() {
            hers.remove(&at).unwrap();
        }
    }
    let there = manifest(&hers);
    let head = anna.head();
    for _ in 0..2 {
        assert!(matches!(anna.pull(), Err(MetaError::MissingObject { .. })));
        assert_eq!((anna.head(), files(&anna)), (head, of_both(Ben::AddsNoFile)));
    }
    assert_eq!(manifest(&hers), there);
    drop(anna);
    let anna = Repo::open_with(hers.clone(), key(), "a", "Anna", &options).unwrap();
    assert_eq!(files(&anna), files_in(&hers));
    assert_eq!(anna.store().state().refs.get(MAIN), anna.head().map(|head| head.to_hex()).as_ref());
}
