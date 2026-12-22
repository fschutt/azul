//! The marks of an earlier version: found by what is in the files, offered to a folder they can be of, taken over once, and nothing is guessed,
//! written over or lost. The files are ones that AzReview 0.2.0 has written (`tests/earlier-0.2.0`).

use super::*;
use crate::lib_test::{scratch_folder, Scratch};

/// The data folder of the release: `one` repository opened as `AzReview .`, or `two` of them one after the other.
fn written_by_the_release(which: &str) -> Scratch {
    let data = scratch_folder(&format!("earlier-data-{which}"), &[]);
    copy_all(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("earlier-0.2.0").join(which).join("data"), &data);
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

/// The repositories it was opened in.
fn project(name: &str) -> Scratch {
    scratch_folder(name, &[("README.md", "# A project\n\nThree lines.\n"), ("src/lib.rs", "pub fn a() {}\npub fn b() {}\n")])
}

fn other(name: &str) -> Scratch {
    scratch_folder(name, &[("README.md", "# Something else\n"), ("notes.rs", "pub const N: u32 = 1;\n")])
}

/// What a folder is offered, while its window is open.
fn offered(dir: &Path, folder: &Path) -> Option<Offer> {
    offer(&look(dir), folder)
}

/// The same at the next start.
fn offered_again(dir: &Path, folder: &Path) -> Option<Offer> {
    offer(&look_for(dir, folder), folder)
}

/// Every file under `dir` and what is in it, but for the note.
fn all(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    for entry in fs::read_dir(dir).expect("a folder").flatten() {
        let name = entry.file_name().into_string().expect("a name");
        if entry.path().is_dir() {
            out.extend(all(&entry.path()).into_iter().map(|(k, v)| (format!("{name}/{k}"), v)));
        } else if name != FILE {
            out.insert(name, fs::read(entry.path()).expect("bytes"));
        }
    }
    out
}

/// What a file of `folder` shows when it opens: strokes, notes and clips.
fn shown(data: &Path, folder: &Path, file: &str) -> (usize, usize, usize) {
    let mut s = crate::lib_test::app_on(folder, data, file);
    s.read_open_now(false);
    assert!(s.problem.is_none(), "{:?}", s.problem);
    (s.strokes.len(), s.notes.len(), s.clips.len())
}

fn pairs(offer: &Offer, id: &str) -> Vec<(String, String)> {
    offer.boards.iter().map(|b| (b.file.clone(), format!("boards/new.{id}.azboard.zip"))).collect()
}

#[test]
fn what_the_release_kept_under_a_dot_is_found_once() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let before = all(&dir);
    let found = look(&dir);
    assert_eq!(found.groups.iter().map(|g| g.root.as_str()).collect::<Vec<_>>(), vec!["."]);
    let group = &found.groups[0];
    let marks: Vec<(&str, usize)> = group.archives.iter().map(|a| (a.file.as_str(), a.marks)).collect();
    assert_eq!(marks, vec![("README.md", 1), ("src/lib.rs", 2)]);
    assert_eq!(group.read, vec!["README.md", "src/lib.rs"]);
    assert_eq!((group.boards.len(), group.boards[0].files.as_slice()), (1, &["src/lib.rs".to_string()][..]));
    // the second look reads what the first one noted, and nothing of the old version's was touched
    assert_eq!(look(&dir), found);
    assert_eq!(all(&dir), before);
}

/// Before anybody is asked: no file shows marks that may be another folder's, and what is marked now goes nowhere near the old files.
#[test]
fn nothing_is_shown_or_written_over_before_the_answer() {
    let data = written_by_the_release("one");
    let here = project("earlier-before");
    assert_eq!(shown(&data, &here, "README.md"), (0, 0, 0));
    let (plain, own) = session_io::keys_of(&here, "README.md");
    let old = fs::read(data.join(&plain)).expect("the old archive");
    let found = session_io::pick_read(&here, "README.md", Ok(Some(old)), Ok(None), Ok(None));
    assert_eq!(found.key, own, "it is written beside the old one");
}

