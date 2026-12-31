//! One folder of a computer that erases itself. Everything lies in a folder of the test, and no sync runs.

use std::path::PathBuf;

use azlin_client::first::AccountNumber;
use azlin_keys::strong::{KeyBundle, StrongKeys};
use azlin_seams::{DeviceId, OsEntropy};
use azul_crypto::hash::blake3_256;

use super::*;
use crate::{
    devices::closed_file::{Next, Of, Sealed},
    sync::root::write_marker,
};

const OF: Of = Of {
    account: AccountNumber::from_bytes([3; 16]),
    device: DeviceId::from_bytes([9; 16]),
};

/// A synced folder, and what its sync keeps.
pub(in crate::devices) struct Bed {
    pub(in crate::devices) all: PathBuf,
    pub(in crate::devices) root: PathBuf,
    pub(in crate::devices) state: PathBuf,
}

impl Bed {
    pub(in crate::devices) fn new(test: &str) -> Bed {
        let name = format!("azlin-sweep-{test}-{}", std::process::id());
        let all = std::env::temp_dir().join(name);
        let bed = Bed {
            root: all.join("Drive"),
            state: all.join("sync"),
            all,
        };
        std::fs::create_dir_all(&bed.root).unwrap();
        std::fs::create_dir_all(&bed.state).unwrap();
        write_marker(&bed.root).unwrap();
        bed
    }

