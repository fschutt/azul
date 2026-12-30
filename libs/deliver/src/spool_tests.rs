//! The spool: whole files only, the usage, and the sweep.

use azlin_drop::handover::{ack_file, ask_file, err_file, sealed_file};

use crate::{
    disk::free_bytes,
    spool::{Spool, SpoolError, MAX_ACK_BYTES},
    testdir::TestDir,
};

const A: &str = "0123456789abcdef0123456789abcdef";
const B: &str = "fedcba9876543210fedcba9876543210";
const ASK: &[u8] = b"the question to the storage";

#[test]
fn a_sealed_file_is_written_whole_under_its_final_name() {
    let dir = TestDir::new("s-write");
    let folder = dir.join("spool");
    assert!(Spool::open(&folder).is_err(), "it is not there, and opening it makes none");
    let spool = Spool::open_or_make(&folder).unwrap();
    spool.write_sealed(A, ASK, b"sealed bytes").unwrap();
    assert!(spool.has_sealed(A) && !spool.has_sealed(B));
    assert_eq!(spool.read_sealed(A, 100).unwrap(), b"sealed bytes");
    assert!(matches!(spool.read_sealed(A, 5), Err(SpoolError::TooLarge)));
    assert!(matches!(spool.read_sealed(B, 100), Err(SpoolError::Missing)));
    assert_eq!(spool.read_ask(A).unwrap(), ASK);
    assert!(matches!(spool.read_ask(B), Err(SpoolError::Missing)));
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec![ask_file(A), sealed_file(A)], "no temp file is left");
}

#[test]
fn the_usage_counts_sealed_files_and_acks_and_nothing_else() {
    let dir = TestDir::new("s-usage");
    let spool = Spool::open(dir.path()).unwrap();
    spool.write_sealed(A, ASK, &[0u8; 100]).unwrap();
    spool.write_sealed(B, ASK, &[0u8; 50]).unwrap();
    std::fs::write(dir.join(&ack_file(A)), "{}").unwrap();
    std::fs::write(dir.join(&err_file(B)), "{}").unwrap();
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    std::fs::write(dir.join("short.azx"), "x").unwrap();
    let usage = spool.usage();
    assert_eq!(
        (usage.files, usage.bytes, usage.acks, usage.capped),
        (2, 150, 1, false)
    );
    assert_eq!(spool.acked_names(), vec![A.to_string()]);
}

