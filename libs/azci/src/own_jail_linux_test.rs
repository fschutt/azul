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
fn a_file_is_opened_by_no_link_and_a_pipe_keeps_nobody_waiting() {
    let (folder, _fd) = root("opened");
    let mut text = String::new();
    opened(&folder.parent().unwrap().join("outside/file")).unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "of the machine");
    for link in ["file", "link/file"] {
        assert!(opened(&folder.join(link)).is_err(), "{link}");
    }
    let pipe = folder.join("there/pipe");
    // SAFETY: the name lives until the call returns.
    assert_eq!(unsafe { libc::mkfifo(words(pipe.as_os_str().as_bytes()).unwrap().as_ptr(), 0o600) }, 0);
    assert!(!opened(&pipe).unwrap().metadata().unwrap().is_file());
    // a second name is one of the same file
    let (file, second) = (opened(&folder.parent().unwrap().join("outside/file")).unwrap(), folder.join("there/second"));
    second_name(&file, &second).unwrap();
    assert_eq!(fs::read_to_string(&second).unwrap(), "of the machine");
    assert!(second_name(&file, &second).is_err(), "the name is taken");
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
