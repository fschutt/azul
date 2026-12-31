//! What a computer has sealed comes back. The closed file and the folder are the test's own, and no server is asked.

use std::path::PathBuf;

use azlin_client::first::AccountNumber;
use azlin_keys::strong::KeyBundle;
use azlin_seams::{DeviceId, OsEntropy};

use super::*;
use crate::devices::closed_file::{ClosedFile, Counts, Of};

const OF: Of = Of {
    account: AccountNumber::from_bytes([3; 16]),
    device: DeviceId::from_bytes([9; 16]),
};

struct Bed {
    all: PathBuf,
    anna: KeyBundle,
}

impl Bed {
    fn new(test: &str) -> Bed {
        let name = format!("azlin-closed-back-{test}-{}", std::process::id());
        let all = std::env::temp_dir().join(name);
        std::fs::create_dir_all(all.join("back")).unwrap();
        Bed {
            all,
            anna: KeyBundle::generate(&mut OsEntropy).unwrap(),
        }
    }

    fn keys(&self) -> StrongKeys {
        StrongKeys::from_bundle(&self.anna).unwrap()
    }

    fn seals(&self, place: &str, key: &str, content: &str) {
        let to = self.keys().public().unwrap().kem;
        let mut closed = ClosedFile::open(&self.all.join("closed"), to, OF).unwrap();
        let name = Named {
            place: place.to_string(),
            key: key.to_string(),
        };
        let mut content = content.as_bytes();
        closed.takes(&name, Counts::Yes, &mut content).unwrap();
    }

    fn brings_back(&self, keys: StrongKeys) -> BroughtBack {
        let mut sealed = Sealed::open(&self.all.join("closed"), OF, vec![keys]).unwrap();
        let into = Root::open(&self.all.join("back")).unwrap();
        gives_back(&mut sealed, &into, &|_| Ok(())).unwrap()
    }

    fn reads(&self, key: &str) -> Option<String> {
        std::fs::read_to_string(self.all.join("back").join(key)).ok()
    }

    /// Every file in the folder.
    fn files(&self) -> Vec<String> {
        let back = self.all.join("back");
        let (mut open, mut files) = (vec![back.clone()], Vec::new());
        while let Some(dir) = open.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    let key = path.strip_prefix(&back).unwrap();
                    files.push(key.to_str().unwrap().replace('\\', "/"));
                }
            }
        }
        files.sort();
        files
    }
}

/// Anna has written a new `draft.txt` meanwhile. RED when it is written over, when the old one is lost, and when each try brings one more copy.
#[test]
fn a_draft_comes_back_beside_the_new_one() {
    let bed = Bed::new("beside");
    bed.seals("Drive", "letters/draft.txt", "the old one");
    bed.seals("Drive", "letters/empty", "");
    std::fs::create_dir_all(bed.all.join("back/Drive/letters")).unwrap();
    std::fs::write(bed.all.join("back/Drive/letters/draft.txt"), "a new one").unwrap();
    for _ in 0..2 {
        let back = bed.brings_back(bed.keys());
        assert_eq!(
            back,
            BroughtBack {
                files: 2,
                not_yet: 0
            }
        );
        let new = bed.reads("Drive/letters/draft.txt");
        assert_eq!(new.as_deref(), Some("a new one"));
        let old = bed.reads("Drive/letters/draft (2).txt");
        assert_eq!(old.as_deref(), Some("the old one"));
        assert_eq!(bed.files().len(), 3);
    }
    std::fs::remove_dir_all(&bed.all).unwrap();
}

/// Whoever had the laptop has made a closed file of his own. RED when one of his files lands outside the folder, or where git or the sync obeys it.
#[test]
fn a_name_that_a_stranger_chose_leads_nowhere() {
    let bed = Bed::new("stranger");
    bed.seals("..", "../evil.txt", "1");
    bed.seals("Drive", "/etc/evil.txt", "2");
    bed.seals("Drive", "work/.git/hooks/post-checkout", "3");
    bed.seals(".azlin", "sync/root-id", "4");
    let back = bed.brings_back(bed.keys());
    assert_eq!(
        back,
        BroughtBack {
            files: 4,
            not_yet: 0
        }
    );
    let files = bed.files();
    assert_eq!(files.len(), 4, "{files:?}");
    let odd = files.iter().filter(|name| name.starts_with("Other names/"));
    assert_eq!(odd.count(), 2, "{files:?}");
    let hook = bed.reads("Drive/work/_.git/hooks/post-checkout");
    assert_eq!(hook.as_deref(), Some("3"));
    assert_eq!(bed.reads("_.azlin/sync/root-id").as_deref(), Some("4"));
    let beside = std::fs::read_dir(&bed.all).unwrap();
    assert_eq!(beside.count(), 2, "only the closed file and the folder");
    std::fs::remove_dir_all(&bed.all).unwrap();
}

/// Bob used the laptop before. RED when his key counts as Anna's, and when the closed file is taken for empty: then it would be deleted.
#[test]
fn what_does_not_open_is_not_yet_back() {
    let bed = Bed::new("bob");
    bed.seals("Drive", "draft.txt", "hers");
    let bob = KeyBundle::generate(&mut OsEntropy).unwrap();
    let back = bed.brings_back(StrongKeys::from_bundle(&bob).unwrap());
    assert_eq!(
        back,
        BroughtBack {
            files: 0,
            not_yet: 1
        }
    );
    assert_eq!(bed.files(), Vec::<String>::new());
    std::fs::remove_dir_all(&bed.all).unwrap();
}

#[test]
fn a_number_stands_before_the_ending() {
    assert_eq!(numbered("a/draft.txt", 1), "a/draft.txt");
    assert_eq!(numbered("a/draft.txt", 2), "a/draft (2).txt");
    assert_eq!(numbered("a.b/draft", 3), "a.b/draft (3)");
    assert_eq!(numbered("a/.profile", 2), "a/.profile (2)");
}