#[test]
fn remove_all_takes_the_four_files_and_a_missing_one_is_fine() {
    let dir = TestDir::new("s-remove");
    let spool = Spool::open(dir.path()).unwrap();
    spool.write_sealed(A, ASK, b"x").unwrap();
    std::fs::write(dir.join(&ack_file(A)), "{}").unwrap();
    spool.write_note(A, "{}").unwrap();
    spool.remove_all(A);
    spool.remove_all(B);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_ack_is_read_with_a_cap_and_a_missing_one_is_none() {
    let dir = TestDir::new("s-ack");
    let spool = Spool::open(dir.path()).unwrap();
    assert_eq!(spool.read_ack(A).unwrap(), None);
    std::fs::write(dir.join(&ack_file(A)), "an ack").unwrap();
    assert_eq!(spool.read_ack(A).unwrap().unwrap(), b"an ack");
    std::fs::write(dir.join(&ack_file(A)), vec![b'x'; usize::try_from(MAX_ACK_BYTES).unwrap() + 1]).unwrap();
    assert!(matches!(spool.read_ack(A), Err(SpoolError::TooLarge)));
    spool.remove_ack(A);
    assert_eq!(spool.read_ack(A).unwrap(), None);
}

#[test]
fn old_temp_files_are_swept_and_young_ones_are_not() {
    let dir = TestDir::new("s-sweep");
    let spool = Spool::open(dir.path()).unwrap();
    std::fs::write(dir.join(".tmp-old"), "x").unwrap();
    std::fs::write(dir.join("keep.txt"), "x").unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    spool.sweep_temp(now, 86_400);
    assert!(
        dir.join(".tmp-old").exists(),
        "a young temp file may be one that is being written"
    );
    spool.sweep_temp(now + 2 * 86_400, 86_400);
    assert!(!dir.join(".tmp-old").exists());
    assert!(dir.join("keep.txt").exists());
}

#[cfg(unix)]
#[test]
fn the_free_space_of_a_disk_is_known_and_a_missing_path_is_not() {
    let dir = TestDir::new("s-disk");
    assert!(free_bytes(dir.path()).is_some_and(|b| b > 0));
    assert_eq!(free_bytes(&dir.join("nope/none")), None);
}

/// The sealed files that have no ack are the work of the sync side.
#[test]
fn a_file_waits_until_it_has_an_ack() {
    let dir = TestDir::new("s-waiting");
    let spool = Spool::open(dir.path()).unwrap();
    spool.write_sealed(B, ASK, b"b").unwrap();
    spool.write_sealed(A, ASK, b"a").unwrap();
    assert_eq!(spool.waiting(), vec![A.to_string(), B.to_string()]);
    spool.write_ack(A, b"{}").unwrap();
    assert_eq!(spool.waiting(), vec![B.to_string()]);
    assert!(!spool.has_note(B));
    spool.write_note(B, "{}").unwrap();
    assert!(spool.has_note(B));
    spool.remove_note(B);
    assert!(!spool.has_note(B));
    spool.remove_ack(A);
    assert_eq!(spool.waiting().len(), 2);
}

/// What the other side of the folder can put there, once somebody took that side over. Each test plants it and looks at a file
/// beside the spool, which stands for a file that only this side may read or write.
#[cfg(unix)]
mod planted {
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    use azlin_drop::handover::{ack_file, ask_file, err_file, sealed_file};

    use super::{A, ASK, B};
    use crate::{
        spool::{Spool, SpoolError},
        testdir::TestDir,
    };

    const OWN: &str = "only for this side";

    struct World {
        dir: TestDir,
        spool: Spool,
        own: PathBuf,
    }

    fn world(name: &str) -> World {
        let dir = TestDir::new(name);
        let own = dir.join("own");
        fs::write(&own, OWN).unwrap();
        let spool = Spool::open_or_make(&dir.join("spool")).unwrap();
        World { dir, spool, own }
    }

    impl World {
        fn at(&self, file: &str) -> PathBuf {
            self.dir.join("spool").join(file)
        }

        fn is_plain(&self, file: &str) -> bool {
            fs::symlink_metadata(self.at(file)).is_ok_and(|meta| meta.is_file())
        }

        fn own_is_as_it_was(&self) -> bool {
            fs::read_to_string(&self.own).is_ok_and(|text| text == OWN)
        }
    }

    #[test]
    fn a_link_is_replaced_by_the_new_file_and_never_written_through() {
        let w = world("s-through");
        for file in [ask_file(A), sealed_file(A), ack_file(A), err_file(A)] {
            symlink(&w.own, w.at(&file)).unwrap();
        }
        w.spool.write_note(A, "{}").unwrap();
        assert!(w.own_is_as_it_was(), "the note went through the link");
        w.spool.write_ack(A, b"{}").unwrap();
        w.spool.write_sealed(A, ASK, b"sealed").unwrap();
        assert!(w.own_is_as_it_was());
        for file in [ask_file(A), sealed_file(A), ack_file(A), err_file(A)] {
            assert!(w.is_plain(&file), "{file} is still the link");
        }
        assert_eq!(w.spool.read_sealed(A, 100).unwrap(), b"sealed");
    }

    /// The name of the temp file could be guessed: it held the name of the message. A file that waits under it with a second
    /// name keeps the second name, so the other side could change a sealed file after it was written.
    #[test]
    fn nothing_that_waits_under_a_guessed_name_becomes_the_sealed_file() {
        let w = world("s-guessed");
        fs::write(w.at(&format!(".tmp-{A}")), "of the other side").unwrap();
        fs::hard_link(w.at(&format!(".tmp-{A}")), w.at("second-name")).unwrap();
        w.spool.write_sealed(A, ASK, b"sealed").unwrap();
        fs::write(w.at("second-name"), "changed").unwrap();
        assert_eq!(w.spool.read_sealed(A, 100).unwrap(), b"sealed");
        symlink(&w.own, w.at(&format!(".tmp-{B}"))).unwrap();
        w.spool.write_sealed(B, ASK, b"sealed").unwrap();
        assert!(w.own_is_as_it_was());
    }

    #[test]
    fn a_link_is_no_sealed_file_and_is_not_read() {
        let w = world("s-read");
        for file in [ask_file(A), sealed_file(A), ack_file(A), err_file(A)] {
            symlink(&w.own, w.at(&file)).unwrap();
        }
        assert!(!w.spool.has_sealed(A) && w.spool.sealed(A).is_none());
        assert!(matches!(w.spool.read_ask(A), Err(SpoolError::NoFile)));
        assert!(matches!(w.spool.read_sealed(A, 100), Err(SpoolError::NoFile)));
        assert!(matches!(w.spool.read_ack(A), Err(SpoolError::NoFile)));
        assert_eq!(w.spool.note_code(A), None);
    }

    /// An ack that is a link to nothing: the deliver side sees it, cannot read it and removes it, and the sync side does its
    /// work again. A look through the link finds nothing there, and the message waits for ever.
    #[test]
    fn a_link_to_nothing_in_the_place_of_an_ack_is_seen_and_goes_away() {
        let w = world("s-dangling");
        w.spool.write_sealed(A, ASK, b"sealed").unwrap();
        symlink(w.dir.join("nothing"), w.at(&ack_file(A))).unwrap();
        assert_eq!(w.spool.acked_names(), vec![A.to_string()]);
        assert!(w.spool.ack_age(A, u64::MAX).is_some(), "the age of the link itself");
        w.spool.remove_all(A);
        assert_eq!(fs::read_dir(w.dir.join("spool")).unwrap().count(), 0);
    }

    #[test]
    fn the_folder_stays_the_one_that_was_opened() {
        let w = world("s-moved");
        fs::rename(w.dir.join("spool"), w.dir.join("moved")).unwrap();
        fs::create_dir(w.dir.join("elsewhere")).unwrap();
        symlink(w.dir.join("elsewhere"), w.dir.join("spool")).unwrap();
        w.spool.write_sealed(A, ASK, b"sealed").unwrap();
        assert_eq!(fs::read_dir(w.dir.join("elsewhere")).unwrap().count(), 0);
        assert!(w.dir.join("moved").join(sealed_file(A)).exists());
    }
}