    pub(in crate::devices) fn file(&self, key: &str, content: &str) {
        let path = self.root.join(key);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    pub(in crate::devices) fn there(&self, key: &str) -> bool {
        std::fs::symlink_metadata(self.root.join(key)).is_ok()
    }

    /// The sync has sent these files as they are now.
    pub(in crate::devices) fn syncs(&self, keys: &[&str]) {
        let tree = Root::open(&self.root).unwrap();
        let mut index = LocalIndex::new(&self.root, "", "");
        // Long after the files were written, so none of them counts as written in the same moment.
        index.scanned_at_ns = u64::MAX;
        index.root_id = read_marker(&self.root).map(|marker| marker.id);
        for key in keys {
            let (above, name) = key.rsplit_once('/').unwrap_or(("", key));
            let st = tree.dir_existing(above).unwrap().lstat(name).unwrap();
            let bytes = std::fs::read(self.root.join(key)).unwrap();
            let known = BaseEntry {
                hash: hex(&blake3_256(&bytes)),
                size: st.size,
                mtime_ns: st.mtime_ns,
                ctime_ns: st.ctime_ns,
                ino: st.ino,
                dev: st.dev,
                ..BaseEntry::default()
            };
            index.files.insert((*key).to_string(), known);
        }
        index.save(&self.state.join(INDEX_FILE)).unwrap();
    }

    fn opens(&self) -> Folder {
        let kept = self.all.join("base-0.json");
        opens((self.root.as_path(), "Drive"), Some(&self.state), &kept).unwrap()
    }

    fn sweep(&self) -> Box<Sweep> {
        match self.opens() {
            Folder::Goes(sweep) => sweep,
            Folder::IsShownAgain | Folder::NotThere => panic!("the folder is there"),
        }
    }

    fn closed(&self, anna: &StrongKeys) -> ClosedFile {
        let path = self.all.join("closed");
        ClosedFile::open(&path, anna.public().unwrap().kem, OF).unwrap()
    }

    pub(in crate::devices) fn ends(self) {
        std::fs::remove_dir_all(&self.all).unwrap();
    }
}

fn person() -> StrongKeys {
    StrongKeys::from_bundle(&KeyBundle::generate(&mut OsEntropy).unwrap()).unwrap()
}

/// Where the files in the closed file were.
fn names(bed: &Bed, anna: StrongKeys) -> Vec<String> {
    let mut sealed = Sealed::open(&bed.all.join("closed"), OF, vec![anna]).unwrap();
    let mut names = Vec::new();
    loop {
        match sealed.next().unwrap() {
            Next::File(name) => names.push(format!("{}/{}", name.place, name.key)),
            Next::Months(_) | Next::NotOpened => panic!("only files"),
            Next::End => {
                names.sort();
                return names;
            }
        }
    }
}

/// RED when a file goes that the storage does not have and that is not in the closed file either, and when a file goes before the person has read
/// anything.
#[test]
fn what_the_storage_has_goes_and_the_rest_is_sealed_first() {
    let bed = Bed::new("both");
    bed.file("sent.txt", "sent");
    bed.file("letters/changed.txt", "old");
    bed.syncs(&["sent.txt", "letters/changed.txt"]);
    bed.file("letters/changed.txt", "a longer one");
    bed.file("letters/draft.txt", "only here");
    bed.file("copy of sent.txt", "sent");
    bed.file(".DS_Store", "windows of the Finder");
    std::fs::write(bed.all.join("neighbour.txt"), "of somebody else").unwrap();
    let anna = person();

    let sweep = bed.sweep();
    let mut closed = bed.closed(&anna);
    assert_eq!(sweep.goes(Pass::Seals, Some(&mut closed)), 0);
    assert_eq!(closed.files(), 2, "nobody misses .DS_Store");
    for (key, stays) in [
        ("sent.txt", true),
        ("copy of sent.txt", true),
        ("letters/changed.txt", false),
        ("letters/draft.txt", false),
        (".DS_Store", false),
    ] {
        assert_eq!(bed.there(key), stays, "{key} after the first pass");
    }

    bed.file("saved since.txt", "an editor was still open");
    assert_eq!(sweep.goes(Pass::Deletes, Some(&mut closed)), 0);
    assert_eq!(std::fs::read_dir(&bed.root).unwrap().count(), 0);
    assert!(bed.all.join("neighbour.txt").exists());
    drop(closed);
    let sealed = [
        "Drive/.DS_Store",
        "Drive/letters/changed.txt",
        "Drive/letters/draft.txt",
        "Drive/saved since.txt",
    ];
    assert_eq!(names(&bed, anna), sealed);
    bed.ends();
}

/// A computer that never had the key of its person cannot seal. RED when it deletes what exists only there.
#[test]
fn without_a_key_only_what_the_storage_has_goes() {
    let bed = Bed::new("no-key");
    bed.file("sent.txt", "sent");
    bed.syncs(&["sent.txt"]);
    bed.file("draft.txt", "only here");
    let sweep = bed.sweep();
    assert_eq!(sweep.goes(Pass::Seals, None), 1);
    assert_eq!(sweep.goes(Pass::Deletes, None), 1);
    assert!(!bed.there("sent.txt"));
    assert!(bed.there("draft.txt"));
    bed.ends();
}

/// A link can lead to every place of the computer. RED when a file goes to which it leads.
#[cfg(unix)]
#[test]
fn nobody_goes_through_a_link() {
    let bed = Bed::new("link");
    let others = bed.all.join("others");
    std::fs::create_dir_all(&others).unwrap();
    std::fs::write(others.join("theirs.txt"), "theirs").unwrap();
    bed.syncs(&[]);
    std::os::unix::fs::symlink(&others, bed.root.join("folder")).unwrap();
    std::os::unix::fs::symlink(others.join("theirs.txt"), bed.root.join("file")).unwrap();
    let anna = person();
    let mut closed = bed.closed(&anna);
    let left = bed.sweep().goes(Pass::Deletes, Some(&mut closed));
    assert_eq!(left, 2);
    assert_eq!(closed.files(), 0);
    assert!(others.join("theirs.txt").exists());
    assert!(bed.there("folder") && bed.there("file"));
    bed.ends();
}

/// Anna shows the same folder again on the laptop that she got back. RED when the sync still knows the old files there: it would take each one that is
/// gone for a file that she has deleted, and delete it on her other computers. And RED when erasing goes on in the new folder.
#[test]
fn the_sync_forgets_the_folder_before_the_first_file_goes() {
    let bed = Bed::new("forgets");
    bed.file("sent.txt", "sent");
    bed.file("later.txt", "later");
    bed.syncs(&["sent.txt", "later.txt"]);
    let sweep = bed.sweep();
    assert!(bed.there("sent.txt"));
    assert_eq!(LocalIndex::load(&bed.state.join(INDEX_FILE)).unwrap(), None);
    assert_eq!(read_marker(&bed.root), None);
    let kept = std::fs::read_dir(&bed.state).unwrap();
    let kept = kept.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    assert!(!kept.into_iter().any(|name| name.starts_with(INDEX_FILE)));
    // The power went off here. What the sync knew is still known to this one.
    drop(sweep);
    let sweep = bed.sweep();
    assert_eq!(sweep.base.files.len(), 2);

    write_marker(&bed.root).unwrap();
    assert_eq!(sweep.goes(Pass::Deletes, None), 0);
    assert!(bed.there("sent.txt") && bed.there("later.txt"));
    drop(sweep);
    assert!(matches!(bed.opens(), Folder::IsShownAgain));
    bed.ends();
}
