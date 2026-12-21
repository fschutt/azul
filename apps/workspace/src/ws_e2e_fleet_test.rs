//! The scenes, and the walk of a new owner: from a workspace with nothing in it to a server, a page and a database, with the
//! buttons and the typed texts only. No draft is set from outside, so a form that needs one the person never typed fails here.

use azul_storage::testing::TempDir;
use azworkspace_core::{connect::ConnectFix, limits::Limits};

use super::*;
use crate::{
    ws::Services,
    ws_connect::Row,
    ws_guide::Step as Guide,
};

/// A window with nothing in it, and its folder.
fn empty() -> (TempDir, Ws) {
    let dir = TempDir::new("workspace-walk");
    let ws = Ws::with(dir.path().to_path_buf(), Workspace::default(), Limits::default(), Services::sample(), None);
    (dir, ws)
}

fn type_in(ws: &mut Ws, field: Field, text: &str) {
    ws.keep_draft(&field, text);
}

/// The question about the host key is answered with yes.
fn confirm(ws: &mut Ws) {
    assert!(matches!(ws.sheet, Sheet::HostKey { changed: false, .. }), "the key of the server is shown: {:?}", ws.sheet);
    press(ws, Act::ConfirmHostKey);
}

#[test]
fn every_scene_is_in_the_list_and_has_its_sheet() {
    let _words = crate::l10n::in_english();
    for name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name}");
        scene(&mut empty().1, name);
    }
    let (_dir, mut ws) = empty();
    scene(&mut ws, "file-pushed");
    assert!(matches!(ws.sheet, Sheet::File(_)) && ws.file_ui.steps.len() == 2);
    scene(&mut ws, "connect-first");
    assert_eq!(ws.connect_ui.not_ready.len(), 2);
    scene(&mut ws, "connect-by-hand");
    assert!(matches!(&ws.connect_ui.rows[4], Row::Failed(stop) if stop.fix == ConnectFix::ReplaceCertificate));
    scene(&mut ws, "connect-done");
    assert!(ws.connect_ui.rows.iter().all(|row| matches!(row, Row::Done | Row::Skipped)), "{:?}", ws.connect_ui.rows);
    scene(&mut ws, "page-database-done");
    assert_eq!((ws.workspace.databases.list.len(), ws.sheet == Sheet::None), (1, true), "{:?}", ws.notice);
    scene(&mut ws, "first-code");
    assert!(matches!(ws.sheet, Sheet::HostKey { .. }));
    scene(&mut ws, "first-server");
    assert_eq!((ws.workspace.servers.len(), ws.sheet == Sheet::None), (1, true));
    scene(&mut ws, "fleet-taken-back");
    assert!(ws.sheet == Sheet::None && !crate::ws_host_fleet::lines(&ws).is_empty());
    scene(&mut ws, "fleet-failed");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-fleet-stopped"));
}

#[test]
fn a_new_owner_adds_a_server_from_the_guide_with_nothing_filled_in() {
    let (_dir, mut ws) = empty();
    press(&mut ws, Act::Start(Guide::Runner));
    assert_eq!(ws.sheet, Sheet::AddServer);
    press(&mut ws, Act::SubmitServer);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-server-needs-key"));
    press(&mut ws, Act::MakeKey);
    assert!(ws.pending_key.is_some() && ws.sheet == Sheet::AddServer && ws.notice.is_none());
    type_in(&mut ws, Field::ServerName, "vps1");
    type_in(&mut ws, Field::ServerHost, "203.0.113.7");
    press(&mut ws, Act::SubmitServer);
    confirm(&mut ws);
    let server = ws.workspace.servers[0].clone();
    assert!(server.host_key.is_some() && (server.port, server.user.as_str()) == (22, "root"));
}