#[test]
fn a_dot_can_be_any_folder_and_the_person_is_asked() {
    let data = written_by_the_release("one");
    let (here, elsewhere) = (project("earlier-here"), scratch_folder("earlier-elsewhere", &[("other.txt", "x")]));
    let asked = offered(&dir_of(&data), &here).expect("it can be of this folder");
    assert_eq!((asked.marks, asked.files.len(), asked.boards.len(), asked.read, asked.certain), (3, 2, 1, 2, false));
    // a folder that has none of the files is offered no marks; the board says nothing of its folder, and the person says it
    let far = offered(&dir_of(&data), &elsewhere).expect("the board may be of it");
    assert_eq!((far.marks, far.boards.len(), far.read, far.certain), (0, 1, 0, false));
    // "../azul" can only be a folder of that name
    assert!(may_be("../azul", Path::new("/x/azul")) && !may_be("../azul", Path::new("/x/other")) && may_be("..", Path::new("/x")) && may_be("./", Path::new("/x")));
    assert!(may_be("azul/", Path::new("/x/azul")) && is_open("azul/") && !is_open("/x/azul"));
}

/// A folder that was named by its whole path in another spelling is that folder: nobody has to be asked, and nobody else is offered it.
#[test]
fn a_whole_path_in_another_spelling_is_one_folder_for_certain() {
    let (here, elsewhere) = (project("earlier-spelled"), project("earlier-spelled-not"));
    let root = here.to_string_lossy().into_owned();
    let data = scratch_folder("earlier-spelled-data", &[]);
    let dir = dir_of(&data);
    let book = progress_store::from_json(&fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/earlier-0.2.0/one/data/review/progress-af63a34c86018bb1.json")).expect("a file")).expect("pages");
    for spelled in [format!("{root}/"), root.clone()] {
        put(&dir.join(progress_store::file_name(&spelled)), progress_store::to_json(&book, &spelled).as_bytes()).expect("a file");
        // the list of boards has the same name for both, and is found as it is
        put(&dir.join(crate::whiteboard_boards::index_name(&spelled)), BoardIndex::fresh(&spelled, "Board 1", 1).to_json().as_bytes()).expect("a file");
    }
    let asked = offered(&dir, &here).expect("an offer");
    assert_eq!((asked.root, asked.read, asked.certain, asked.boards.len()), (format!("{root}/"), 2, true, 0));
    assert_eq!(offered(&dir, &elsewhere), None);
}

#[test]
fn a_no_holds_for_this_folder_and_another_one_is_asked() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let before = all(&dir);
    let (one, two) = (project("earlier-no-1"), project("earlier-no-2"));
    turn_down(&dir, ".", &one).expect("it is noted");
    assert_eq!(offered(&dir, &one), None);
    assert!(offered(&dir, &two).is_some());
    assert_eq!(all(&dir), before, "a no changes nothing");
    // it was the one that is asked now, and the first is asked nothing after that either
    let asked = offered(&dir, &two).expect("an offer");
    assert_eq!(take(&dir, &asked, &two, &pairs(&asked, "b2")).marks, 3);
    assert_eq!(offered(&dir, &one), None);
}

#[test]
fn they_are_taken_over_once_and_the_old_files_stay() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let before = all(&dir);
    let (here, copy) = (project("earlier-take"), project("earlier-take-copy"));
    let asked = offered(&dir, &here).expect("an offer");
    let taken = take(&dir, &asked, &here, &pairs(&asked, "b2"));
    assert_eq!((taken.failed.as_slice(), taken.marks, taken.files.len()), (&[][..], 3, 2));
    assert_eq!(taken.boards, vec!["boards/new.b2.azboard.zip".to_string()]);
    assert_eq!(fs::read(dir.join("boards/new.b2.azboard.zip")).ok(), before.get("boards/board-af63a34c86018bb1.b1.azboard.zip").cloned());
    // both files show what they had, and the one that was marked since has both
    assert_eq!(shown(&data, &here, "README.md"), (1, 0, 0));
    assert_eq!(shown(&data, &here, "src/lib.rs"), (1, 1, 0));
    let read = read_here(taken.read.as_ref().expect("the pages file"), &here);
    assert_eq!(read.len(), 2);
    // nothing of the old version's is another than it was
    let after = all(&dir);
    for (name, bytes) in &before {
        assert_eq!(after.get(name), Some(bytes), "{name}");
    }
    // once: this folder is not offered them again, and another one shows none of them unasked
    assert_eq!(offered(&dir, &here), None);
    assert_eq!(shown(&data, &copy, "README.md"), (0, 0, 0));
}

