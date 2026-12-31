use super::scratch_page;

/// Another account of the computer cannot know the name before, and cannot read the page.
#[test]
fn a_page_for_chrome_has_a_new_name_each_time_and_goes_away() {
    let folder = tempfile::tempdir().unwrap();
    let first = scratch_page(folder.path(), "<p>one</p>").unwrap();
    let second = scratch_page(folder.path(), "<p>two</p>").unwrap();
    assert_ne!(first.path(), second.path());
    assert_eq!(std::fs::read_to_string(first.path()).unwrap(), "<p>one</p>");
    assert_eq!(first.path().extension().unwrap(), "html");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(first.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }
    drop((first, second));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}