#[test]
fn from_an_empty_window_over_the_update_to_a_connected_page() {
    let (_dir, mut ws) = empty();
    ws.services.backends.fleet = Arc::new(FakeFleet::new());
    ws.services.backends.pages = Arc::new(FakePages::new(azul_appkit::update::unix_now()));
    connect_world(&mut ws);
    press(&mut ws, Act::Fleet(FleetAct::Import(FOLDER.to_string())));
    press(&mut ws, Act::CloseSheet);
    press(&mut ws, Act::File(FileAct::Open(FILE.to_string())));
    press(&mut ws, Act::File(FileAct::Push));
    press(&mut ws, Act::CloseSheet);
    let page = ws.workspace.page_of_file(FILE).expect("the page of the file").id.clone();
    // the way of the person, twice: the second time the servers are up to date
    let walk = |ws: &mut Ws| {
        press(ws, Act::PageConnect(ConnectAct::Open { page: page.clone() }));
        press(ws, Act::PageConnect(ConnectAct::Find));
        press(ws, Act::PageConnect(ConnectAct::Go(ConnectSheet::Credentials { page: page.clone() })));
        press(ws, Act::PageConnect(ConnectAct::Go(ConnectSheet::Target { page: page.clone() })));
        type_in(ws, Field::PageConnect(ConnectField::Source), FILE);
        press(ws, Act::PageConnect(ConnectAct::Start));
    };
    walk(&mut ws);
    assert_eq!(ws.sheet, Sheet::PageConnect(ConnectSheet::Target { page: page.clone() }), "nothing is started on old servers");
    assert_eq!(ws.connect_ui.not_ready.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["vps1", "vps2"]);
    press(&mut ws, Act::PageConnect(ConnectAct::OpenUpdates));
    assert_eq!(ws.view(), crate::ws_nav::View::Fleet);
    press(&mut ws, Act::Fleet(FleetAct::Update(None)));
    walk(&mut ws);
    assert_eq!(ws.sheet, Sheet::PageConnect(ConnectSheet::Progress { page: page.clone() }));
    let last = |ws: &Ws| ws.connect_ui.rows[4].clone();
    assert!(matches!(last(&ws), Row::Failed(stop) if stop.fix == ConnectFix::ReplaceCertificate), "{:?}", ws.connect_ui.rows);
    press(&mut ws, Act::PageConnect(ConnectAct::ReplaceCertificate));
    assert_eq!(last(&ws), Row::Done);
    assert!(matches!(ws.connect_ui.kinds[&page][0].1, CertKind::Kept { .. }));
}

#[test]
fn a_question_that_was_left_comes_back_with_check_now() {
    let (_dir, mut ws) = empty();
    press(&mut ws, Act::Start(Guide::Runner));
    press(&mut ws, Act::MakeKey);
    type_in(&mut ws, Field::ServerHost, "203.0.113.7");
    press(&mut ws, Act::SubmitServer);
    press(&mut ws, Act::CloseSheet);
    let id = ws.workspace.servers[0].id.clone();
    assert!(ws.workspace.servers[0].host_key.is_none());
    press(&mut ws, Act::CheckServer(id));
    confirm(&mut ws);
    assert!(ws.workspace.servers[0].host_key.is_some());
}

#[test]
fn the_first_setup_goes_from_its_first_page_to_the_look_at_the_server() {
    let (_dir, mut ws) = empty();
    press(&mut ws, Act::Resume);
    let page = |ws: &Ws| ws.workspace.onboarding.page;
    use azworkspace_core::admin_model::{Goal, Page};
    press(&mut ws, Act::Next);
    press(&mut ws, Act::Choose(Goal::Mail));
    press(&mut ws, Act::Next);
    press(&mut ws, Act::SkipStorage);
    // the web address has scenes of its own; the person may come from the rail
    ws.workspace.onboarding.page = Page::Server;
    type_in(&mut ws, Field::ServerHost, "203.0.113.7");
    press(&mut ws, Act::Next);
    assert_eq!((page(&ws), ws.notice.is_none()), (Page::Key, true), "the port and the user of most servers need not be typed");
    press(&mut ws, Act::MakeKey);
    assert_eq!(ws.sheet, Sheet::None, "no second form over the page");
    press(&mut ws, Act::Next);
    assert_eq!(page(&ws), Page::Fingerprint);
    confirm(&mut ws);
    assert_eq!(page(&ws), Page::HostCheck);
}