/// A yes is a yes for one folder: another copy of the repository was there too, and may have been meant as well.
#[test]
fn what_one_folder_has_taken_is_still_offered_to_another_that_was_there() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let (here, copy) = (project("earlier-copy-1"), project("earlier-copy-2"));
    let asked = offered(&dir, &here).expect("an offer");
    assert_eq!(take(&dir, &asked, &here, &pairs(&asked, "b2")).marks, 3);
    let there = offered(&dir, &copy).expect("it is asked");
    assert_eq!((there.marks, there.boards.len(), there.read), (3, 1, 2));
    assert_eq!(take(&dir, &there, &copy, &pairs(&there, "b3")).marks, 3);
    assert_eq!((shown(&data, &here, "src/lib.rs"), shown(&data, &copy, "src/lib.rs")), ((1, 1, 0), (1, 1, 0)));
    // read pages alone are nobody's question any more, unless a file is this folder's alone
    let third = Found { groups: look(&dir).groups.into_iter().map(|g| Group { archives: Vec::new(), boards: Vec::new(), ..g }).collect(), ..look(&dir) };
    assert_eq!(offer(&third, &project("earlier-copy-3")), None);
}

/// Two repositories opened as `.`: each is asked, and gets the files it has.
#[test]
fn two_folders_that_were_both_a_dot_get_what_is_theirs() {
    let data = written_by_the_release("two");
    let dir = dir_of(&data);
    let (first, second) = (project("earlier-two-1"), other("earlier-two-2"));
    let asked = offered(&dir, &second).expect("it is asked");
    assert_eq!((asked.files.as_slice(), asked.certain), (&["README.md".to_string(), "notes.rs".to_string()][..], false));
    // the first one takes what it has, with the marks of both on the file of the same name: they lie in one archive
    let asked = offered(&dir, &first).expect("it is asked");
    assert_eq!(asked.files, vec!["README.md", "src/lib.rs"]);
    assert_eq!(take(&dir, &asked, &first, &pairs(&asked, "b2")).marks, asked.marks);
    // and the second one has not lost its own
    let left = offered(&dir, &second).expect("it is asked");
    assert_eq!((left.files.as_slice(), left.boards.len(), left.read), (&["README.md".to_string(), "notes.rs".to_string()][..], 1, 2));
    assert_eq!(take(&dir, &left, &second, &pairs(&left, "b3")).marks, left.marks);
    assert_eq!((shown(&data, &first, "README.md"), shown(&data, &second, "README.md")), ((2, 0, 0), (2, 0, 0)));
    assert_eq!((offered(&dir, &first), offered(&dir, &second)), (None, None));
}

/// The program ended while it took them over: before anything was noted, or with a second archive in the way.
#[test]
fn what_was_not_taken_is_offered_again_and_nothing_comes_twice() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let here = project("earlier-again");
    let asked = offered(&dir, &here).expect("an offer");
    let note = fs::read(dir.join(FILE)).expect("the note");
    assert_eq!(take(&dir, &asked, &here, &pairs(&asked, "b2")).marks, 3);
    fs::write(dir.join(FILE), &note).expect("as before");
    let again = take(&dir, &asked, &here, &pairs(&asked, "b2"));
    assert_eq!((again.marks, again.failed.as_slice()), (3, &[][..]));
    assert_eq!(shown(&data, &here, "README.md"), (1, 0, 0));
    // its place is taken by the marks of another group: they stay, and these are offered again
    fs::write(dir.join(FILE), &note).expect("as before");
    let second = data.join(session_io::earlier_key(&session_io::keys_of(&here, "README.md").1));
    fs::write(&second, b"marked meanwhile").expect("a file");
    let refused = take(&dir, &asked, &here, &pairs(&asked, "b2"));
    assert_eq!((refused.marks, refused.failed.len()), (2, 1));
    assert_eq!(fs::read(&second).expect("it stays"), b"marked meanwhile");
    assert_eq!(offered(&dir, &here).expect("again").files, vec!["README.md"]);
}

#[test]
fn boards_that_found_no_place_are_offered_again() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let here = project("earlier-board");
    let asked = offered(&dir, &here).expect("an offer");
    let boards = pairs(&asked, "b2");
    let _taken = take(&dir, &asked, &here, &boards);
    give_back(&dir, ".", &here, &boards);
    assert!(!dir.join(&boards[0].1).exists() && dir.join(&boards[0].0).exists());
    let again = offered(&dir, &here).expect("again");
    assert_eq!((again.marks, again.boards.len(), again.read), (0, 1, 2));
}

