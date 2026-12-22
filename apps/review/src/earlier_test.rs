//! The marks of an earlier version: found by what is in the files, offered to a folder they can be of, taken over once, and nothing is guessed,
//! written over or lost.

use super::*;
use crate::lib_test::{scratch_folder, Scratch};

/// The data folder that AzReview 0.2.0 has written (made by its own program, built from the source of the release: `tests/earlier-0.2.0`): in
/// a repository it was opened as `AzReview .`, two files were marked, one page was read, and something was put on the whiteboard.
fn written_by_the_release() -> Scratch {
    let data = scratch_folder("earlier-data", &[]);
    copy_all(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("earlier-0.2.0").join("data"), &data);
    data
}

fn copy_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a folder");
    for entry in fs::read_dir(from).expect("the files are there").flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy_all(&path, &target);
        } else {
            fs::copy(&path, &target).expect("a copy");
        }
    }
}

/// The folder it was opened in.
fn its_folder(name: &str) -> Scratch {
    scratch_folder(name, &[("README.md", "# A project\n\nThree lines.\n"), ("src/lib.rs", "pub fn a() {}\npub fn b() {}\n")])
}

fn nobody_knows(_: &str) -> bool {
    false
}

/// Every file under `dir` and what is in it.
fn all(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    for entry in fs::read_dir(dir).expect("a folder").flatten() {
        let name = entry.file_name().into_string().expect("a name");
        if entry.path().is_dir() {
            out.extend(all(&entry.path()).into_iter().map(|(k, v)| (format!("{name}/{k}"), v)));
        } else {
            out.insert(name, fs::read(entry.path()).expect("bytes"));
        }
    }
    out
}

#[test]
fn what_the_release_kept_under_a_dot_is_found_once() {
    let data = written_by_the_release();
    let dir = dir_of(&data);
    let before = all(&dir);
    let found = look(&dir);
    assert_eq!(found.groups.iter().map(|g| g.root.as_str()).collect::<Vec<_>>(), vec!["."]);
    let group = &found.groups[0];
    let mut files: Vec<&str> = group.archives.iter().map(|a| a.file.as_str()).collect();
    files.sort_unstable();
    assert_eq!(files, vec!["README.md", "src/lib.rs"]);
    assert!(group.archives.iter().all(|a| a.marks > 0), "{group:?}");
    assert!(!group.read.is_empty() && group.boards.len() == 1, "{group:?}");
    // the second look reads what the first one noted, and nothing of the old version's was touched
    assert_eq!(look(&dir), found);
    let mut after = all(&dir);
    assert!(after.remove(FILE).is_some());
    assert_eq!(after, before);
}

#[test]
fn a_dot_can_be_any_folder_and_the_person_is_asked() {
    let data = written_by_the_release();
    let found = look(&dir_of(&data));
    let (here, elsewhere) = (its_folder("earlier-here"), scratch_folder("earlier-elsewhere", &[("other.txt", "x")]));
    let offered = offer(&found, &here, &nobody_knows).expect("it can be of this folder");
    assert_eq!((offered.files.len(), offered.boards.len(), offered.certain), (2, 1, false));
    // a folder that has none of the files is offered no marks; the board says nothing of its folder, and the person says it
    let other = offer(&found, &elsewhere, &nobody_knows).expect("the board may be of it");
    assert_eq!((other.marks, other.boards.len(), other.certain), (0, 1, false));
    // "../azul" can only be a folder of that name
    assert!(may_be("../azul", Path::new("/x/azul")) && !may_be("../azul", Path::new("/x/other")) && may_be("..", Path::new("/x")) && may_be("./", Path::new("/x")));
}

#[test]
fn they_are_certain_only_when_each_of_them_names_a_revision_of_this_repository() {
    let here = its_folder("earlier-certain");
    let archive = |file: &str, revs: &[&str]| Archive { name: format!("{file}.zip"), file: file.to_string(), marks: 1, revs: revs.iter().map(ToString::to_string).collect(), taken_by: None };
    let found = |archives: Vec<Archive>| Found { format: FORMAT.to_string(), groups: vec![Group { root: ".".to_string(), archives, ..Group::default() }] };
    let knows = |rev: &str| rev.starts_with("aa");
    let certain = |archives: Vec<Archive>| offer(&found(archives), &here, &knows).expect("an offer").certain;
    assert!(certain(vec![archive("README.md", &["aa1"]), archive("src/lib.rs", &["aa1", "aa2"])]));
    assert!(!certain(vec![archive("README.md", &["aa1"]), archive("src/lib.rs", &[])]), "strokes alone can be of any folder with such a file");
    assert!(!certain(vec![archive("README.md", &["aa1", "bb1"])]), "one of another repository");
    assert!(!certain(vec![archive("README.md", &["aa1"]), archive("gone.rs", &["aa1"])]), "a file that is not here");
}

