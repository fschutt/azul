use super::*;
use crate::scratch::Scratch;

#[test]
fn the_need_comes_from_the_last_run_then_from_the_line() {
    let store = Scratch::new(std::env::temp_dir().join(format!("azci-mac-room-{}", std::process::id())));
    std::fs::create_dir_all(&*store).unwrap();
    assert_eq!(need(&store, "a/b build", None), Need { megabytes: LEAST_MB, from: From::Unmeasured });
    assert_eq!(need(&store, "a/b build", Some(3000)), Need { megabytes: 3000, from: From::Line });
    note(&store, "a/b build", 4000).unwrap();
    note(&store, "a/b other", 1).unwrap();
    assert_eq!(need(&store, "a/b build", None), Need { megabytes: 5000, from: From::LastRun });
    assert_eq!(need(&store, "a/b other", None).megabytes, LEAST_MB);
    assert_eq!(need(&store, "a/b build", Some(3000)).from, From::LastRun, "the line is the most for every job of the repository");
}

#[test]
fn a_job_starts_with_the_room_that_it_needs_and_is_held_to_what_is_there() {
    let small = Limits::small();
    let need = Need { megabytes: 3000, from: From::Line };
    assert_eq!(need.fits_in(FLOOR_MB + 3000, small).unwrap().disk, 3000);
    assert_eq!(need.fits_in(FLOOR_MB + 90_000, small).unwrap(), small);
    let why = need.fits_in(FLOOR_MB + 2999, small).unwrap_err();
    assert_eq!(why, NoBox::NoRoom { free: FLOOR_MB + 2999, needs: 3000, from: From::Line, stays: FLOOR_MB });
    assert!(why.to_string().contains("3000 MB (native.disk of azci.json)"), "{why}");
    assert!(need.fits_in(0, small).is_err());
}
