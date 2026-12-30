use std::path::PathBuf;

use azul_storage::testing::TempDir;

use crate::{
    actions::{
        drive_in_view, drive_of_root, file_paths, forget_places, refused_read_only, refused_while_picking,
        system_files_to_paste, unmarked_text,
        Action,
    },
    browse::Place,
    fileops::TransferKind,
    scene::DriveScene,
    ClipboardItems, UndoOp,
};

/// On a USB stick with FAT Windows starts a downloaded program without its question, and nobody said so. A photo there is no news.
#[test]
fn a_person_hears_that_a_program_lost_its_security_question() {
    let keys = |names: &[&str]| names.iter().map(|name| String::from(*name)).collect::<Vec<_>>();
    assert!(unmarked_text(&keys(&["Holiday/beach.jpg", "Holiday/README"])).is_none());
    assert!(unmarked_text(&keys(&["Holiday/beach.jpg", "Tools/setup.exe"])).is_some());
}

/// A cut of a browsed source offered a move that could only fail half done (the copy landed, the
/// delete was refused), and "Hide selected items" one failed rename per item.
#[test]
fn a_browsed_source_refuses_everything_that_would_take_an_item_out_of_it() {
    for action in [
        Action::Cut,
        Action::MoveToMenu,
        Action::MoveTo(Place::ThisPc),
        Action::ChooseLocation(TransferKind::Move),
        Action::HideSelected,
        Action::Delete,
        Action::Rename,
    ] {
        assert!(refused_read_only(&action), "{action:?}");
    }
    for action in [
        Action::Copy,
        Action::CopyToMenu,
        Action::ChooseLocation(TransferKind::Copy),
        Action::Download,
        Action::Open,
    ] {
        assert!(!refused_read_only(&action), "{action:?}");
    }
}

#[test]
fn a_picker_changes_no_file_but_makes_a_new_folder_to_save_into() {
    for action in [
        Action::HideSelected,
        Action::RestoreFromTrash,
        Action::Versions,
        Action::Rename,
        Action::Delete,
        Action::Undo,
    ] {
        assert!(refused_while_picking(&action), "{action:?}");
    }
    assert!(!refused_while_picking(&Action::NewFolder));
    assert!(!refused_while_picking(&Action::Open));
}

/// The same folder added twice was two drives with the same files.
#[test]
fn a_folder_that_is_a_drive_already_is_found_by_its_root_alone() {
    let tmp = TempDir::new("drive-of-root");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join("Music")).unwrap();
    let roots: Vec<(String, PathBuf)> = vec![(String::from("home"), home.clone())];
    assert_eq!(drive_of_root(&home, &roots).as_deref(), Some("home"));
    assert_eq!(
        drive_of_root(&home.join("Music"), &roots),
        None,
        "a folder inside a drive may be a drive of its own"
    );
}

#[test]
fn a_removed_drive_takes_its_places_its_clipboard_and_its_undo_with_it() {
    let tmp = TempDir::new("forget-places");
    let mut s = DriveScene {
        sandbox: Some(tmp.path().join("sandbox").to_string_lossy().into_owned()),
        ..DriveScene::default()
    }
    .into_state()
    .expect("an empty scene makes a state");
    let here = Place::folder("home", "docs/");
    s.recent = vec![Place::folder("bucket", "mail/"), here.clone()];
    s.history.visit(Place::folder("bucket", ""));
    s.clipboard = Some(ClipboardItems {
        drive: String::from("bucket"),
        items: Vec::new(),
        cut: true,
    });
    let made = |drive: &str| UndoOp::Create {
        drive: drive.to_string(),
        key: String::from("New folder/"),
    };
    s.undo = vec![made("home"), made("bucket")];

    forget_places(&mut s, "bucket");
    assert_eq!(s.recent, vec![here]);
    assert!(!s.history.can_go_back());
    assert!(s.clipboard.is_none());
    let left: Vec<&str> = s.undo.iter().map(UndoOp::drive).collect();
    assert_eq!(left, ["home"]);
}

/// A drive selected on This PC stayed the one "Drive properties" and "Remove drive" were for while
/// another drive was open.
#[test]
fn the_open_drive_is_the_one_meant_not_the_one_selected_before() {
    let tmp = TempDir::new("drive-in-view");
    let mut s = DriveScene {
        sandbox: Some(tmp.path().join("sandbox").to_string_lossy().into_owned()),
        ..DriveScene::default()
    }
    .into_state()
    .expect("an empty scene makes a state");
    let azlin = s.slot_index(crate::DATA_ID);
    assert!(azlin.is_some());
    s.selected_drive = azlin;
    s.place = Place::ThisPc;
    assert_eq!(drive_in_view(&s), azlin);
    s.place = Place::folder(crate::HOME_ID, "");
    assert_eq!(drive_in_view(&s), s.slot_index(crate::HOME_ID));
}

/// A copied file could be pasted in AzDrive alone: the system's clipboard gets its path.
#[test]
fn copied_items_are_offered_to_other_apps_by_their_paths() {
    let root = PathBuf::from("/home/ada");
    let paths = file_paths(&root, &[String::from("docs/a.txt"), String::from("Music/")]);
    let want = [root.join("docs").join("a.txt"), root.join("Music")];
    let want: Vec<String> = want.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    assert_eq!(paths, want);
}

/// Files copied in Finder could not be pasted: "Clipboard is empty". They are, unless something was
/// cut here or the system's clipboard names what was copied here.
#[test]
fn files_copied_in_another_app_are_pasted_and_a_cut_here_is_meant() {
    let files = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).to_string()).collect() };
    let theirs = files(&["/tmp/a.txt"]);
    assert_eq!(system_files_to_paste(None, theirs.clone()), Some(theirs.clone()));
    assert_eq!(system_files_to_paste(None, Vec::new()), None);
    assert_eq!(system_files_to_paste(Some((false, theirs.clone())), theirs.clone()), None);
    let mine = files(&["/home/ada/b.txt"]);
    assert_eq!(
        system_files_to_paste(Some((false, mine.clone())), theirs.clone()),
        Some(theirs.clone()),
        "copied there after the copy here"
    );
    assert_eq!(system_files_to_paste(Some((true, mine)), theirs.clone()), None, "a cut here");
    assert_eq!(system_files_to_paste(Some((false, Vec::new())), theirs), None, "a cloud drive's items");
}
