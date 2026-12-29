//! The restore moves files through open folders: new folders, a replaced file, and a link on the way.

use super::*;
use crate::scratch::Scratch;
use std::fs;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/place-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder.canonicalize().unwrap())
}

/// A program of the job that still runs puts a link in the place of the folder `out` after azci looked at the file in it.
#[cfg(unix)]
#[test]
fn what_was_looked_at_is_what_is_put_there() {
    use crate::step_read::below;
    let base = folder("open");
    let (work, outside, root) = (base.join("work"), base.join("outside"), base.join("root"));
    for (dir, text) in [(&work.join("out"), "of the job"), (&outside, "of the person")] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("page"), text).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let page = below(&work, "out/page").unwrap();
    fs::rename(work.join("out"), work.join("aside")).unwrap();
    std::os::unix::fs::symlink(&outside, work.join("out")).unwrap();
    put_open(&root, "page", page, Whose::Person, Time::Now).unwrap();
    assert_eq!(fs::read_to_string(root.join("page")).unwrap(), "of the job");
    // the place is as strict as for the other copies: no link on the way, no `.git` of the person, and a name without a file is told
    std::os::unix::fs::symlink(&outside, root.join("way")).unwrap();
    for (place, what) in [("way/page", "aside/page"), (".git/config", "aside/page"), ("none", "aside/none")] {
        assert!(put_open(&root, place, below(&work, what).unwrap(), Whose::Person, Time::Now).is_err(), "{place}");
    }
    assert_eq!(fs::read_to_string(outside.join("page")).unwrap(), "of the person");
    // a link at the end makes room for the file, and what it leads to stays
    std::os::unix::fs::symlink(outside.join("page"), root.join("last")).unwrap();
    put_open(&root, "last", below(&work, "aside/page").unwrap(), Whose::Person, Time::Now).unwrap();
    assert!(!fs::symlink_metadata(root.join("last")).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(outside.join("page")).unwrap(), "of the person");
}

#[test]
fn a_file_goes_into_new_and_old_folders_and_replaces_the_file_that_was_there() {
    let base = folder("plain");
    let (root, from) = (base.join("root"), base.join("from"));
    fs::create_dir_all(root.join("gen")).unwrap();
    fs::write(&from, b"one").unwrap();
    place_below(&root, "gen/deep/out.txt", &from, Whose::Azci).unwrap();
    assert_eq!(fs::read(root.join("gen/deep/out.txt")).unwrap(), b"one");
    fs::write(&from, b"two").unwrap();
    place_below(&root, "gen/deep/out.txt", &from, Whose::Azci).unwrap();
    assert_eq!(fs::read(root.join("gen/deep/out.txt")).unwrap(), b"two");
    assert!(!from.exists());
}

#[test]
fn a_path_with_a_part_that_is_no_plain_name_or_too_many_parts_is_refused() {
    let base = folder("names");
    let from = base.join("from");
    fs::write(&from, b"x").unwrap();
    for bad in ["../out", "/out", "./out", ""] {
        assert!(place_below(&base, bad, &from, Whose::Azci).is_err(), "{bad}");
    }
    let long = vec!["d"; MOST_PARTS + 1].join("/");
    assert!(place_below(&base, &long, &from, Whose::Azci).unwrap_err().contains("more than"));
    assert!(from.exists());
}

#[cfg(unix)]
#[test]
fn a_link_in_the_way_is_refused_and_a_link_at_the_end_is_replaced_not_followed() {
    let base = folder("links");
    let (root, outside, from) = (base.join("root"), base.join("outside"), base.join("from"));
    fs::create_dir_all(root.join("gen")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(&from, b"data").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("gen/sub")).unwrap();
    let why = place_below(&root, "gen/sub/out.txt", &from, Whose::Azci).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    assert!(fs::read_dir(&outside).unwrap().next().is_none(), "the file went below the link");
    assert!(from.exists());
    // a file where a folder belongs is refused too
    fs::write(root.join("gen/file"), b"f").unwrap();
    assert!(place_below(&root, "gen/file/out.txt", &from, Whose::Azci).is_err());
    // a link at the last part is replaced, and the folder it names stays as it was
    let target = outside.join("kept.txt");
    fs::write(&target, b"kept").unwrap();
    std::os::unix::fs::symlink(&target, root.join("gen/out.txt")).unwrap();
    place_below(&root, "gen/out.txt", &from, Whose::Azci).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"kept");
    assert_eq!(fs::read(root.join("gen/out.txt")).unwrap(), b"data");
    assert!(!fs::symlink_metadata(root.join("gen/out.txt")).unwrap().file_type().is_symlink());
}

