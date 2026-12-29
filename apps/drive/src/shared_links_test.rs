//! The home folder has a synced folder in it, and another member put links there that lead out of it. The window opens, prints, hands over and sends
//! nothing of what they lead to.

use std::{fs, os::unix::fs::symlink, path::PathBuf};

use azcloud_kit::sync::session::SyncSetup;
use azul_appkit::l10n::{Phrase, Text};
use azul_storage::{links::LEADS_OUT, testing::TempDir, Drive as _, DriveError, ListRequest};

use crate::{
    actions::paths_to_print,
    browse::{entries_of, Place},
    l10n::drive_error_text,
    open_slot,
    scene::DriveScene,
    DriveState, HOME_ID,
};

fn leads_out<T>(result: Result<T, DriveError>) -> bool {
    matches!(result, Err(DriveError::InvalidKey { reason, .. }) if reason == LEADS_OUT)
}

/// A window, the place of its home drive, and the folder `Team` in it. `private/` lies beside the home folder.
fn window(tmp: &TempDir) -> (DriveState, usize, PathBuf) {
    let sandbox = Some(tmp.path().join("sandbox").to_string_lossy().into_owned());
    let s = DriveScene { sandbox, ..DriveScene::default() }.into_state().unwrap_or_else(|why| panic!("no state: {why}"));
    let index = s.slot_index(HOME_ID).expect("the home drive");
    let home = s.local_root(index).expect("its folder");
    let (team, private) = (home.join("Team"), tmp.path().join("private"));
    fs::create_dir_all(&team).unwrap();
    fs::create_dir_all(&private).unwrap();
    fs::write(private.join("tax.pdf"), b"secret").unwrap();
    fs::write(team.join("plan.pdf"), b"plan").unwrap();
    symlink(&private, team.join("papers")).unwrap();
    symlink(private.join("tax.pdf"), team.join("agenda.pdf")).unwrap();
    symlink("plan.pdf", team.join("latest.pdf")).unwrap();
    // the person's own link, beside the synced folder
    symlink(&private, home.join("Mine")).unwrap();
    (s, index, team)
}

#[test]
fn the_window_follows_no_link_out_of_a_synced_folder() {
    let tmp = TempDir::new("azdrive-shared-links");
    let (mut s, index, team) = window(&tmp);
    let drive = open_slot(&mut s, index).expect("the home drive opens");
    assert_eq!(drive.get("Team/agenda.pdf").unwrap(), b"secret", "no drive writes into the folder: the link is the person's");

    // synced after the drive was opened
    s.settings.synced.push(SyncSetup::new("team", "", &team));
    assert!(s.local_dir(index, "Team/").is_some());
    for key in ["Team/papers/", "Team/papers/tax.pdf", "Team/agenda.pdf"] {
        assert!(leads_out(s.local_item(index, key)), "{key}: a path for the list, the share sheet, a page, another app");
        assert_eq!(s.local_dir(index, key), None, "{key}");
        assert_eq!(drive.local_path(key), None, "{key}: Open, the preview of a film");
    }
    assert!(leads_out(drive.list(&ListRequest::folder("Team/papers/"))), "the list of the folder");
    assert!(leads_out(drive.get("Team/agenda.pdf")), "the preview, an archive");
    assert!(leads_out(s.folder_drive(&team).get("agenda.pdf")), "an upload from the folder");

    let said = drive_error_text(&s.local_item(index, "Team/papers/").unwrap_err());
    assert_eq!(said, Text::from(Phrase::new("azdrive-err-link-out").arg("name", "papers")));

    // what is in the folder, and what is the person's, is there as before
    for key in ["Team/latest.pdf", "Mine/tax.pdf"] {
        assert!(s.local_dir(index, key).is_some_and(|path| path.is_file()), "{key}");
        assert!(drive.get(key).is_ok(), "{key}");
    }
}

#[test]
fn print_takes_no_link_out_of_a_synced_folder() {
    let tmp = TempDir::new("azdrive-print-links");
    let (mut s, index, team) = window(&tmp);
    s.settings.synced.push(SyncSetup::new("team", "", &team));
    let drive = open_slot(&mut s, index).expect("the home drive opens");
    s.place = Place::folder(HOME_ID, "Team/");
    s.entries = entries_of(&drive.list(&ListRequest::folder("Team/")).unwrap(), "Team/");
    let select = |s: &mut DriveState, keys: &[&str]| {
        s.selection.set(keys.iter().map(ToString::to_string).collect());
        assert_eq!(s.selected_entries().len(), keys.len(), "the list shows the links");
    };
    select(&mut s, &["Team/latest.pdf", "Team/plan.pdf"]);
    assert_eq!(paths_to_print(&s, index).unwrap().len(), 2);
    select(&mut s, &["Team/agenda.pdf", "Team/plan.pdf"]);
    assert!(leads_out(paths_to_print(&s, index)));
}