/// The window was closed after the files were in their places and before its own lists were written: the board and the pages are offered again,
/// and nothing is when the lists have them.
#[test]
fn what_the_window_did_not_write_down_is_offered_again() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let here = project("earlier-closed");
    let root = here.to_string_lossy().into_owned();
    let mut index = BoardIndex::fresh(&root, "Board 1", 1);
    let id = index.bring_in("Board 1", "Board 2", 1, 1).expect("room");
    let to = index.get(&id).expect("it is there").file.clone();
    let asked = offered(&dir, &here).expect("an offer");
    let taken = take(&dir, &asked, &here, &[(asked.boards[0].file.clone(), to)]);
    let note = fs::read(dir.join(FILE)).expect("the note");
    let again = offered_again(&dir, &here).expect("again");
    assert_eq!((again.marks, again.boards.len(), again.read), (0, 1, 2), "the marks are in their places");

    fs::write(dir.join(FILE), &note).expect("as before");
    fs::write(dir.join(crate::whiteboard_boards::index_name(&root)), index.to_json()).expect("the list");
    let read = read_here(taken.read.as_ref().expect("the pages"), &here);
    fs::write(dir.join(progress_store::file_name(&root)), progress_store::to_json(&read, &root)).expect("the pages");
    assert_eq!(offered_again(&dir, &here), None);
    // and it is settled: a board that is deleted later does not come back
    fs::remove_file(dir.join(crate::whiteboard_boards::index_name(&root))).expect("it goes");
    assert_eq!(offered_again(&dir, &here), None);
}

/// A file the disk did not give is looked at again, and is not forgotten.
#[cfg(unix)]
#[test]
fn a_file_the_disk_refuses_is_found_at_the_next_start() {
    use std::os::unix::fs::PermissionsExt as _;
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let refused = dir.join("README.md.azreview.zip");
    let mode = |bits: u32| fs::set_permissions(&refused, fs::Permissions::from_mode(bits)).expect("the rights");
    mode(0o000);
    if fs::read(&refused).is_ok() {
        return; // (somebody who may read everything runs this)
    }
    assert_eq!(look(&dir).groups[0].archives.len(), 1);
    mode(0o644);
    assert_eq!(look(&dir).groups[0].archives.len(), 2);
    assert_eq!(look(&dir).groups[0].archives.len(), 2, "once");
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

/// Somebody only spoke: that is a mark.
#[test]
fn an_archive_with_nothing_but_a_clip_is_found() {
    let data = scratch_folder("earlier-spoken", &[]);
    let here = project("earlier-spoken-here");
    let mut s = crate::lib_test::app_on(Path::new("."), &data, "README.md");
    s.clips.push(crate::model::VoiceClip { sample_rate: 48_000, samples: vec![0.5; 100], ..Default::default() });
    put(&dir_of(&data).join("README.md.azreview.zip"), &session::archive(&s).1).expect("a file");
    let asked = offered(&dir_of(&data), &here).expect("an offer");
    assert_eq!(asked.marks, 1);
    assert_eq!(take(&dir_of(&data), &asked, &here, &[]).marks, 1);
    assert_eq!(shown(&data, &here, "README.md"), (0, 0, 1));
}

/// The disk refuses the file's own archive, so the file goes on under a second name: the marks from before come to it, and are not taken away with
/// the copy that is not needed any more.
#[test]
fn marks_from_before_stay_where_a_refused_archive_goes_on_under_another_name() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let here = project("earlier-refused");
    let (_, own) = session_io::keys_of(&here, "README.md");
    let mut s = crate::lib_test::app_on(&here, &data, "README.md");
    s.read_open_now(true);
    let asked = offered(&dir, &here).expect("an offer");
    assert_eq!(take(&dir, &asked, &here, &[]).files.len(), 2);
    assert!(s.take_in_earlier_now() && !s.take_in_earlier_now(), "once");
    let writes = s.leave_open_file();
    let write = writes.iter().find(|w| w.key == session_io::second_key(&own)).expect("it is written under the second name");
    assert_eq!(write.holds, vec![session_io::earlier_key(&own)], "only the copy goes");
    assert_eq!(session::load(&write.bytes).expect("it reads").strokes.len(), 1);
}

