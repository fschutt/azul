//! The library file and what is written over it. No window.

use super::*;

fn music() -> Music {
    Music::new(RefAny::new(()), AppArgs::default())
}

fn put(key: &str, result: Result<(), String>) -> FileOutcome {
    FileOutcome::Put { key: key.to_string(), result }
}

/// The tracks that are gone, the dates and the ids that the playlists name are in this file alone: a scan does not bring them back.
#[test]
fn a_damaged_library_is_beside_its_place_before_a_scan_writes_a_new_one() {
    let damaged = br#"{"tracks":[{"id":"a","path":"/x.mp3"}"#.to_vec();
    let mut s = music();
    let (library, jobs) = s.library_read(Found::of(Ok(Some(damaged.clone()))));
    assert!(library.tracks.is_empty());
    let aside = String::from("music/library-damaged.json");
    assert_eq!(jobs, [FileJob::PutNew { key: aside.clone(), bytes: damaged }]);
    assert!(s.library_jobs().is_empty(), "it is not beside its place yet");

    s.library_kept(&put(&aside, Err(String::from("the disk is full"))));
    assert!(s.library_jobs().is_empty(), "it could not be put there");
    s.library_kept(&put(&aside, Ok(())));
    assert!(matches!(&s.library_jobs()[..], [FileJob::Put { key, .. }] if key == "music/library.json"));
}

#[test]
fn a_library_the_disk_did_not_give_is_not_written_over() {
    let mut s = music();
    let (_, jobs) = s.library_read(Found::of(Err(String::from("the disk is away"))));
    assert!(jobs.is_empty());
    s.status.clear();
    assert!(s.library_jobs().is_empty());
    assert!(!s.status.is_empty(), "the person hears that nothing was saved");
}

#[test]
fn a_library_that_was_read_and_a_first_one_are_saved() {
    let whole = Library { folder: String::from("/music"), ..Library::default() };
    for (read, expected) in [(Ok(Some(whole.to_json().into_bytes())), whole.clone()), (Ok(None), Library::default())] {
        let mut s = music();
        let (library, jobs) = s.library_read(Found::of(read));
        assert!(jobs.is_empty());
        s.set_library(library);
        assert_eq!(s.library_jobs(), [FileJob::Put { key: String::from("music/library.json"), bytes: expected.to_json().into_bytes() }]);
    }
}