#[test]
fn a_wrong_address_in_the_setup_is_corrected_with_back() {
    let (_dir, mut ws) = empty();
    use azworkspace_core::admin_model::Page;
    press(&mut ws, Act::Resume);
    ws.workspace.onboarding.page = Page::Server;
    type_in(&mut ws, Field::ServerHost, "203.0.113.99");
    press(&mut ws, Act::Next);
    press(&mut ws, Act::MakeKey);
    press(&mut ws, Act::Next);
    let first = ws.workspace.onboarding.server.clone().unwrap();
    press(&mut ws, Act::Back);
    press(&mut ws, Act::Back);
    type_in(&mut ws, Field::ServerHost, "203.0.113.7");
    press(&mut ws, Act::Next);
    press(&mut ws, Act::Next);
    let second = ws.workspace.onboarding.server.clone().unwrap();
    assert_ne!(first, second);
    assert_eq!(ws.workspace.servers.iter().map(|s| s.host.as_str()).collect::<Vec<_>>(), ["203.0.113.7"]);
    assert!(ws.workspace.servers[0].key.is_some(), "the key that was made is kept");
}

#[test]
fn a_new_owner_may_open_every_start_of_the_guide() {
    for step in crate::ws_guide::STEPS {
        let (_dir, mut ws) = empty();
        press(&mut ws, Act::Start(step));
        assert!(ws.notice.is_none(), "{step:?}: {:?}", ws.notice);
    }
    let (_dir, ws) = empty();
    let pre = crate::ws_host::Pre::of(&ws);
    let f = crate::ws_host::facts!(ws, pre, true);
    assert!(f.may_manage_servers(&ws.workspace));
}

#[test]
fn a_person_without_a_mailbox_role_is_no_owner() {
    let (_dir, mut ws) = empty();
    let limits = Limits::default();
    ws.workspace.add_domain("example.org", &limits).unwrap();
    ws.workspace.add_person("Ben", "ben", "example.org", azworkspace_core::admin_model::Role::Owner, &limits).unwrap();
    // now there is an owner by name: somebody who is not in the list may nothing
    assert_eq!(ws.workspace.acting_role("eve@example.org"), None);
    assert_eq!(ws.workspace.acting_role(""), None);
    assert_eq!(ws.workspace.acting_role("ben@example.org"), Some(azworkspace_core::admin_model::Role::Owner));
}

#[test]
fn sign_out_leaves_no_secret_behind_and_stops_what_follows() {
    let (_dir, mut ws) = empty();
    type_in(&mut ws, Field::KeyText, "a private key");
    type_in(&mut ws, Field::CfToken, "a token");
    type_in(&mut ws, Field::VmToken, "a token");
    ws.connect_ui.token = Some(azworkspace_core::stalwart_plan::Secret::new("t"));
    ws.sheet = Sheet::Password { address: "a@example.org".to_string(), password: "p".to_string() };
    let flow = ws.connect_ui.flow;
    ws.lock();
    assert_eq!((ws.sheet, ws.pending_key.is_none(), ws.connect_ui.token.is_none()), (Sheet::None, true, true));
    assert!(ws.drafts.key_text.is_empty() && ws.drafts.cf_token.is_empty() && ws.drafts.vm_token.is_empty());
    assert!(ws.connect_ui.flow > flow, "an answer of the flow of before goes nowhere");
    assert!(!ws.services.gate.is_open());
}

#[test]
fn one_save_at_a_time_and_none_over_a_newer_file() {
    let (_dir, mut ws) = empty();
    assert!(ws.take_save().is_some());
    assert!(ws.take_save().is_none(), "one runs");
    let next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::Saved(Ok(())));
    assert!(next.save, "the change since then is saved now");
    assert!(ws.take_save().is_some());
    let next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::Saved(Ok(())));
    assert!(!next.save);
    ws.unreadable = Some(Words::new("azworkspace-model-newer"));
    assert!(ws.take_save().is_none());
}

/// Finding 9 of the usability review: the usual rented server runs already and knows a password, not the key.
#[test]
fn a_server_that_refuses_the_key_offers_the_sign_in_with_its_password() {
    use azworkspace_core::checks::Fix;
    let (_dir, mut ws) = empty();
    scene(&mut ws, "first-server");
    let id = ws.workspace.servers[0].id.clone();
    let refused = |key: &str| crate::ws_jobs::no_connection(Words::new(key).arg("host", "vps1").arg("user", "root"));
    assert_eq!(refused("azworkspace-ssh-unreachable").fix, None);
    ws.workspace.servers[0].checks = vec![refused("azworkspace-ssh-auth-failed")];
    assert_eq!(ws.workspace.servers[0].checks[0].fix, Some(Fix::AddKey));
    // from the line on the Overview and on the page of the server
    press(&mut ws, Act::Fix(format!("server:{id}:connect")));
    assert!(matches!(&ws.sheet, Sheet::Ssh(_)), "{:?}", ws.sheet);
}

