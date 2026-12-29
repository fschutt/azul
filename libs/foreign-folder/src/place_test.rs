use std::fs;

use super::*;
use crate::hostile::{write, Bed};

fn kind(at: &Path) -> Kind {
    around(at).unwrap_or_else(|why| panic!("{}: {why}", at.display())).kind
}

#[test]
fn the_nearest_folder_with_a_repository_counts() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("src/deep/a", "")]);
    for below in ["", "src", "src/deep", ".git/objects"] {
        let place = around(&top.join(below)).unwrap();
        assert_eq!((place.top.as_deref(), &place.folder, &place.common, place.kind), (Some(top.as_path()), &top.join(".git"), &top.join(".git"), Kind::Own), "{below}");
    }
    // an empty folder of this name is none, and git goes on above it too
    bed.folder("shop/src/.git");
    assert_eq!(around(&top.join("src")).unwrap().top, Some(top));
    assert!(matches!(around(&bed.path().join("home")), Err(NoPlace::None(_))));
    assert!(matches!(around(&bed.path().join("not there")), Err(NoPlace::None(_))));
}

#[test]
fn a_repository_under_another_name_is_opened_only_by_name() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&bed.path(), &["clone", "-q", "--bare", "shop", "plans"]);
    let plans = bed.path().join("plans");
    for at in [plans.clone(), plans.join("objects"), plans.join("refs/heads")] {
        assert!(matches!(around(&at), Err(NoPlace::None(_))), "{}", at.display());
    }
    let place = named(&plans).unwrap();
    assert_eq!((place.top, place.kind), (None, Kind::Bare));
    // below a checkout the checkout counts, and not what lies there
    fs::rename(&plans, top.join("plans")).unwrap();
    assert_eq!(around(&top.join("plans")).unwrap().top, Some(top.clone()));
    assert!(matches!(named(&top), Err(NoPlace::None(_))));
}

#[test]
fn a_worktree_counts_when_the_repository_knows_it() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["worktree", "add", "-q", "../second"]);
    let second = bed.path().join("second");
    let place = around(&second).unwrap();
    assert_eq!((place.kind, place.folder, place.common), (Kind::Worktree, top.join(".git/worktrees/second"), top.join(".git")));
    // the same file in another folder: it was copied there
    let copy = bed.folder("copy");
    fs::copy(second.join(".git"), copy.join(".git")).unwrap();
    assert!(matches!(around(&copy), Err(NoPlace::NotAgreed { .. })));
    // a record that the other folder wrote itself, with the objects of a repository that does not know it
    write(&copy, "record/HEAD", "ref: refs/heads/main\n");
    write(&copy, "record/commondir", &format!("{}\n", top.join(".git").display()));
    write(&copy, "record/gitdir", &format!("{}\n", copy.join(".git").display()));
    write(&copy, ".git", "gitdir: record\n");
    assert!(matches!(around(&copy), Err(NoPlace::NotAgreed { .. })));
}

#[test]
fn a_git_file_that_names_the_repository_of_somebody_else_shows_none_of_it() {
    let bed = Bed::new();
    let private = bed.repository("private", &[("a", "")]);
    let shared = bed.folder("shared");
    for way in [private.join(".git").display().to_string(), "../private/.git".to_string()] {
        write(&shared, ".git", &format!("gitdir: {way}\n"));
        assert!(matches!(around(&shared), Err(NoPlace::NotAgreed { .. })), "{way}");
    }
    for text in ["", "gitdir:", "gitdir: \n", "gitdir: none", "gitdir: ..\n", "other: x", "gitdir: a\0b"] {
        write(&shared, ".git", text);
        assert!(around(&shared).is_err(), "{text:?}");
    }
}

