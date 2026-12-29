use super::*;
use crate::{scratch::Scratch, step_read};

/// The pairs that a Mac takes for one name. Another disk may take fewer of them for one.
const PAIRS: [(&str, &str); 5] = [("AB", "Ab"), ("st", "\u{17f}t"), ("e\u{301}", "\u{e9}"), ("stra\u{df}e", "STRASSE"), ("\u{fb06}", "st")];

/// Whether the disk of the tests takes the two for one: it is asked with two folders.
fn are_one(bed: &Path, first: &str, second: &str) -> bool {
    let place = bed.join("asked");
    fs::create_dir_all(place.join(first)).unwrap();
    let one = place.join(second).exists();
    fs::remove_dir_all(&place).unwrap();
    one
}

/// Two entries that one folder could not hold on such a disk come from two folders.
fn from(bed: &Path, side: &str, name: &str, text: &str) -> Stands {
    let path = bed.join(side).join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    step_read::below(&bed.join(side), name).unwrap()
}

#[cfg(unix)]
fn link(bed: &Path, side: &str, name: &str, target: &str) -> Stands {
    let path = bed.join(side).join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, &path).unwrap();
    step_read::below(&bed.join(side), name).unwrap()
}

fn bed(name: &str) -> (Scratch, PathBuf) {
    let bed = Scratch::for_test(name);
    let to = bed.join("to");
    fs::create_dir(&to).unwrap();
    (bed, to)
}

/// Both names stand in the message, and what to do.
fn names_both(why: &str, first: &str, second: &str) {
    assert!(why.contains(&format!("{first:?}")) && why.contains(&format!("{second:?}")) && why.contains("\nNext: "), "{why}");
}

#[test]
fn a_second_file_in_the_place_of_the_first_is_refused_with_both_names() {
    for (number, (first, second)) in PAIRS.into_iter().enumerate() {
        let (bed, to) = bed(&format!("disk-names-files-{number}"));
        let mut fill = Fill::new(&to, Whose::Azci);
        fill.put(first, from(&bed, "one", first, "first"), Time::Now).unwrap();
        let put = fill.put(second, from(&bed, "two", second, "second"), Time::Now);
        if are_one(&bed, first, second) {
            names_both(&put.unwrap_err(), first, second);
        } else {
            put.unwrap();
            assert_eq!(fs::read_to_string(to.join(second)).unwrap(), "second");
        }
        assert_eq!(fs::read_to_string(to.join(first)).unwrap(), "first", "{first:?} is as it was");
    }
}

#[cfg(unix)]
#[test]
fn a_file_never_goes_through_a_link_that_the_list_brought_under_another_name() {
    for (number, (first, second)) in PAIRS.into_iter().enumerate() {
        let (bed, to) = bed(&format!("disk-names-link-{number}"));
        fs::create_dir(bed.join("home")).unwrap();
        fs::write(bed.join("home/x"), "of the person").unwrap();
        let mut fill = Fill::new(&to, Whose::Azci);
        fill.put(first, link(&bed, "one", first, "../home"), Time::Now).unwrap();
        for name in ["x", "new", "deep/new"].map(|name| format!("{second}/{name}")) {
            let put = fill.put(&name, from(&bed, "two", &name, "of a stranger"), Time::Now);
            if are_one(&bed, first, second) {
                names_both(&put.unwrap_err(), first, &name);
            } else {
                put.unwrap();
                assert_eq!(fs::read_to_string(to.join(&name)).unwrap(), "of a stranger");
            }
        }
        assert_eq!(fs::read_link(to.join(first)).unwrap(), Path::new("../home"), "a link stays a link");
        assert_eq!(step_read_names(&bed.join("home")), ["x"]);
        assert_eq!(fs::read_to_string(bed.join("home/x")).unwrap(), "of the person");
    }
}

