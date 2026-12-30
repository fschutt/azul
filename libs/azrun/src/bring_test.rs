use super::*;
use crate::testkit::{network, Scratch};

#[test]
fn each_word_about_a_copy_is_read_as_it_was_written() {
    let why = "a sentence".to_string();
    for stands in [Brings::Copying, Brings::Done { files: 3 }, Brings::Refused { why: why.clone() }, Brings::Failed { why }] {
        assert_eq!(Brings::from_json(&stands.to_json()), Some(stands));
    }
    for bad in [json!({}), json!({ "brings": "done" }), json!({ "brings": "failed" }), json!({ "brings": "half" })] {
        assert_eq!(Brings::from_json(&bad), None, "{bad}");
    }
}

#[test]
fn the_disk_says_whose_files_a_site_has() {
    let scratch = Scratch::new("stands");
    let home = scratch.path();
    let ask = |from: u8| stands(home, &network(from), "blog.test");
    assert_eq!(ask(1), Ok(None), "it has no folder yet");
    fs::create_dir_all(home.join("mounts/blog.test/uploads/2026")).unwrap();
    assert_eq!(ask(1), Ok(None), "empty folders are no files");
    fs::write(home.join("mounts/blog.test").join(NOTE), format!("{}\n7\n", network(1))).unwrap();
    assert_eq!(ask(1), Ok(Some(Brings::Done { files: 7 })));
    assert_eq!(ask(2), Ok(None), "another network had none to give");
    fs::write(home.join("mounts/blog.test/uploads/2026/a.png"), "x").unwrap();
    assert!(matches!(ask(2), Ok(Some(Brings::Refused { .. }))));
    fs::write(home.join("mounts/blog.test").join(NOTE), format!("{}\n", network(1))).unwrap();
    assert!(ask(1).unwrap_err().contains("cannot be read"), "a note that is not whole is no answer");
}

#[test]
fn folders_go_and_a_file_that_came_meanwhile_stays() {
    let scratch = Scratch::new("empty");
    let folder = scratch.path().join("mounts");
    fs::create_dir_all(folder.join("a/b/c")).unwrap();
    remove_empty(&folder).unwrap();
    assert!(!folder.exists());
    remove_empty(&folder).unwrap();
    fs::create_dir_all(folder.join("a/b")).unwrap();
    fs::write(folder.join("a/x"), "came").unwrap();
    assert!(remove_empty(&folder).unwrap_err().contains("came while"));
    assert_eq!(fs::read_to_string(folder.join("a/x")).unwrap(), "came");
}

/// RED when the old app is stopped for a copy that the disk has no room for: the site would lose its app at every new try.
#[test]
fn what_comes_over_is_counted_before_anything_is_stopped() {
    let scratch = Scratch::new("source");
    let home = scratch.path();
    assert!(Source::of(home, "blog.test").unwrap().folders.is_empty(), "a site without an app");
    let site = home.join("mounts/blog.test");
    fs::create_dir_all(site.join("db/2026")).unwrap();
    fs::create_dir_all(site.join("cache@v4")).unwrap();
    fs::write(site.join("db/2026/a.png"), "12345").unwrap();
    fs::write(site.join("cache@v4/x"), "of one version").unwrap();
    std::os::unix::fs::symlink("a.png", site.join("db/2026/b.png")).unwrap();
    let source = Source::of(home, "blog.test").unwrap();
    assert_eq!((source.folders.as_slice(), source.bytes, source.files, source.skipped), ([site.join("db")].as_slice(), 5, 1, 1), "the link is named in the log");
    assert!(source.fits(home, |_| Some(KEEP_FREE + 5)).is_ok() && source.fits(home, |_| None).is_ok());
    assert!(source.fits(home, |_| Some(KEEP_FREE + 4)).unwrap_err().contains("no room"));
    let nothing = Source { folders: Vec::new(), bytes: 0, files: 0, skipped: 0 };
    assert!(nothing.fits(home, |_| Some(0)).is_ok(), "there is nothing to copy");
}