#[test]
fn a_submodule_counts_when_its_repository_names_it() {
    let bed = Bed::new();
    bed.repository("part", &[("b", "")]);
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["submodule", "--quiet", "add", "../part", "part"]);
    let place = around(&top.join("part")).unwrap();
    assert_eq!((place.kind, place.folder, place.top), (Kind::Elsewhere, top.join(".git/modules/part"), Some(top.join("part"))));
    // one below the checkout itself needs no word of the other side
    let own = bed.repository("own", &[("a", "")]);
    fs::rename(own.join(".git"), own.join("kept")).unwrap();
    write(&own, ".git", "gitdir: kept\n");
    assert_eq!(kind(&own), Kind::Elsewhere);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_part_is_refused() {
    use std::os::unix::fs::symlink;
    let bed = Bed::new();
    let private = bed.repository("private", &[("a", "")]);
    symlink("../private/.git", bed.folder("one").join(".git")).unwrap();
    assert!(matches!(around(&bed.path().join("one")), Err(NoPlace::Fault(Fault::Link(_)))));
    for part in ["HEAD", "objects", "refs"] {
        let top = bed.repository(&format!("with-{part}"), &[("a", "")]);
        fs::rename(top.join(".git").join(part), bed.path().join(format!("old-{part}"))).unwrap();
        symlink(private.join(".git").join(part), top.join(".git").join(part)).unwrap();
        assert!(matches!(around(&top), Err(NoPlace::Fault(Fault::Link(_)))), "{part}");
    }
}

#[test]
fn a_way_to_another_computer_is_known_by_its_text() {
    for way in [r"\\host\share\x", "//host/share", r"\/host\x", r"\\?\UNC\host\x", r"\??\UNC\host\x", r"  \\host\x"] {
        assert!(is_on_another_computer(way, true), "{way}");
        assert!(!is_on_another_computer(way, false), "{way}");
    }
    for way in [r"C:\work\shop\.git", "../shop/.git", r"\work", "/work", "", "shop"] {
        assert!(!is_on_another_computer(way, true), "{way}");
    }
}

#[test]
fn a_sync_knows_a_repository_by_its_content() {
    for names in [
        &["HEAD", "objects", "refs"][..],
        &["config", "head", "Objects", "REFS"],
        &["HEAD", "commondir"],
        &["x", "HEAD", "refs", "hooks", "objects"],
        // a disk of a Mac takes the long s for an s, and leaves out a sign without a width
        &["HEAD", "ob\u{200d}jects", "ref\u{17f}"],
    ] {
        assert_eq!(repositories_by_content(names.iter().copied()), BTreeSet::from([""]), "{names:?}");
    }
    for names in [&[][..], &["HEAD"], &["objects", "refs"], &["HEAD", "refs"], &["HEAD", "objects"], &["HEAD.txt", "objects", "refs"], &["commondir"], &["a/HEAD", "objects", "refs"]] {
        assert!(repositories_by_content(names.iter().copied()).is_empty(), "{names:?}");
    }
    let ways = ["a/HEAD", "a/objects/x", "a/refs/heads/HEAD", "b/c/HEAD", "b/c/commondir", "b/refs"];
    assert_eq!(repositories_by_content(ways), BTreeSet::from(["a", "b/c"]));
}

/// What a sync knows by the names is what git takes for a repository.
#[test]
fn git_agrees_about_the_content() {
    let bed = Bed::new();
    let is_one = |folder: &Path| std::process::Command::new("git").arg("-C").arg(folder).args(["rev-parse", "--git-dir"]).env("GIT_CEILING_DIRECTORIES", bed.path()).output().unwrap().status.success();
    for (name, parts) in [("all", &["HEAD", "objects/x", "refs/x"][..]), ("no-refs", &["HEAD", "objects/x"]), ("no-objects", &["HEAD", "refs/x"]), ("no-head", &["objects/x", "refs/x"])] {
        let folder = bed.folder(name);
        for part in parts {
            write(&folder, part, "ref: refs/heads/main\n");
        }
        let names: Vec<String> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(!repositories_by_content(names.iter().map(String::as_str)).is_empty(), is_one(&folder), "{name}");
    }
}
