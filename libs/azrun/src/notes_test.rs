use super::*;
use crate::testkit::Scratch;

#[test]
fn a_full_folder_has_a_note_until_it_is_below_its_quota_again() {
    let scratch = Scratch::new("notes");
    let (uploads, cache) = (Notes::of(scratch.path(), "blog.test", "uploads"), Notes::of(scratch.path(), "blog.test", "cache"));
    assert!(!uploads.is_full());
    uploads.say_full(false).unwrap();
    for _ in 0..2 {
        uploads.say_full(true).unwrap();
        assert!(uploads.is_full() && !cache.is_full());
    }
    assert!(full_folder(scratch.path(), "blog.test").join("uploads").is_file(), "the app reads it there");
    for _ in 0..2 {
        uploads.say_full(false).unwrap();
        assert!(!uploads.is_full());
    }
}

#[test]
fn a_folder_keeps_its_mark_until_another_one_is_in_its_place() {
    let scratch = Scratch::new("notes");
    let (home, folder) = (scratch.path().join("home"), scratch.path().join("uploads"));
    let notes = Notes::of(&home, "blog.test", "uploads");
    let new_folder = || {
        fs::create_dir(&folder).unwrap();
        notes.mark(&folder).unwrap()
    };
    let first = new_folder();
    fs::write(folder.join("a"), "x").unwrap();
    assert_eq!(notes.mark(&folder).unwrap(), first, "what lies in it does not matter");
    let aside = scratch.path().join("aside");
    fs::rename(&folder, &aside).unwrap();
    assert_ne!(new_folder(), first, "the empty folder under a disk that is not mounted");
    fs::remove_dir(&folder).unwrap();
    fs::rename(&aside, &folder).unwrap();
    assert_eq!(notes.mark(&folder).unwrap(), first, "the disk is back");
    assert_ne!(Notes::of(&scratch.path().join("other-home"), "blog.test", "uploads").mark(&folder).unwrap(), first);
    fs::write(home.join("notes/blog.test/number/uploads"), "").unwrap();
    let again = notes.mark(&folder).unwrap();
    assert!(again != first && notes.mark(&folder).unwrap() == again, "a number that was cut short is made anew");
    assert!(notes.mark(&scratch.path().join("none")).is_err());
}

#[test]
fn calls_at_the_same_moment_agree_on_the_number() {
    let scratch = Scratch::new("notes");
    let notes = Notes::of(scratch.path(), "blog.test", "uploads");
    let marks: Vec<String> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..8).map(|_| scope.spawn(|| notes.mark(scratch.path()).unwrap())).collect();
        calls.into_iter().map(|call| call.join().unwrap()).collect()
    });
    assert!(marks.iter().all(|mark| *mark == marks[0]), "{marks:?}");
}
