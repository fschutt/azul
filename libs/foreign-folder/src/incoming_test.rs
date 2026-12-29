use std::fs;

use super::*;
use crate::{
    carried::Layout,
    hostile::{write, Bed},
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn files() -> Vec<String> {
    let object = format!("objects/{}/{}", &COMMIT[..2], &COMMIT[2..]);
    ["HEAD", "config", "hooks/post-update", "objects/info/alternates", "packed-refs", "refs/heads/main", object.as_str()].map(String::from).to_vec()
}

/// Somebody gets the files of a repository one after the other, in any order. In no order does git find settings of the drive in the end.
#[test]
fn single_files_never_make_a_repository_with_foreign_settings() {
    let (bed, files) = (Bed::new(), files());
    // the second one has our first line, which everybody can write
    let configs = ["of the drive".to_string(), format!("{}\tfsmonitor = touch started\n", Layout::default().text())];
    let cases = ["design", "proj/.git"].iter().flat_map(|folder| configs.iter().map(move |config| (folder, config)));
    for (number, (folder, config)) in cases.enumerate() {
        for first in 0..files.len() {
            for step in [1, 2, 3] {
                let top = bed.path().join(format!("{number}-{first}-{step}")).join(folder);
                if step == 2 {
                    // the person made the folders before
                    fs::create_dir_all(top.join("objects/01")).unwrap();
                    fs::create_dir_all(top.join("refs/heads")).unwrap();
                }
                // 7 files: each step goes through all of them
                for turn in 0..files.len() {
                    let file = top.join(&files[(first + turn * step) % files.len()]);
                    if can_come(&file).is_ok() {
                        fs::create_dir_all(file.parent().unwrap()).unwrap();
                        fs::write(&file, if file.ends_with("config") { config.as_str() } else { "of the drive" }).unwrap();
                    }
                }
                let has = |part: &str| top.join(part).exists();
                let is_repository = has("HEAD") && has("objects") && has("refs");
                let is_hostile = has("config") || has("hooks") || has("objects/info/alternates");
                assert!(!(is_repository && is_hostile), "{folder}, from {first} in steps of {step}");
            }
        }
    }
}

/// A copy that was stopped has written it, right before `HEAD`.
#[test]
fn beside_our_own_config_the_head_comes_and_beside_a_link_to_one_it_does_not() {
    let bed = Bed::new();
    write(&bed.path(), "design/config", &Layout::default().text());
    assert_eq!(can_come(&bed.path().join("design/HEAD")), Ok(()));
    #[cfg(unix)]
    {
        fs::create_dir(bed.path().join("linked")).unwrap();
        std::os::unix::fs::symlink("../design/config", bed.path().join("linked/config")).unwrap();
        assert_eq!(can_come(&bed.path().join("linked/HEAD")), Err(Stays::LiesHere("config".into())));
    }
}

#[test]
fn data_comes_to_a_repository_of_the_person_and_other_files_come_everywhere() {
    let bed = Bed::new();
    bed.git(&bed.path(), &["init", "-q", "--bare", "plans.git"]);
    let plans = bed.path().join("plans.git");
    assert_eq!(can_come(&plans.join("refs/heads/next")), Ok(()));
    for settings in ["config", "hooks/update", "info/attributes"] {
        assert_eq!(can_come(&plans.join(settings)), Err(Stays::Settings), "{settings}");
    }
    write(&bed.path(), "notes/HEAD", "a file of that name");
    assert_eq!(can_come(&bed.path().join("notes/config")), Err(Stays::Settings), "it needs two empty folders to be a repository");
    for file in ["notes/a.txt", "new/folder/hooks/a", "config"] {
        assert_eq!(can_come(&bed.path().join(file)), Ok(()), "{file}");
    }
}

#[test]
fn the_index_belongs_to_a_checkout_only() {
    let ways: BTreeSet<String> = ["proj/.git/index", "proj/.git/config", "plans/HEAD", "plans/objects", "plans/refs", "plans/index", "proj/index"].map(String::from).into();
    let all = Repositories::with_checkouts(&ways);
    let is_brought = |key: &str| all.what_of(key, Content::Unread).map(|(_, what)| matches!(what, Carried::Brought(_)));
    assert_eq!(is_brought("proj/.git/index"), Some(true));
    assert_eq!(is_brought("plans/index"), Some(false));
    assert_eq!(is_brought("proj/index"), None);
    assert_eq!((folder_of_link("proj/.git"), folder_of_link("plans.git")), (Some("proj"), None));
    assert!(all.refused("proj/.git/index", Content::Start(b"#!/bin/sh\ntouch x")).is_some());
}