#[test]
fn a_no_holds_for_this_folder_and_another_one_is_asked() {
    let data = written_by_the_release();
    let dir = dir_of(&data);
    let (one, two) = (its_folder("earlier-no-1"), its_folder("earlier-no-2"));
    turn_down(&dir, ".", &one).expect("it is noted");
    assert_eq!(offer(&look(&dir), &one, &nobody_knows), None);
    assert!(offer(&look(&dir), &two, &nobody_knows).is_some());
}

#[test]
fn they_are_taken_over_once_and_the_old_files_stay() {
    let data = written_by_the_release();
    let dir = dir_of(&data);
    let before = all(&dir);
    let (here, copy) = (its_folder("earlier-take"), its_folder("earlier-take-copy"));
    let offered = offer(&look(&dir), &here, &nobody_knows).expect("an offer");
    // one of the files is open (its marks are in memory), and has been marked since
    let own = |file: &str| data.join(session_io::keys_of(&here, file).1);
    let second = |file: &str| data.join(session_io::second_key(&session_io::keys_of(&here, file).1));
    fs::write(own("src/lib.rs"), b"marked since").expect("a file");
    let pairs = vec![(offered.boards[0].file.clone(), "boards/new.azboard.zip".to_string())];
    let taken = take(&dir, &offered, &here, Some("src/lib.rs"), &pairs);
    assert_eq!((taken.failed.as_slice(), taken.marks), (&[][..], offered.marks));
    assert_eq!(taken.boards, vec!["boards/new.azboard.zip".to_string()]);
    let archive_of = |file: &str| look(&dir).groups[0].archives.iter().find(|a| a.file == file).map(|a| before[&a.name].clone()).expect("an archive");
    assert_eq!(fs::read(own("README.md")).expect("it is there"), archive_of("README.md"));
    assert_eq!(fs::read(own("src/lib.rs")).expect("it stays"), b"marked since");
    assert_eq!(fs::read(second("src/lib.rs")).expect("beside it"), archive_of("src/lib.rs"));
    // what was read, for the files that are here
    let read = read_here(taken.read.as_ref().expect("the pages file"), &here);
    assert_eq!(read.len(), offered.read);
    // nothing of the old version's is another than it was
    let after = all(&dir);
    for (name, bytes) in &before {
        assert_eq!(after.get(name), Some(bytes), "{name}");
    }
    // once: neither this folder nor a copy of it is offered them again
    assert_eq!(offer(&look(&dir), &here, &nobody_knows), None);
    let left = offer(&look(&dir), &copy, &nobody_knows);
    assert!(left.is_none_or(|o| o.marks == 0 && o.boards.is_empty()), "only the pages that were read may be of both");
    // the board that found no place is offered again, and its copy goes
    give_back(&dir, ".", &taken.boards);
    assert!(!dir.join("boards/new.azboard.zip").exists());
    assert_eq!(offer(&look(&dir), &here, &nobody_knows).map(|o| (o.marks, o.boards.len())), Some((0, 1)));
}

#[test]
fn a_file_that_leaves_the_folder_or_is_none_of_ours_is_passed_over() {
    let data = scratch_folder("earlier-odd", &[("review/x.azreview.zip", "no zip"), ("review/progress-1.json", "{\"root\":\".\",\"files\":[{\"path\":\"../../secret\",\"seen\":[[0,1]]}]}"), ("review/boards/a.azboards.json", "{")]);
    let found = look(&dir_of(&data));
    assert!(found.groups.is_empty(), "{found:?}");
    assert!(!is_inside("../x") && !is_inside("/etc/passwd") && !is_inside("") && is_inside("src/lib.rs"));
    // a note that is none is made anew
    fs::write(dir_of(&data).join(FILE), "{}").expect("a file");
    assert_eq!(look(&dir_of(&data)), found);
}
