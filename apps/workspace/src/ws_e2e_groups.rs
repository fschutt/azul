//! The scenes of the People section: the sample workspace with people and groups in it
//! (`sample_with_groups`), with the day fixed to the one it was made on, so that "until 10 Mar"
//! and "ends 5 Apr" stay where the pictures were drawn. The scenes of the other sections are in
//! `ws_e2e`.

use azworkspace_core::{
    admin_model::{Role, Workspace},
    groups::{day_of, GroupKind},
    groups_ops::sample_with_groups,
    groups_settings::{GroupsDoc, GroupsFile, GROUPS_FMT},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Act,
    ws_e2e::{press, reset},
    ws_groups::{GroupSheet, PeopleAct},
    ws_nav::Section,
};

/// The scenes this file makes.
const SCENES: [&str; 23] = [
    "people",
    "people-role-ask",
    "people-empty",
    "groups",
    "groups-release",
    "groups-everyone",
    "groups-limited",
    "permissions",
    "group-detail",
    "person-detail",
    "sheet-group-add",
    "sheet-group-new",
    "sheet-group-move",
    "sheet-group-rules",
    "sheet-group-rules-edit",
    "sheet-offboard",
    "groups-pilot",
    "sheet-group-delete",
    "groups-guests-up",
    "groups-guests-stay",
    "groups-guests-limited",
    "groups-file",
    "sheet-groups-import",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The address of a person of the sample, from the part before the `@`.
fn address(ws: &Ws, local: &str) -> String {
    ws.workspace.people.iter().find(|p| p.local_part == local).map(azworkspace_core::admin_model::Person::address).unwrap_or_default()
}

/// The id of the group with this name.
fn group(ws: &Ws, name: &str) -> String {
    ws.workspace.groups.groups.iter().find(|g| g.name == name).map(|g| g.id.clone()).unwrap_or_default()
}

/// The window on the sample with groups, on the tab `tab` of the People section.
fn start(ws: &mut Ws, tab: usize) {
    reset(ws, sample_with_groups());
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::People);
    ws.tab = tab;
}

/// Shows a group the way the form of the window does: a desktop marks it in the tree, a phone has
/// no room for the tree and the group together and opens the group as a sheet.
fn show_group(ws: &mut Ws, id: String) {
    ws.groups_ui.group = Some(id.clone());
    if ws.phone {
        ws.sheet = Sheet::Groups(GroupSheet::Detail { group: id });
    }
}

