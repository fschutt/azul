use std::path::PathBuf;

use azworkspace_core::{groups::day_of, groups_ops::sample_with_groups, limits::Limits, team_file::TeamFile};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::{self, Effect},
    ws_groups_file::{act, FileAct},
    ws_requests::RequestField,
    ws_requests_work::Me,
};

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn shared_in(ws: &mut Ws, place: Place) {
    ws.team.file = Some(TeamFile::new(place, "a1", "key"));
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

#[test]
fn a_folder_that_one_page_has_is_offered_by_the_others_and_each_one_once() {
    let mut ws = window();
    assert_eq!(known(&ws), Vec::<String>::new());
    shared_in(&mut ws, Place::Drive("d_1".to_string()));
    assert_eq!(known(&ws), Vec::<String>::new(), "a drive is no folder of this computer");
    shared_in(&mut ws, Place::Folder("//server/company".to_string()));
    ws.requests_ui.me = Some(Me { name: "Ada".to_string(), folder: "/srv/pages".to_string(), code: "1".to_string() });
    ws.workspace.folder = "//server/company".to_string();
    assert_eq!(known(&ws), ["//server/company", "/srv/pages"]);

    let which = Field::Requests(RequestField::Folder);
    let rows = Dom::create_div().with_children(DomVec::from_vec(question(&RefAny::new(()), &known(&ws), which.clone(), "", "folder")));
    for id in ["folder", "folder-browse", "folder-known-0", "folder-known-1"] {
        assert!(has_id(&rows, id), "{id}");
    }
    let _effects = ws_actions::reduce(&mut ws, Act::TakeFolder(which, "/srv/pages".to_string()));
    assert_eq!(ws.requests_ui.drafts.folder, "/srv/pages");
}

/// The groups file needs a folder and nothing of the mail backup, which asked for it once and wanted a bucket and a key before it kept one.
#[test]
fn the_folder_of_the_groups_file_is_given_without_a_mail_backup_and_outlives_one() {
    let mut ws = window();
    assert!(ws.publish_folder().is_none() && !ws.workspace.drive.is_complete());
    let _typed = ws_actions::reduce(&mut ws, Act::TakeFolder(Field::SharedFolder, " //server/company ".to_string()));
    let effects = ws_actions::reduce(&mut ws, act(FileAct::Keep));
    assert!(effects.contains(&Effect::Save));
    assert_eq!(ws.publish_folder(), Some(PathBuf::from("//server/company")));
    assert!(!ws.groups_ui.folder_open);
    let _removed = ws_actions::reduce(&mut ws, crate::ws_drive::act(crate::ws_drive::DriveAct::Remove));
    assert_eq!(ws.publish_folder(), Some(PathBuf::from("//server/company")));
}

#[test]
fn a_folder_that_is_none_is_not_kept() {
    let mut ws = window();
    ws.workspace.folder = "/srv/pages".to_string();
    let _open = ws_actions::reduce(&mut ws, act(FileAct::Folder));
    assert_eq!(ws.drafts.shared_folder, "/srv/pages");
    // a run that is no sample looks at the disk
    ws.services.sample_dns = None;
    for (typed, why) in [("", "azworkspace-folder-bad"), ("/tmp/bad\u{7}name", "azworkspace-folder-bad"), ("/azworkspace-test-no-such-folder", "azworkspace-folder-missing")] {
        ws.drafts.shared_folder = typed.to_string();
        let _kept = ws_actions::reduce(&mut ws, act(FileAct::Keep));
        assert_eq!(notice(&ws), Some(why), "{typed}");
        assert!(ws.groups_ui.folder_open, "the field stays to be corrected");
    }
    assert_eq!(ws.workspace.folder, "/srv/pages");
    let _back = ws_actions::reduce(&mut ws, act(FileAct::OldFolder));
    assert!(!ws.groups_ui.folder_open && ws.drafts.shared_folder.is_empty() && ws.notice.is_none());
    assert_eq!(ws.publish_folder(), Some(PathBuf::from("/srv/pages")), "the folder from before stays");
    assert_eq!(checked(&ws, &"f".repeat(FOLDER_MAX + 1)).unwrap_err().key, "azworkspace-folder-bad");
}