/// Finding 16 of the usability review: a path is picked in the dialog of the system, and typed only by who wants to.
#[test]
fn browse_asks_for_the_dialog_of_the_field_it_stands_beside() {
    use crate::ws_actions::PathKind;
    let (_dir, mut ws) = empty();
    let field = Field::Databases(DatabaseField::CaFile);
    let effects = reduce(&mut ws, Act::Browse(field.clone(), PathKind::File));
    assert_eq!((effects, ws.browsing.clone()), (vec![Effect::Browse(PathKind::File)], Some(field)));
}

/// Finding 20 of the usability review, in the window: a wrong address is corrected in the form of the server, and the new one is asked
/// for its key.
#[test]
fn a_wrong_address_of_a_server_is_corrected_in_its_form() {
    let (_dir, mut ws) = empty();
    scene(&mut ws, "first-server");
    let id = ws.workspace.servers[0].id.clone();
    press(&mut ws, Act::ChangeServerSheet(id.clone()));
    assert_eq!((ws.draft(&Field::ServerHost), ws.draft(&Field::ServerPort)), ("203.0.113.7", "22"));
    type_in(&mut ws, Field::ServerHost, "203.0.113.8");
    press(&mut ws, Act::ChangeServer);
    confirm(&mut ws);
    let server = &ws.workspace.servers[0];
    assert_eq!((server.id.as_str(), server.host.as_str(), server.host_key.is_some(), ws.workspace.servers.len()), (id.as_str(), "203.0.113.8", true, 1));
}

/// Finding 31 of the usability review: with two domains the person says which one, and without one the way there is a button.
#[test]
fn a_new_person_gets_the_picked_domain() {
    let (_dir, mut ws) = empty();
    assert_eq!(crate::ws_actions::person_domain(&ws), None);
    for name in ["example.org", "example.net"] {
        ws.workspace.add_domain(name, &Limits::default()).expect("a domain");
    }
    assert_eq!(crate::ws_actions::person_domain(&ws).as_deref(), Some("example.org"));
    press(&mut ws, Act::PickPersonDomain("example.net".to_string()));
    type_in(&mut ws, Field::PersonLocal, "anna");
    press(&mut ws, Act::AddPerson);
    assert_eq!(ws.workspace.people.first().map(|p| p.address()).as_deref(), Some("anna@example.net"));
    ws.drafts.person_domain = Some("gone.example".to_string());
    assert_eq!(crate::ws_actions::person_domain(&ws).as_deref(), Some("example.org"), "a domain that left the list is none");
}

/// The way of the owner: the page of an app that needs a database leads to the form, with the website and the access filled in.
#[test]
fn the_page_of_an_app_leads_to_its_database() {
    let _words = crate::l10n::in_english();
    use azworkspace_core::databases::DbAccess;
    let (_dir, mut ws) = empty();
    scene(&mut ws, "connect-new");
    let page = ws.pages_ui.page.clone().expect("the page of the file");
    let card = |ws: &Ws| crate::ws_host_pages::page_card(ws, &azul::prelude::RefAny::new(()), &page);
    assert!(crate::has_id(&card(&ws), "workspace-page-database-add"));
    press(&mut ws, Act::PageDatabase("wp.example.org".to_string()));
    assert!(matches!(ws.sheet, Sheet::Databases(crate::ws_databases::DatabaseSheet::Add)));
    assert_eq!((ws.databases_ui.site.as_deref(), ws.databases_ui.access), (Some("wp.example.org"), DbAccess::ReadWrite));
    for (field, text) in [(DatabaseField::Name, "WordPress"), (DatabaseField::Address, "db.example.net"), (DatabaseField::Database, "wp"), (DatabaseField::User, "wp"), (DatabaseField::Password, "sample")] {
        type_in(&mut ws, Field::Databases(field), text);
    }
    press(&mut ws, Act::Databases(DatabasesAct::Submit));
    assert_eq!(ws.workspace.databases.list[0].bindings.len(), 1, "{:?}", ws.notice);
    let card = card(&ws);
    assert!(crate::has_id(&card, "workspace-page-database") && !crate::has_id(&card, "workspace-page-database-add"));
}
