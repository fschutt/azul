use super::*;

/// A new root with a link that leaves it, as an earlier job could have left one.
fn root(name: &str) -> (PathBuf, OwnedFd) {
    let folder = std::env::temp_dir().join(format!("azci-jail-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("root/there")).unwrap();
    fs::create_dir_all(folder.join("outside")).unwrap();
    fs::write(folder.join("outside/file"), "of the machine").unwrap();
    let root = fs::canonicalize(folder.join("root")).unwrap();
    std::os::unix::fs::symlink(root.parent().unwrap().join("outside"), root.join("link")).unwrap();
    std::os::unix::fs::symlink("../outside/file", root.join("file")).unwrap();
    std::os::unix::fs::symlink("there", root.join("inner")).unwrap();
    std::os::unix::fs::symlink("there/new", root.join("empty")).unwrap();
    let fd = handle(libc::AT_FDCWD, &root, NO_LINKS).unwrap();
    (root, fd)
}

#[test]
fn a_place_is_made_below_the_root() {
    let (folder, fd) = root("made");
    assert!(is_folder(&place(&fd, "/home/runner/work", true).unwrap()).unwrap());
    assert!(!is_folder(&place(&fd, "/etc/one", false).unwrap()).unwrap());
    assert!(folder.join("home/runner/work").is_dir() && folder.join("etc/one").is_file());
    // what is there stays as it is, and is refused when it is of the other kind
    place(&fd, "/there", true).unwrap();
    assert!(place(&fd, "/there", false).is_err());
    assert!(place(&fd, "/etc/one", true).is_err());
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn no_link_and_no_way_up_leads_a_place_out_of_the_root() {
    let (folder, fd) = root("link");
    for (to, is) in [("/link", true), ("/link/new", true), ("/link/new", false), ("/file", false), ("/link/file", false), ("/inner", true), ("/inner", false), ("/inner/new", false), ("/empty", false), ("/empty", true)] {
        assert!(place(&fd, to, is).is_err(), "{to}");
    }
    for to in ["", "/", "/..", "/there/../../outside", "/./there"] {
        assert!(place(&fd, to, true).is_err(), "{to:?}");
    }
    let outside = folder.parent().unwrap().join("outside");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1, "nothing was made there");
    assert_eq!(fs::read_dir(folder.join("there")).unwrap().count(), 0, "nothing was made behind a link that stays in the box");
    assert_eq!(fs::read_to_string(outside.join("file")).unwrap(), "of the machine");
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn a_handle_is_never_one_of_a_link() {
    let (folder, _fd) = root("handle");
    assert!(handle(libc::AT_FDCWD, &folder.join("link"), NO_LINKS).is_err());
    assert!(handle(libc::AT_FDCWD, &folder.join("link/file"), NO_LINKS).is_err());
    assert!(handle(libc::AT_FDCWD, &folder.join("there"), NO_LINKS).is_ok());
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn a_mount_shows_the_folder_below_and_never_the_whole_or_what_a_link_names() {
    let (folder, fd) = root("source");
    for how in [How::Write, How::Read, How::Over] {
        let of = |below: &str| source(&Mount { from: folder.clone(), below: PathBuf::from(below), to: "/there".to_string(), how, upper: PathBuf::new() });
        let there = fs::canonicalize(folder.join("there")).unwrap();
        assert_eq!(fs::read_link(by_handle(&of("there").unwrap())).unwrap(), there, "{how:?}");
        assert_eq!(fs::read_link(by_handle(&of("").unwrap())).unwrap(), fs::read_link(by_handle(&fd)).unwrap(), "{how:?}");
        for below in ["link", "link/file", "file", "inner", "../outside", "nothing"] {
            assert!(of(below).is_err(), "{how:?} {below}");
        }
    }
    fs::remove_dir_all(folder.parent().unwrap()).unwrap();
}

#[test]
fn a_path_that_reads_as_an_option_makes_no_layers() {
    let good = Path::new("/a/upper");
    for bad in ["/a,b", "/a:b", "/a\\b", "/a\"b", "relative"] {
        let why = overlay("/nowhere", &[PathBuf::from(bad)], good).unwrap_err();
        assert!(why.contains("such a path cannot be in a box"), "{why}");
        assert!(overlay("/nowhere", &[PathBuf::from("/a")], Path::new(bad)).unwrap_err().contains("such a path"), "{bad}");
    }
}