#[cfg(unix)]
fn step_read_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[cfg(unix)]
#[test]
fn a_link_does_not_take_the_place_of_a_folder_with_files_of_the_list() {
    for (number, (first, second)) in PAIRS.into_iter().enumerate() {
        let (bed, to) = bed(&format!("disk-names-folder-{number}"));
        let mut fill = Fill::new(&to, Whose::Azci);
        let file = format!("{first}/deep/x");
        fill.put(&file, from(&bed, "one", &file, "first"), Time::Now).unwrap();
        let put = fill.put(second, link(&bed, "two", second, "../home"), Time::Now);
        if are_one(&bed, first, second) {
            names_both(&put.unwrap_err(), &file, second);
        } else {
            put.unwrap();
        }
        assert_eq!(fs::read_to_string(to.join(&file)).unwrap(), "first");
    }
}

#[test]
fn a_file_that_comes_to_others_is_told_the_one_whose_place_it_would_take() {
    for (number, (first, second)) in PAIRS.into_iter().enumerate() {
        let (bed, to) = bed(&format!("disk-names-new-{number}"));
        check_beside(&to.join(first)).unwrap();
        fs::write(to.join(first), "first").unwrap();
        check_beside(&to.join(first)).unwrap();
        let checked = check_beside(&to.join(second));
        if are_one(&bed, first, second) {
            names_both(&checked.unwrap_err(), first, second);
        } else {
            checked.unwrap();
        }
    }
}

#[test]
fn two_folders_that_are_one_hold_the_files_of_both() {
    let (bed, to) = bed("disk-names-merged");
    let mut fill = Fill::new(&to, Whose::Azci);
    for (side, name) in [("one", "AB/x"), ("two", "Ab/y")] {
        fill.put(name, from(&bed, side, name, name), Time::Now).unwrap();
    }
    for name in ["AB/x", "Ab/y"] {
        assert_eq!(fs::read_to_string(to.join(name)).unwrap(), name);
    }
}

#[test]
fn what_was_there_before_the_list_and_a_name_that_comes_twice_are_replaced() {
    let (bed, to) = bed("disk-names-again");
    fs::create_dir_all(to.join("was/deep")).unwrap();
    fs::write(to.join("was/deep/x"), "before").unwrap();
    fs::write(to.join("a"), "before").unwrap();
    let mut fill = Fill::new(&to, Whose::Azci);
    for (side, name) in [("one", "a"), ("two", "a"), ("one", "was"), ("two", "b/c"), ("three", "b/c")] {
        fill.put(name, from(&bed, side, name, side), Time::Now).unwrap();
    }
    for (name, side) in [("a", "two"), ("was", "one"), ("b/c", "three")] {
        assert_eq!(fs::read_to_string(to.join(name)).unwrap(), side, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_that_was_there_before_the_list_is_not_followed() {
    let (bed, to) = bed("disk-names-old-link");
    fs::create_dir(bed.join("home")).unwrap();
    std::os::unix::fs::symlink("../home", to.join("a")).unwrap();
    let mut fill = Fill::new(&to, Whose::Azci);
    let why = fill.put("a/x", from(&bed, "one", "a/x", "x"), Time::Now).unwrap_err();
    assert!(why.contains("a symbolic link or a file is where a folder belongs"), "{why}");
    assert!(step_read_names(&bed.join("home")).is_empty());
}

#[cfg(unix)]
#[test]
fn a_pipe_and_a_name_that_is_free_are_no_entries() {
    let (bed, to) = bed("disk-names-pipe");
    let pipe = std::ffi::CString::new(bed.join("pipe").to_str().unwrap()).unwrap();
    // SAFETY: a C string that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let mut fill = Fill::new(&to, Whose::Azci);
    for (name, wanted) in [("pipe", "is no file"), ("nothing", "it is not there")] {
        let why = fill.put(name, step_read::below(&bed, name).unwrap(), Time::Now).unwrap_err();
        assert!(why.contains(wanted), "{why}");
    }
    assert!(step_read_names(&to).is_empty());
}
