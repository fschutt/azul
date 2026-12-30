use std::os::unix::fs::MetadataExt;

use super::*;
use crate::testdir::TestDir;

#[test]
fn a_folder_that_somebody_swaps_is_not_written_through() {
    let dir = TestDir::new("restore-swapped");
    let (path, victim) = (dir.join("live.azdrive-restore"), dir.join("victim"));
    fs::create_dir(&victim).unwrap();
    let mut work = Beside::make(path.clone(), "test").unwrap();
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o700);
    // The owner of the folder around it moves ours away and leaves a link in its place.
    fs::rename(&path, dir.join("moved")).unwrap();
    std::os::unix::fs::symlink(&victim, &path).unwrap();
    if work.handle.is_none() {
        return; // only Linux reaches a folder through its handle
    }
    new_file(&work.base.join("x")).unwrap();
    assert!(dir.join("moved/x").is_file() && fs::read_dir(&victim).unwrap().next().is_none());
    assert_eq!(work.rename(&dir.join("live"), "test").unwrap_err().code, "replaced");
    drop(work);
    assert!(victim.is_dir() && fs::symlink_metadata(&path).unwrap().is_symlink(), "what is not ours stays");
}

#[test]
fn a_link_that_waits_at_the_place_is_no_folder_of_ours() {
    let dir = TestDir::new("restore-waiting");
    std::os::unix::fs::symlink(dir.join(""), dir.join("work")).unwrap();
    assert!(Beside::make(dir.join("work"), "test").is_err());
}

#[test]
fn owners_follow_their_names() {
    let there: BTreeMap<u32, String> = [(33, "www-data"), (1001, "shop"), (1002, "gone\u{1b}[2J")].map(|(n, s)| (n, s.to_string())).into();
    let here: BTreeMap<u32, String> = [(33, "www-data"), (1005, "shop"), (1002, "other")].map(|(n, s)| (n, s.to_string())).into();
    let (numbers, unknown) = renumber(&there, &here);
    assert_eq!(numbers, HashMap::from([(33, 33), (1001, 1005)]));
    assert_eq!(unknown, ["gone?[2J"], "it is said, and it steers no terminal");
}

/// The new folder could not take its place, and the old one cannot go back: the owner is told where his folder is now.
#[test]
fn an_old_folder_that_cannot_go_back_is_named_with_its_new_place() {
    let dir = TestDir::new("restore-back");
    let (old, target) = (dir.join("www.before-1"), dir.join("www"));
    fs::create_dir(&old).unwrap();
    let failure = || Failure::new(exit::IO, "io", "the disk is full");
    assert_eq!(back(&old, &target, failure()), failure());
    assert!(target.is_dir() && !old.exists(), "it is back, and there is nothing to tell");
    let told = back(&old, &target, failure());
    assert!(told.message.starts_with("the disk is full. ") && told.message.contains("www.before-1 now"), "{}", told.message);
    assert_eq!((told.exit, told.code.as_str()), (exit::IO, "io"));
}

/// OS-19: a disk without links, a FAT stick for example. The restore said "ok" and left them out.
#[test]
fn a_restore_that_could_not_make_a_link_is_not_ok() {
    let dir = TestDir::new("restore-no-links");
    let link = Entry { link: Some(Name(b"index.html".to_vec())), ..Entry::new(Name(b"home".to_vec()), Kind::Link) };
    let mut lacks = Lacks::default();
    make_links(&[link], &Places::new(&dir.join(""), &[], Hooks::Beside), &How::default(), &mut lacks, |_, _| Err(io::ErrorKind::Unsupported.into()));
    assert_eq!(lacks.links_missing, ["home"]);
    let said = what_is_missing(Commands::Done, &[], &lacks.links_missing).expect("the restore ends with code 3");
    assert!(said.contains("1 link(s) could not be made") && said.contains("home"), "{said}");
    assert_eq!(what_is_missing(Commands::Done, &[], &[]), None);
}
