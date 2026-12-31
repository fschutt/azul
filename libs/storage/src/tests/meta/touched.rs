//! Which files a change touches, as the index says it before it writes.

use std::sync::{Arc, Mutex};

use crate::meta::{
    keys,
    merge::keep_both,
    shard::SHARD_ABOVE,
    touched::{FilesOfChange, HearsFiles},
    Change, MemoryBucket, MetaRepo, TestSealer,
};

type Repo = MetaRepo<MemoryBucket, TestSealer>;

/// The changes that an index has said, the newest one last.
#[derive(Default)]
pub(super) struct Heard(Mutex<Vec<FilesOfChange>>);

impl HearsFiles for Heard {
    fn hear(&self, change: FilesOfChange) {
        self.0.lock().unwrap().push(change);
    }
}

impl Heard {
    pub(super) fn all(&self) -> Vec<FilesOfChange> {
        self.0.lock().unwrap().clone()
    }

    fn newest(&self) -> FilesOfChange {
        self.all().pop().expect("the index has said a change")
    }
}

/// The files of a change: the path, and the text before and after.
fn rows(change: &FilesOfChange) -> Vec<(&str, Option<&str>, Option<&str>)> {
    change
        .files
        .iter()
        .map(|file| {
            (
                file.path.as_str(),
                text(file.was.as_ref()),
                text(file.now.as_ref()),
            )
        })
        .collect()
}

fn text(pointer: Option<&Vec<u8>>) -> Option<&str> {
    pointer.map(|text| std::str::from_utf8(text).unwrap())
}

fn sealer() -> TestSealer {
    TestSealer::new([23; 32])
}

fn put(repo: &mut Repo, path: &str, text: &str) -> Change {
    Change::Put {
        path: path.to_string(),
        id: repo.write_blob(text.as_bytes()),
    }
}

fn commit(repo: &mut Repo, changes: &[Change]) {
    repo.commit(changes, "a change", &mut keep_both).unwrap();
}

/// The phone takes `docs/b.txt` away and adds `c.txt`. In the moment before its head arrives the laptop writes `a.txt`. The phone makes its change anew on
/// top of that, and then `a.txt` is no file that the phone has touched.
#[test]
fn a_change_is_compared_with_the_state_that_it_is_written_on() {
    let bucket = MemoryBucket::new();
    let mut laptop = Repo::create(bucket.clone(), sealer(), "dev-laptop", "Laptop").unwrap();
    let both = [
        put(&mut laptop, "a.txt", "a1"),
        put(&mut laptop, "docs/b.txt", "b1"),
    ];
    commit(&mut laptop, &both);
    let first = laptop.head();
    let heard = Arc::new(Heard::default());
    let phone = Repo::open(bucket.clone(), sealer(), "dev-phone", "Phone").unwrap();
    let mut phone = phone.telling(Arc::<Heard>::clone(&heard));
    bucket.before_next_replace(keys::MANIFEST, move || {
        let change = put(&mut laptop, "a.txt", "a2");
        commit(&mut laptop, &[change]);
    });
    let gone = Change::Delete {
        path: String::from("docs/b.txt"),
    };
    let new = put(&mut phone, "c.txt", "c1");
    commit(&mut phone, &[gone, new]);

    let said = heard.all();
    assert_eq!(said.len(), 2, "once for each try");
    assert_eq!((said[0].before, said[0].there_were), (first, 2));
    let newest = &said[1];
    assert_ne!(newest.before, first);
    assert_eq!((Some(newest.after), newest.there_were), (phone.head(), 2));
    assert_eq!(
        rows(newest),
        [
            ("c.txt", None, Some("c1")),
            ("docs/b.txt", Some("b1"), None)
        ]
    );
}

/// The folder `.azlin` at the root is the drive's own. A person may have another folder with that name, for example in a copy of a drive.
#[test]
fn the_drives_own_folder_holds_no_files_of_anybody() {
    let heard = Arc::new(Heard::default());
    let laptop = Repo::create(MemoryBucket::new(), sealer(), "dev-laptop", "Laptop").unwrap();
    let mut laptop = laptop.telling(Arc::<Heard>::clone(&heard));
    let paths = [
        ".azlin/policy.toml",
        ".azlin/sync/record.json",
        "copy/.azlin/policy.toml",
        "a.txt",
    ];
    let changes = paths.map(|path| put(&mut laptop, path, "text"));
    commit(&mut laptop, &changes);
    let said = heard.newest();
    let touched: Vec<&str> = said.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        touched,
        [
            ".azlin/sync/record.json",
            "a.txt",
            "copy/.azlin/policy.toml"
        ]
    );
    assert_eq!((said.before, said.there_were), (None, 0));

    let change = put(&mut laptop, ".azlin/policy.toml", "another text");
    commit(&mut laptop, &[change]);
    let said = heard.newest();
    assert_eq!((said.files.len(), said.there_were), (0, 3));
}

/// A folder with very many files lies in shards, which are folders that nobody sees.
#[test]
fn a_file_in_a_huge_folder_has_its_own_path() {
    let heard = Arc::new(Heard::default());
    let laptop = Repo::create(MemoryBucket::new(), sealer(), "dev-laptop", "Laptop").unwrap();
    let mut laptop = laptop.telling(Arc::<Heard>::clone(&heard));
    let many = SHARD_ABOVE + 1;
    let photos: Vec<Change> = (0..many)
        .map(|n| put(&mut laptop, &format!("photos/{n}.jpg"), "photo"))
        .collect();
    commit(&mut laptop, &photos);
    let change = put(&mut laptop, "photos/7.jpg", "a better photo");
    commit(&mut laptop, &[change]);
    let said = heard.newest();
    assert_eq!(said.there_were, many as u64);
    assert_eq!(
        rows(&said),
        [("photos/7.jpg", Some("photo"), Some("a better photo"))]
    );
}
