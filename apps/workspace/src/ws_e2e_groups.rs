//! The scenes of the People section: the sample workspace with people and groups in it
//! (`sample_with_groups`), with the day fixed to the one it was made on, so that "until 10 Mar"
//! and "ends 5 Apr" stay where the pictures were drawn. The scenes of the other sections are in
//! `ws_e2e`.

use std::sync::Arc;

use azworkspace_core::{
    access::{fake::FakeSystems, Place, Ref, RefKind},
    admin_model::{Mailbox, Person, Role, Workspace},
    groups::{day_of, GroupKind},
    groups_ops::sample_with_groups,
    groups_settings::{groups_doc, GroupsDoc, GroupsFile, GROUPS_FMT},
};

use crate::{
    ws::{Sheet, Ws},
    ws_access::AccessAct,
    ws_actions::{Act, Effect},
    ws_e2e::{press, reset},
    ws_groups::{GroupSheet, PeopleAct},
    ws_jobs::WsJob,
    ws_nav::Section,
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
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
    "access-open",
    "sheet-access",
    "sheet-access-owner",
    "sheet-access-lost",
    "sheet-access-change",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The id of a person of the sample, from the part before the `@`.
fn person(ws: &Ws, local: &str) -> String {
    ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == local)).map(|p| p.id.clone()).unwrap_or_default()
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

/// The time of the scenes.
const NOW: u64 = 1_800_000_000;

/// The systems of a sample: Ben runs a server and has something at each place, one key belongs to nobody.
pub(crate) fn sample_systems(ws: &Ws) -> FakeSystems {
    let world = FakeSystems::new();
    let mut asked = false;
    for place in crate::ws_access::all_places(ws) {
        world.place(&place);
        match &place {
            Place::Mail { .. } => {
                // a mail server knows nobody but by the address
                for who in ws.workspace.people.iter().filter_map(Person::address) {
                    world.door(&place, Ref::new(RefKind::Mailbox, who.as_str(), "first"), Some(&who), "password");
                }
                let clara = ws.workspace.person(&person(ws, "clara")).and_then(Person::address).unwrap_or_default();
                world.door(&place, Ref::new(RefKind::AppPassword, "c/2", format!("Scanner ({clara})")), Some(&clara), "app password");
            }
            Place::Shell { .. } => {
                world.door(&place, Ref::new(RefKind::SshKey, "SHA256:bens-laptop", "root: ssh-ed25519 ben@laptop"), None, "ben's key");
                world.door(&place, Ref::new(RefKind::SshKey, "SHA256:nobody", "root: ssh-ed25519 old-deploy"), None, "a key");
            }
            Place::Mesh => world.door(&place, Ref::new(RefKind::Machine, "ben-desktop", "ben-desktop"), None, "a machine"),
            Place::Pages => world.door(&place, bens_pages(), None, "a page"),
            Place::DeployKeys { .. } if !asked => {
                asked = true;
                for item in bens_keys() {
                    world.door(&place, item, Some(&person(ws, "ben")), "a deploy key");
                }
            }
            _ => {}
        }
    }
    world
}

/// Gives the sample its systems, and Ben what an admin has.
fn access(ws: &mut Ws) {
    let ben = person(ws, "ben");
    let _ = ws.workspace.set_role(&ben, Role::Admin);
    for person in &mut ws.workspace.people {
        if let Some(mail) = &mut person.mail {
            mail.mailbox = Mailbox::Yes;
        }
        if person.id == ben {
            person.account = Some("ac-ben".to_string());
        }
    }
    ws.access_ui.now = Some(NOW);
    ws.workspace.access.day = ws.today();
    // a place somebody is known to be at is one of the places
    let _ = ws.workspace.access.assign(&Place::Pages, bens_pages(), &ben, "Laptop", "", NOW);
    // no device: which one has a copy of a deploy key is on no list
    let site = Place::DeployKeys { host: "www.example.org".to_string(), network: "main".to_string() };
    for key in bens_keys() {
        let _ = ws.workspace.access.assign(&site, key, &ben, "", "", NOW);
    }
    let world = sample_systems(ws);
    let places = crate::ws_access::all_places(ws);
    for (at, place) in places.iter().filter(|p| matches!(p, Place::Shell { .. })).enumerate() {
        let device = if at == 0 { "Laptop" } else { "Desktop" };
        let _ = ws.workspace.access.assign(place, Ref::new(RefKind::SshKey, "SHA256:bens-laptop", "root: ssh-ed25519 ben@laptop"), &ben, device, "", NOW);
    }
    if places.contains(&Place::Mesh) {
        let _ = ws.workspace.access.assign(&Place::Mesh, Ref::new(RefKind::Machine, "ben-desktop", "ben-desktop"), &ben, "Desktop", "", NOW);
    }
    ws.access_ui.stand_in = Some(Arc::new(world));
}

/// The deploy keys that Ben made.
fn bens_keys() -> Vec<Ref> {
    vec![Ref::new(RefKind::DeployKey, "3c".repeat(32), "GitHub previews, last used 15 January 2027"), Ref::new(RefKind::DeployKey, "a7".repeat(32), "Release job, never used")]
}

