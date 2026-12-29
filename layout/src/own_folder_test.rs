use super::*;

/// A folder for one test, removed at its end.
fn base() -> NewFolder {
    NewFolder::in_temp("azul-own-folder-test-").expect("a new folder")
}

#[cfg(unix)]
fn mode(folder: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(folder).expect("the folder").mode() & 0o777
}

#[test]
fn a_private_folder_is_made_with_the_folders_above_it_and_taken_again() {
    let base = base();
    let folder = base.path().join("a/b");
    private(&folder).expect("made");
    fs::write(folder.join("file"), "kept").expect("a file");
    private(&folder).expect("taken again");
    assert_eq!(
        fs::read_to_string(folder.join("file")).expect("the file"),
        "kept"
    );
    #[cfg(unix)]
    assert_eq!(mode(&folder), 0o700);
}

#[cfg(unix)]
#[test]
fn a_folder_of_this_user_that_others_could_open_is_closed() {
    use std::os::unix::fs::PermissionsExt;
    let base = base();
    let folder = base.path().join("open");
    fs::create_dir(&folder).expect("a folder");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).expect("its mode");
    private(&folder).expect("taken");
    assert_eq!(mode(&folder), 0o700);
}

#[cfg(unix)]
#[test]
fn a_link_is_refused_and_the_folder_behind_it_stays_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let base = base();
    let (behind, link) = (base.path().join("behind"), base.path().join("link"));
    fs::create_dir(&behind).expect("a folder");
    fs::set_permissions(&behind, fs::Permissions::from_mode(0o755)).expect("its mode");
    std::os::unix::fs::symlink(&behind, &link).expect("a link");
    assert!(matches!(private(&link), Err(Refused::NoFolder(at)) if at == link));
    assert_eq!(mode(&behind), 0o755);
}

#[test]
fn a_file_with_the_name_of_the_folder_is_refused() {
    let base = base();
    let file = base.path().join("file");
    fs::write(&file, "text").expect("a file");
    assert!(matches!(private(&file), Err(Refused::NoFolder(at)) if at == file));
    assert_eq!(fs::read_to_string(&file).expect("the file"), "text");
}

#[cfg(unix)]
#[test]
fn the_folder_of_another_user_is_refused() {
    let system = Path::new("/usr");
    // SAFETY: `geteuid` takes no argument and has no error.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!(
            "this test runs as root, who owns {}: it judges nothing",
            system.display()
        );
        return;
    }
    let refused = take(system).expect_err("the folder of root");
    assert_eq!(refused.to_string(), "/usr belongs to another user");
    assert_eq!(
        io::Error::from(refused).kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn a_cache_needs_the_cache_folder_of_the_user() {
    let base = base();
    let folder = cache_in(Some(base.path()), "lift").expect("made");
    assert_eq!(folder, base.path().join("azul-lift"));
    assert!(folder.is_dir());
    assert!(matches!(
        cache_in(None, "lift"),
        Err(Refused::NoCacheFolder)
    ));
}

#[test]
fn a_new_folder_has_a_name_of_its_own_and_goes_at_the_end() {
    let base = base();
    let one = NewFolder::below(base.path(), "x-").expect("made");
    let two = NewFolder::below(base.path(), "x-").expect("made");
    assert_ne!(one.path(), two.path());
    let at = one.path().to_path_buf();
    fs::write(at.join("file"), "text").expect("a file");
    #[cfg(unix)]
    assert_eq!(mode(&at), 0o700);
    drop(one);
    assert!(!at.exists());
    let kept = two.keep();
    assert!(kept.is_dir());
}