#[cfg(unix)]
#[test]
fn a_copy_makes_folders_files_and_links_below_the_root_and_keeps_the_mode() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("copy");
    let (root, staging) = (base.join("root"), base.join("staging"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(staging.join("gen/empty")).unwrap();
    fs::write(staging.join("gen/run.sh"), b"#!/bin/sh\n").unwrap();
    fs::set_permissions(staging.join("gen/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("run.sh", staging.join("gen/alias")).unwrap();
    for rel in ["gen", "gen/empty", "gen/run.sh", "gen/alias"] {
        copy_below(&root, rel, &staging.join(rel), Whose::Azci).unwrap();
    }
    assert!(root.join("gen/empty").is_dir());
    assert_eq!(fs::read(root.join("gen/run.sh")).unwrap(), b"#!/bin/sh\n");
    assert_eq!(fs::metadata(root.join("gen/run.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read_link(root.join("gen/alias")).unwrap(), Path::new("run.sh"));
    // a second copy replaces the file, and no temporary file stays
    fs::write(staging.join("gen/run.sh"), b"two").unwrap();
    copy_below(&root, "gen/run.sh", &staging.join("gen/run.sh"), Whose::Azci).unwrap();
    assert_eq!(fs::read(root.join("gen/run.sh")).unwrap(), b"two");
    let names: Vec<String> = fs::read_dir(root.join("gen")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.starts_with(".azci-copy-")), "{names:?}");
    assert!(staging.join("gen/run.sh").exists());
}

#[cfg(unix)]
#[test]
fn a_copy_through_a_link_in_the_way_is_refused_and_a_link_at_the_end_is_replaced() {
    let base = folder("copy-links");
    let (root, outside, staging) = (base.join("root"), base.join("outside"), base.join("staging"));
    fs::create_dir_all(root.join("gen")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(staging.join("sub")).unwrap();
    fs::write(staging.join("sub/out.txt"), b"data").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("sub")).unwrap();
    let why = copy_below(&root, "sub/out.txt", &staging.join("sub/out.txt"), Whose::Azci).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    let why = copy_below(&root, "sub", &staging.join("sub"), Whose::Azci).unwrap_err();
    assert!(why.contains("symbolic link"), "{why}");
    assert!(fs::read_dir(&outside).unwrap().next().is_none(), "the copy went below the link");
    // a link at the last part of a file is replaced by the file
    let target = outside.join("kept.txt");
    fs::write(&target, b"kept").unwrap();
    std::os::unix::fs::symlink(&target, root.join("gen/out.txt")).unwrap();
    fs::write(staging.join("out.txt"), b"data").unwrap();
    copy_below(&root, "gen/out.txt", &staging.join("out.txt"), Whose::Azci).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"kept");
    assert_eq!(fs::read(root.join("gen/out.txt")).unwrap(), b"data");
}

#[cfg(unix)]
#[test]
fn a_stream_is_written_below_the_folder_and_never_through_a_link() {
    let base = folder("stream");
    let (root, outside) = (base.join("root"), base.join("outside"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("s.sh"), "theirs").unwrap();
    stream_below(&root, ".job/s.sh", &mut "one".as_bytes(), 0o644).unwrap();
    assert_eq!(fs::read(root.join(".job/s.sh")).unwrap(), b"one");
    // a link in the place of the file is replaced, a link in the place of a folder is refused
    fs::remove_file(root.join(".job/s.sh")).unwrap();
    std::os::unix::fs::symlink(outside.join("s.sh"), root.join(".job/s.sh")).unwrap();
    stream_below(&root, ".job/s.sh", &mut "two".as_bytes(), 0o644).unwrap();
    assert_eq!(fs::read(root.join(".job/s.sh")).unwrap(), b"two");
    fs::remove_dir_all(root.join(".job")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".job")).unwrap();
    assert!(stream_below(&root, ".job/s.sh", &mut "three".as_bytes(), 0o644).is_err());
    assert_eq!(fs::read(outside.join("s.sh")).unwrap(), b"theirs");
    assert_eq!(link_on_the_way(&root, "./.job/s.sh"), Some(root.join(".job")));
    assert_eq!(link_on_the_way(&root, "none/s.sh"), None);
}

#[test]
fn two_paths_are_joined_to_a_plain_one() {
    assert_eq!(joined(".", "a/b"), "a/b");
    assert_eq!(joined("./got/", "app"), "got/app");
    assert_eq!(joined("", "."), "");
}

#[cfg(unix)]
#[test]
fn a_thing_of_another_kind_makes_room_for_what_is_put_there() {
    let base = folder("put");
    let (root, outside, from) = (base.join("root"), base.join("outside"), base.join("from"));
    for folder in [&root, &outside, &from.join("d/deep")] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(outside.join("theirs.txt"), "theirs").unwrap();
    fs::write(from.join("f"), "new").unwrap();
    std::os::unix::fs::symlink("f", from.join("l")).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    fs::File::options().write(true).open(from.join("f")).unwrap().set_times(fs::FileTimes::new().set_modified(old)).unwrap();
    let put = |rel: &str, from: &Path| put_below(&root, rel, from, Whose::Azci, Time::OfSource);
    // a folder in the place of a link: the link goes, and the folder that it led to stays as it was
    std::os::unix::fs::symlink(&outside, root.join("a")).unwrap();
    put("a", &from.join("d")).unwrap();
    put("a/f", &from.join("f")).unwrap();
    assert!(!fs::symlink_metadata(root.join("a")).unwrap().file_type().is_symlink());
    assert_eq!(fs::metadata(root.join("a/f")).unwrap().modified().unwrap(), old);
    // a file in the place of a folder that is not empty, with a link in it
    fs::create_dir_all(root.join("b/c")).unwrap();
    fs::write(root.join("b/c/x"), "x").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("b/out")).unwrap();
    put("b", &from.join("f")).unwrap();
    assert_eq!(fs::read(root.join("b")).unwrap(), b"new");
    // a link in the place of a folder, and a folder in the place of a file
    put("a", &from.join("l")).unwrap();
    assert_eq!(fs::read_link(root.join("a")).unwrap(), Path::new("f"));
    put("b", &from.join("d")).unwrap();
    assert!(root.join("b").is_dir());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    // a link on the way is refused here too
    std::os::unix::fs::symlink(&outside, root.join("way")).unwrap();
    assert!(put("way/new", &from.join("f")).unwrap_err().contains("symbolic link"));
    assert!(!outside.join("new").exists());
}

/// A job made a file named `src`. The person has a folder `src` with notes that git does not know.
#[cfg(unix)]
#[test]
fn a_folder_of_the_person_with_files_in_it_does_not_make_room() {
    let base = folder("theirs");
    let (root, from, outside) = (base.join("root"), base.join("from"), base.join("outside"));
    for folder in [&root.join("src/inner"), &root.join("empty"), &from.join("d"), &outside] {
        fs::create_dir_all(folder).unwrap();
    }
    for file in [root.join("src/inner/notes.txt"), root.join("plain"), outside.join("theirs.txt")] {
        fs::write(file, "theirs").unwrap();
    }
    fs::write(from.join("f"), "of the job").unwrap();
    std::os::unix::fs::symlink("f", from.join("l")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    let put = |rel: &str, name: &str| put_below(&root, rel, &from.join(name), Whose::Person, Time::Now);
    for name in ["f", "l"] {
        let why = put("src", name).unwrap_err();
        assert!(why.contains(&root.join("src").display().to_string()) && why.contains("is yours"), "{why}");
    }
    assert_eq!(fs::read(root.join("src/inner/notes.txt")).unwrap(), b"theirs");
    // a file of the person where the job has a folder
    assert!(put("plain", "d").unwrap_err().contains("is yours"));
    assert_eq!(fs::read(root.join("plain")).unwrap(), b"theirs");
    // what holds no file of the person goes: an empty folder and a link
    put("empty", "f").unwrap();
    put("link", "d").unwrap();
    assert_eq!(fs::read(root.join("empty")).unwrap(), b"of the job");
    assert!(fs::symlink_metadata(root.join("link")).unwrap().is_dir() && outside.join("theirs.txt").exists());
}

/// `--json-to out/report.json` in a checkout that holds the link `out -> ~/Library/LaunchAgents`.
#[cfg(unix)]
#[test]
fn a_file_that_the_person_names_goes_through_no_link_of_the_checkout() {
    let base = folder("front");
    let (here, outside) = (base.join("checkout"), base.join("outside"));
    for folder in [&here.join("real"), &outside] {
        fs::create_dir_all(folder).unwrap();
    }
    std::os::unix::fs::symlink(&outside, here.join("out")).unwrap();
    for to in [PathBuf::from("out/report.json"), here.join("out/report.json")] {
        assert!(named_file(&here, &to).unwrap_err().contains("is a link"), "{}", to.display());
    }
    assert_eq!(named_file(&here, Path::new("real/report.json")).unwrap(), (Path::new("real"), "report.json"));
    assert_eq!(named_file(&here, Path::new("report.json")).unwrap(), (Path::new("."), "report.json"));
    // the person wrote the whole path to a place outside: the links on it are those of the machine, such as /tmp on a Mac
    assert!(named_file(&here, &outside.join("report.json")).is_ok());
}

#[cfg(unix)]
#[test]
fn a_removal_takes_the_link_itself_and_no_file_behind_one() {
    let base = folder("remove");
    let (root, outside) = (base.join("root"), base.join("outside"));
    fs::create_dir_all(root.join("full/empty")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("theirs.txt"), "theirs").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    assert!(remove_below(&root, "link/theirs.txt").unwrap_err().contains("symbolic link"));
    // a folder that holds something stays, and what is not there is fine
    remove_below(&root, "full").unwrap();
    assert!(root.join("full/empty").is_dir());
    for rel in ["full/empty", "full", "link", "none", "none/deeper"] {
        remove_below(&root, rel).unwrap();
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(fs::read(outside.join("theirs.txt")).unwrap(), b"theirs");
}

#[test]
fn the_git_folder_is_known_by_each_of_its_names() {
    for name in [".git", ".git/config", "a/.GIT/config", "GIT~1/config", ".git./config", ".git /config", ".git::$INDEX_ALLOCATION/config", ".g\u{200c}it/config", "a\\.git\\config"] {
        assert!(names_git(name), "{name}");
    }
    for name in [".gitignore", ".github/workflows/ci.yml", "git/config", "a.git/x", "", "git~2"] {
        assert!(!names_git(name), "{name}");
    }
}

#[test]
fn no_file_goes_into_a_git_folder_of_the_person() {
    let base = folder("git");
    let (root, from) = (base.join("root"), base.join("from"));
    fs::create_dir_all(root.join("sub/.git")).unwrap();
    fs::write(&from, "of the job").unwrap();
    for rel in [".git/config", "sub/.git/config", "sub/.GIT/config", "sub/.git"] {
        for why in [copy_below(&root, rel, &from, Whose::Person), place_below(&root, rel, &from, Whose::Person), put_below(&root, rel, &from, Whose::Person, Time::Now)] {
            assert!(why.unwrap_err().contains(".git of a repository"), "{rel}");
        }
    }
    copy_below(&root, "sub/.git/config", &from, Whose::Azci).unwrap();
    assert_eq!(fs::read(root.join("sub/.git/config")).unwrap(), b"of the job");
}

/// A disk can have a name for the folder that no rule knows, so the open folder is compared.
#[cfg(unix)]
#[test]
fn an_open_folder_is_compared_with_the_open_git_folder_beside_it() {
    let base = folder("git-open");
    for name in [".git", "other"] {
        fs::create_dir_all(base.join(name)).unwrap();
    }
    let held = walk(&base, "x", Missing::Ends, Whose::Azci).unwrap().unwrap().held;
    assert!(held.has_as_git(&held.open(c".git").unwrap()).unwrap());
    assert!(!held.has_as_git(&held.open(c"other").unwrap()).unwrap());
    fs::remove_dir(base.join(".git")).unwrap();
    assert!(!held.has_as_git(&held.open(c"other").unwrap()).unwrap());
}

#[cfg(unix)]
#[test]
fn a_folder_for_results_that_is_a_link_of_the_checkout_is_refused() {
    let base = folder("named");
    let (here, outside) = (base.join("here"), base.join("outside"));
    for folder in [here.join("real"), outside.clone()] {
        fs::create_dir_all(folder).unwrap();
    }
    std::os::unix::fs::symlink(&outside, here.join("dist")).unwrap();
    for bad in ["dist", "./dist", "dist/new"] {
        assert!(named_folder(&here, Path::new(bad)).unwrap_err().contains("is a link"), "{bad}");
    }
    assert!(named_folder(&here, &here.join("dist")).is_err(), "the same folder by its whole path");
    for good in ["real", "new/deeper", "."] {
        named_folder(&here, Path::new(good)).unwrap();
    }
    named_folder(&here, &outside).unwrap();
}

/// Many steps end at the same moment and write into one folder.
#[test]
fn copies_that_run_at_the_same_time_do_not_take_the_name_of_each_other() {
    let base = folder("together");
    let (root, from) = (base.join("root"), base.join("from"));
    fs::create_dir_all(&root).unwrap();
    fs::write(&from, "x").unwrap();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let (root, from) = (&root, &from);
            scope.spawn(move || (0..200).for_each(|file| copy_below(root, &format!("{thread}-{file}"), from, Whose::Azci).unwrap()));
        }
    });
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1600);
}

/// `azci.json -> ~/.zshrc` in a checkout, also when the file it names is not there.
#[cfg(unix)]
#[test]
fn a_file_of_azci_itself_is_not_written_where_a_checkout_has_a_link() {
    let base = folder("own");
    let theirs = base.join("zshrc");
    fs::write(&theirs, "theirs").unwrap();
    for (name, to) in [("azci.json", theirs.clone()), ("baseline.toml", base.join("not-there"))] {
        let link = base.join(name);
        std::os::unix::fs::symlink(&to, &link).unwrap();
        for why in [write_own(&link, "x").unwrap_err(), write_first(&link, "x").unwrap_err()] {
            assert!(why.contains(&format!("{name} is a link to {}", to.display())) && why.lines().count() == 1, "{why}");
        }
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    }
    assert_eq!(fs::read(&theirs).unwrap(), b"theirs");
    assert!(!base.join("not-there").exists());
    // a file of azci is written anew, and a first one goes over no other
    let own = base.join("plain.toml");
    write_first(&own, "1").unwrap();
    write_own(&own, "2").unwrap();
    assert!(write_first(&own, "3").is_err());
    assert_eq!(fs::read(&own).unwrap(), b"2");
}

/// `--json-to report.json` in a checkout that holds the link `report.json -> ~/.zshrc`.
#[cfg(unix)]
#[test]
fn a_text_for_a_file_that_the_person_named_takes_the_place_of_a_link() {
    let base = folder("text");
    let (theirs, to) = (base.join("theirs.txt"), base.join("report.json"));
    fs::write(&theirs, "theirs").unwrap();
    std::os::unix::fs::symlink(&theirs, &to).unwrap();
    write_to(&to, "{}\n").unwrap();
    assert_eq!(fs::read(&theirs).unwrap(), b"theirs");
    assert_eq!(fs::read(&to).unwrap(), b"{}\n");
    assert!(!fs::symlink_metadata(&to).unwrap().file_type().is_symlink());
    assert!(write_to(Path::new("/"), "x").is_err());
}