/// The key that Ben signs his pages with.
fn bens_pages() -> Ref {
    Ref::new(RefKind::PageSender, "be".repeat(32), "Ben Example")
}

/// Does an act and what the workers would do for it, with each answer they give on the way.
fn act_now(ws: &mut Ws, act: Act) {
    let jobs = |effects: Vec<Effect>| effects.into_iter().filter_map(|e| if let Effect::Job(job) = e { Some(*job) } else { None }).collect::<Vec<_>>();
    let effects = crate::ws_actions::reduce(ws, act);
    // a scene writes no file: it goes on as if it had
    let mut save = effects.contains(&Effect::Save);
    let mut queue = jobs(effects);
    loop {
        if std::mem::take(&mut save) {
            queue.extend(crate::ws_access::saved(ws, Ok(()), false).jobs);
        }
        let Some(job) = queue.pop() else { break };
        let mut heard = Vec::new();
        let limits = ws.limits.clone();
        if !matches!(job, WsJob::Access(_)) {
            continue;
        }
        let last = crate::ws_jobs::run_with(job, &limits, &mut |answer| heard.push(answer));
        for answer in heard.into_iter().chain([last]) {
            let next = crate::ws_jobs::apply(ws, answer);
            save |= next.save;
            queue.extend(next.jobs);
        }
    }
    let _none = ws.recount(&[]);
    ws.busy = None;
}

/// Opens the sheet of a removal with the answers of every place in it.
fn ask_removal(ws: &mut Ws, who: &str) {
    act_now(ws, Act::People(PeopleAct::Sheet(GroupSheet::Offboard { person: who.to_string() })));
    let anna = person(ws, "anna");
    act_now(ws, Act::Access(AccessAct::Successor(anna)));
}

/// A person leaves while the last server is off.
fn leave(ws: &mut Ws, local: &str) {
    let who = person(ws, local);
    ask_removal(ws, &who);
    let last = crate::ws_access::all_places(ws).into_iter().rfind(|p| matches!(p, Place::Shell { .. }));
    if let (Some(place), Some(world)) = (last, &ws.access_ui.stand_in) {
        world.switch(&place, false);
    }
    let c2 = Ref::new(RefKind::AppPassword, "c/2", "");
    act_now(ws, Act::Access(AccessAct::Choose { items: vec![c2], stay: false }));
    act_now(ws, Act::Access(AccessAct::Choose { items: bens_keys(), stay: false }));
    act_now(ws, Act::People(PeopleAct::Offboard(who)));
    ws.notice = None;
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "people" => {
            start(ws, 0);
            ws.groups_ui.person = Some(person(ws, "ben"));
        }
        "people-role-ask" => {
            start(ws, 0);
            let ben = person(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            if ws.phone {
                ws.sheet = Sheet::Groups(GroupSheet::Person { person: ben });
            }
            let ask = PeopleAct::AskRole { person: person(ws, "ben"), role: Role::Admin };
            press(ws, Act::People(ask));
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
            ws.groups_ui.actor = Some(person(ws, "clara"));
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
            ws.groups_ui.actor = Some(person(ws, "clara"));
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
            let file = GroupsFile { doc: GroupsDoc { fmt_ver: GROUPS_FMT, groups, people: groups_doc(&ws.workspace).people }, key_id: "3fa9c1d27b84e05a6c1f9d3b72e40a58".to_string(), own_key: false };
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
            let ben = person(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            ws.sheet = Sheet::Groups(GroupSheet::Person { person: ben });
        }
        "sheet-group-add" => {
            start(ws, 1);
            let docs = group(ws, "Docs team");
            ws.groups_ui.group = Some(docs.clone());
            open(ws, GroupSheet::Add { group: docs });
            ws.drafts.group_query = "dora".to_string();
            let dora = person(ws, "dora");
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
            access(ws);
            let ben = person(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            ask_removal(ws, &ben);
        }
        "access-open" | "sheet-access" => {
            start(ws, 0);
            access(ws);
            leave(ws, "ben");
            if name == "access-open" {
                ws.sheet = Sheet::None;
            }
        }
        "sheet-access-owner" => {
            start(ws, 0);
            access(ws);
            act_now(ws, Act::Access(AccessAct::Look));
            if let Some((place, item)) = crate::ws_access::unassigned(ws).into_iter().next() {
                press(ws, Act::Access(AccessAct::AskOwner { place, item }));
            }
            let clara = person(ws, "clara");
            press(ws, Act::Access(AccessAct::PickOwner(clara)));
        }
        "sheet-access-lost" => {
            start(ws, 0);
            access(ws);
            let ben = person(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            act_now(ws, Act::Access(AccessAct::Look));
            open(ws, GroupSheet::Lost { person: ben, device: "Laptop".to_string() });
        }
        "sheet-access-change" => {
            start(ws, 0);
            access(ws);
            act_now(ws, Act::Access(AccessAct::Look));
            let ben = person(ws, "ben");
            ws.groups_ui.person = Some(ben.clone());
            press(ws, Act::People(PeopleAct::AskRole { person: ben, role: Role::Member }));
            press(ws, Act::People(PeopleAct::ConfirmRole));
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