/// Opens a sheet as its button does.
fn open(ws: &mut Ws, sheet: GroupSheet) {
    press(ws, Act::People(PeopleAct::Sheet(sheet)));
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "people" => {
            start(ws, 0);
            ws.groups_ui.person = Some(address(ws, "ben"));
        }
        "people-role-ask" => {
            start(ws, 0);
            let ben = address(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            if ws.phone {
                ws.sheet = Sheet::Groups(GroupSheet::Person { address: ben });
            }
            press(ws, Act::People(PeopleAct::AskRole(Role::Admin)));
        }
        "people-empty" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
            ws.open_section(Section::People);
        }
        "groups" => {
            start(ws, 1);
            ws.groups_ui.group = Some(group(ws, "Docs team"));
        }
        "groups-release" => {
            start(ws, 1);
            let release = group(ws, "Release 2.0");
            show_group(ws, release);
        }
        "groups-everyone" => {
            start(ws, 1);
            let everyone = ws.workspace.groups.groups.iter().find(|g| g.kind == GroupKind::Everyone).map(|g| g.id.clone()).unwrap_or_default();
            show_group(ws, everyone);
        }
        "groups-limited" => {
            // a member of the workspace who is admin of one project: on the team above, every button is off
            start(ws, 1);
            ws.groups_ui.actor = Some(address(ws, "clara"));
            let docs = group(ws, "Docs team");
            show_group(ws, docs);
        }
        "groups-guests-up" => {
            // the default: Emil, a guest of Release 2.0, is among the people of the Docs team above it
            start(ws, 1);
            let docs = group(ws, "Docs team");
            show_group(ws, docs);
        }
        "groups-guests-stay" => {
            // the owner turned the switch off: Emil is only in Release 2.0
            start(ws, 1);
            press(ws, Act::People(PeopleAct::GuestsUp(false)));
            let docs = group(ws, "Docs team");
            show_group(ws, docs);
        }
        "groups-guests-limited" => {
            // a member of the workspace: the switch is there and off, and one line says why
            start(ws, 1);
            ws.groups_ui.actor = Some(address(ws, "clara"));
            let docs = group(ws, "Docs team");
            show_group(ws, docs);
        }
        "groups-file" => {
            // the card of the groups file, with the folder of the drive given
            start(ws, 1);
            ws.workspace.drive.folder = "/home/anna/AzDrive/team".to_string();
        }
        "sheet-groups-import" => {
            // a file of another computer that is newer than the groups here: the key came from the folder
            start(ws, 1);
            ws.workspace.drive.folder = "/home/anna/AzDrive/team".to_string();
            let mut groups = ws.workspace.groups.clone();
            groups.rev += 2;
            let file = GroupsFile { doc: GroupsDoc { fmt_ver: GROUPS_FMT, groups }, key_id: "3fa9c1d27b84e05a6c1f9d3b72e40a58".to_string(), own_key: false };
            ws.groups_ui.file = Some(file);
            ws.sheet = Sheet::Groups(GroupSheet::Import);
        }
        "groups-pilot" => {
            // an old project with nobody in it: the one group of the sample that can be deleted
            start(ws, 1);
            let pilot = group(ws, "Old pilot");
            show_group(ws, pilot);
        }
        "permissions" => start(ws, 2),
        "group-detail" => {
            start(ws, 1);
            let docs = group(ws, "Docs team");
            ws.groups_ui.group = Some(docs.clone());
            ws.sheet = Sheet::Groups(GroupSheet::Detail { group: docs });
        }
        "person-detail" => {
            start(ws, 0);
            let ben = address(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            ws.sheet = Sheet::Groups(GroupSheet::Person { address: ben });
        }
        "sheet-group-add" => {
            start(ws, 1);
            let docs = group(ws, "Docs team");
            ws.groups_ui.group = Some(docs.clone());
            open(ws, GroupSheet::Add { group: docs });
            ws.drafts.group_query = "dora".to_string();
            let dora = address(ws, "dora");
            press(ws, Act::People(PeopleAct::PickPerson(dora)));
        }
        "sheet-group-new" => {
            start(ws, 1);
            let docs = group(ws, "Docs team");
            ws.groups_ui.group = Some(docs.clone());
            open(ws, GroupSheet::New { parent: Some(docs), rename: None });
            ws.drafts.group_name = "Handbook".to_string();
        }
        "sheet-group-move" => {
            start(ws, 1);
            let sales = group(ws, "Sales");
            ws.groups_ui.group = Some(sales.clone());
            open(ws, GroupSheet::Move { group: sales });
            let engineering = group(ws, "Engineering");
            press(ws, Act::People(PeopleAct::PickTarget(Some(engineering))));
        }
        "sheet-group-rules" => {
            start(ws, 1);
            let docs = group(ws, "Docs team");
            ws.groups_ui.group = Some(docs.clone());
            open(ws, GroupSheet::Rules { group: docs, edit: false });
        }
        "sheet-group-rules-edit" => {
            start(ws, 1);
            let docs = group(ws, "Docs team");
            ws.groups_ui.group = Some(docs.clone());
            open(ws, GroupSheet::Rules { group: docs, edit: true });
        }
        "sheet-offboard" => {
            start(ws, 0);
            let dora = address(ws, "dora");
            ws.groups_ui.person = Some(dora.clone());
            open(ws, GroupSheet::Offboard { address: dora });
        }
        "sheet-group-delete" => {
            start(ws, 1);
            let pilot = group(ws, "Old pilot");
            ws.groups_ui.group = Some(pilot.clone());
            open(ws, GroupSheet::Delete { group: pilot });
        }
        other => return Err(format!("no scene named {other} in the People section")),
    }
    Ok(())
}