/// What is in the window keeps its numbers when marks from before come: an agent at work on a conversation answers in that one.
#[test]
fn what_comes_from_before_is_numbered_after_what_is_here() {
    let data = written_by_the_release("one");
    let bytes = fs::read(dir_of(&data).join("src_lib.rs.azreview.zip")).expect("an archive");
    let here = project("earlier-numbers");
    let mut s = crate::lib_test::app_on(&here, &data, "src/lib.rs");
    s.add(session::load(&bytes).expect("it reads"));
    let ids = |s: &crate::AppState| (s.strokes.iter().map(|x| x.id).collect::<Vec<_>>(), s.notes.iter().map(|x| x.id).collect::<Vec<_>>());
    let first = ids(&s);
    let texts: Vec<String> = s.notes.iter().map(|n| n.text.clone()).collect();
    s.add(session::load(&bytes).expect("it reads"));
    let both = ids(&s);
    assert_eq!((&both.0[..1], &both.1[..1]), (&first.0[..], &first.1[..]));
    assert_eq!(s.notes[0].text, texts[0]);
    assert!(both.0[1] > both.0[0] && both.1[1] > both.1[0] && s.next_stroke_id > both.0[1] && s.next_note_id > both.1[1]);
    assert!(s.strokes[1].epoch > s.strokes[0].epoch && s.epoch > s.strokes[1].epoch);
}

/// Both versions are used for a while: what 0.2.0 writes after the first look is found, a file it had marked before and one it had not, and what
/// was taken already does not come twice.
#[test]
fn what_the_old_version_writes_later_is_offered_too() {
    let (data, later) = (written_by_the_release("one"), written_by_the_release("two"));
    let dir = dir_of(&data);
    let here = project("earlier-later");
    fs::write(here.join("notes.rs"), "pub const N: u32 = 1;\n").expect("a file");
    let asked = offered(&dir, &here).expect("an offer");
    assert_eq!(take(&dir, &asked, &here, &pairs(&asked, "b2")).marks, 3);
    turn_down(&dir, ".", &project("earlier-later-no")).expect("it is noted");
    // (README.md was opened since: its marks are in its own archive)
    fs::remove_file(data.join(session_io::earlier_key(&session_io::keys_of(&here, "README.md").1))).expect("it went with the write");
    // `two` is what the same program wrote in a later run: README.md has a second loop, notes.rs is new
    for name in ["README.md.azreview.zip", "notes.rs.azreview.zip"] {
        fs::copy(dir_of(&later).join(name), dir.join(name)).expect("a copy");
    }
    let asked = offered(&dir, &here).expect("it is asked again");
    assert_eq!((asked.files.as_slice(), asked.marks, asked.boards.len()), (&["README.md".to_string(), "notes.rs".to_string()][..], 3, 0));
    let _taken = take(&dir, &asked, &here, &[]);
    assert_eq!((offered(&dir, &here), look(&dir)), (None, look(&dir)));
}

/// A page that was read then and is not among the ones of today is missing, also when its file is known.
#[test]
fn a_page_that_did_not_come_is_missed() {
    let data = written_by_the_release("one");
    let dir = dir_of(&data);
    let here = project("earlier-pages");
    let root = here.to_string_lossy().into_owned();
    let asked = offered(&dir, &here).expect("an offer");
    let taken = take(&dir, &asked, &here, &[]);
    let note = fs::read(dir.join(FILE)).expect("the note");
    let write = |book: &crate::progress::Book| fs::write(dir.join(progress_store::file_name(&root)), progress_store::to_json(book, &root)).expect("the pages");
    let mut book = crate::progress::Book::default();
    for path in ["README.md", "src/lib.rs"] {
        book.entry(path).expect("room").seen.mark_range(5, 6);
    }
    write(&book);
    assert_eq!(offered_again(&dir, &here).map(|o| o.read), Some(2));
    fs::write(dir.join(FILE), &note).expect("as before");
    book.merge(read_here(taken.read.as_ref().expect("the pages"), &here));
    write(&book);
    assert_eq!(offered_again(&dir, &here).map(|o| o.read), Some(0), "only the board, which was given no place");
}
