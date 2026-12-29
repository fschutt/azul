//! The scenes of the updates of the servers, of "Open website file", and of the start with nothing at all: an owner who has just
//! made the account, with no server, no domain and no person. The machines are the stand-ins of the core crate; every scene is
//! reached with the acts of the buttons, and what a scene shows is what the window did with them.

use std::sync::Arc;

use azworkspace_core::{admin_model::{Added, NewServer, ServerRole, Workspace}, connect::CertKind, connect_fake::FakeConnect, dns::Kind, fleet::Step, fleet_fake::{FakeFleet, SiteFails}, limits::Limits, page_file::OnDisk, pages_backend_fake::FakePages, wants::{Want, Wants}, upgrade::{parse_version, ServerFacts}, words::Words};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{reduce, Act, Effect},
    ws_connect::{ConnectAct, ConnectField},
    ws_e2e::reset,
    ws_fleet::FleetAct,
    ws_nav::View,
    ws_newsite::{NewAct, NewField, Pick},
    ws_openfile::FileAct,
    ws_vm_picker::{SignIn, VmAct, VmField},
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "first-start",
    "fleet-empty",
    "fleet",
    "fleet-keys",
    "updates-everything",
    "updates-everything-done",
    "updates-waits",
    "updates-went-back",
    "fleet-canary",
    "fleet-done",
    "fleet-back",
    "fleet-failed",
    "fleet-app-first",
    "file",
    "file-pushed",
    "file-changed",
    "new-site",
    "new-site-database",
    "new-site-made",
    "connect-old",
    "connect-new",
    "connect-first",
    "connect-by-hand",
    "connect-done",
    "fleet-taken-back",
    "first-key",
    "first-code",
    "first-server",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

const FOLDER: &str = "/home/felix/azproxy-vps/home";
const FILE: &str = "/home/felix/sites/wordpress.sdt";

/// Presses a button and does its work at once, with everything that follows from it.
fn press(ws: &mut Ws, act: Act) {
    let mut jobs: Vec<_> = reduce(ws, act).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    let limits = ws.limits.clone();
    while let Some(job) = jobs.pop() {
        let mut said = Vec::new();
        let last = crate::ws_jobs::run_with(job, &limits, &mut |one| said.push(one));
        said.push(last);
        for one in said {
            jobs.extend(crate::ws_jobs::apply(ws, one).jobs);
        }
    }
    let _none = ws.recount(&[]);
    ws.busy = None;
}

/// The window on the imported network `mesh`, whose servers are `fleet`.
fn imported(ws: &mut Ws, fleet: FakeFleet) {
    reset(ws, Workspace::default());
    ws.workspace.onboarding.finished = true;
    ws.services.backends.fleet = Arc::new(fleet);
    crate::ws_host_fleet::open(ws);
    press(ws, Act::Fleet(FleetAct::Import(FOLDER.to_string())));
}

/// The site whose parts the pictures of the updates show.
static SHOP: &str = "shop.example.net";

/// The page of all updates: two servers with an older azproxy, a site with a plugin that has a hole, and a mail server whose packages wait.
fn everything(ws: &mut Ws, fleet: FakeFleet) {
    imported(ws, fleet.with_site(SHOP));
    press(ws, Act::CloseSheet);
    let mail = NewServer { name: "Mail server".to_string(), host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] };
    if let Ok(Added { id: server, .. }) = ws.workspace.add_server(mail, &Limits::default()) {
        let facts = ServerFacts { stalwart: parse_version("0.15.4"), updates: Some(12), security: Some(3), restart_needed: true, ..ServerFacts::default() };
        ws.versions.push(crate::ws::VersionsLook { server, at: azul_appkit::update::unix_now(), facts: Ok(facts) });
    }
    press(ws, Act::Fleet(FleetAct::Look));
    ws.notice = None;
    crate::ws_host_fleet::open_view(ws, View::Apps);
}

/// The world of "Connect" for the page of the file: its host answers with both servers, its zone is at a provider without an API,
/// and both servers hold the self-signed certificate that a person made.
fn connect_world(ws: &mut Ws) {
    let dns = crate::ws_fakes::connect_dns()
        .with("example.org", Kind::Ns, &["ns1.smalldns.example", "ns2.smalldns.example"])
        .with("wp.example.org", Kind::A, &["203.0.113.10", "203.0.113.11"]);
    ws.services.connect_dns = Arc::new(dns);
    let servers = FakeConnect::new();
    servers.hold(CertKind::SelfSigned);
    ws.services.backends.connect = Arc::new(servers);
}

/// Puts the scene `name` into the window.
pub(crate) fn scene(ws: &mut Ws, name: &str) {
    match name {
        "first-start" => {
            reset(ws, Workspace::default());
            ws.workspace.wants = Wants::default();
        }
        "fleet-empty" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
            crate::ws_host_fleet::open(ws);
        }
        "fleet-keys" => imported(ws, FakeFleet::new()),
        "fleet" => {
            imported(ws, FakeFleet::new());
            press(ws, Act::CloseSheet);
            ws.notice = None;
        }
        "updates-everything" => everything(ws, FakeFleet::new()),
        "updates-everything-done" => {
            everything(ws, FakeFleet::new());
            press(ws, Act::Fleet(FleetAct::Update(None)));
            ws.notice = None;
        }
        "updates-waits" | "updates-went-back" => {
            let how = if name == "updates-waits" { SiteFails::Waits } else { SiteFails::GoesBack };
            everything(ws, FakeFleet::new().with_site_failing(how));
            press(ws, Act::Fleet(FleetAct::UpdateSite { host: SHOP.to_string(), parts: vec![format!("framework@{SHOP}")] }));
            ws.notice = None;
        }
        "fleet-canary" => {
            scene(ws, "fleet");
            let network = ws.workspace.networks.list[0].id.clone();
            let steps = [("vps1".to_string(), Step::Watching)].into();
            ws.fleet_ui.run = Some(crate::ws_fleet::Run { network, back: false, running: true, proxies: vec!["vps1".to_string()], steps });
            ws.running = 1;
        }
        "fleet-done" | "fleet-back" => {
            scene(ws, "fleet");
            press(ws, Act::Fleet(FleetAct::Update(None)));
            if name == "fleet-back" {
                let network = ws.workspace.networks.list[0].id.clone();
                press(ws, Act::Fleet(FleetAct::AskBack(network)));
            }
        }
        "fleet-taken-back" => {
            scene(ws, "fleet-back");
            let network = ws.workspace.networks.list[0].id.clone();
            press(ws, Act::Sure(Box::new(Act::Fleet(FleetAct::Back(network)))));
        }
        "fleet-failed" => {
            imported(ws, FakeFleet::new().breaking("vps2"));
            press(ws, Act::CloseSheet);
            press(ws, Act::Fleet(FleetAct::Update(None)));
        }
        "fleet-app-first" => {
            imported(ws, FakeFleet::new().needing_newer());
            press(ws, Act::CloseSheet);
            ws.notice = None;
        }
        "file" | "file-pushed" | "file-changed" => {
            scene(ws, "fleet");
            ws.services.backends.pages = Arc::new(FakePages::new(azul_appkit::update::unix_now()));
            press(ws, Act::File(FileAct::Open(FILE.to_string())));
            if name != "file" {
                press(ws, Act::File(FileAct::Push));
            }
            if name == "file-changed" {
                press(ws, Act::CloseSheet);
                ws.notice = None;
                let id = ws.workspace.page_of_file(FILE).map(|page| page.id.clone()).unwrap_or_default();
                ws.file_ui.disk.insert(id.clone(), OnDisk::Changed);
                if ws.phone {
                    ws.sheet = Sheet::Pages(crate::ws_pages::PageSheet::Page { id });
                }
            }
        }
        "new-site" | "new-site-database" | "new-site-made" => {
            scene(ws, "fleet");
            ws.services.backends.pages = Arc::new(FakePages::new(azul_appkit::update::unix_now()));
            press(ws, Act::NewSite(NewAct::Open));
            for (field, text) in [(NewField::Title, "Kaffee am Kanal"), (NewField::Address, "shop.example.org"), (NewField::Admin, "ada"), (NewField::Email, "ada@example.org")] {
                ws.keep_draft(&Field::NewSite(field), text);
            }
            // a database that is not in the list yet
            if name != "new-site" {
                press(ws, Act::NewSite(NewAct::Data(Pick::New)));
                ws.keep_draft(&Field::NewSite(NewField::DbAddress), "mysql://wp@db.example.org/wp");
                ws.keep_draft(&Field::NewSite(NewField::DbPassword), "Kestrel-Lagoon-7");
            }
            if name == "new-site-made" {
                press(ws, Act::NewSite(NewAct::Make));
            }
        }
        // the first server of a new owner: the key was made, the code of the server is shown, the server is in the list
        "first-key" | "first-code" | "first-server" => {
            scene(ws, "first-start");
            // a folder of its own: a server that another scene confirmed is known there
            ws.dir = ws.dir.join(format!("{name}-{:x}", azul_storage::ids::random_seed()));
            ws.workspace.wants = Wants::of(&[Want::Software]);
            press(ws, Act::Start(crate::ws_guide::Step::Server));
            // the app makes the key of the server by itself
            press(ws, Act::Vm(VmAct::Own));
            if name != "first-key" {
                press(ws, Act::Vm(VmAct::SignIn(SignIn::Key)));
                ws.keep_draft(&Field::Vm(VmField::Name), "vps1");
                ws.keep_draft(&Field::Vm(VmField::Address), "203.0.113.7");
                press(ws, Act::Vm(VmAct::Add));
            }
            if name == "first-server" {
                press(ws, Act::ConfirmHostKey);
                press(ws, Act::Vm(VmAct::Next));
                press(ws, Act::Vm(VmAct::Done));
            }
        }
        // "Connect" opened on old servers, pressed on new ones with the certificate a person made, and after Replace
        "connect-first" | "connect-by-hand" | "connect-done" => {
            scene(ws, if name == "connect-first" { "connect-old" } else { "connect-new" });
            let page = ws.pages_ui.page.clone().unwrap_or_default();
            press(ws, Act::PageConnect(ConnectAct::Open { page }));
            if name == "connect-first" {
                return;
            }
            ws.keep_draft(&Field::PageConnect(ConnectField::Source), FILE);
            press(ws, Act::PageConnect(ConnectAct::Start));
            if name == "connect-done" {
                press(ws, Act::PageConnect(ConnectAct::ReplaceCertificate));
            }
        }
        // the page of a file, on servers whose certificate a person made: old ones, and the same after the update
        "connect-old" | "connect-new" => {
            scene(ws, "file-pushed");
            press(ws, Act::CloseSheet);
            ws.notice = None;
            connect_world(ws);
            if name == "connect-new" {
                press(ws, Act::Fleet(FleetAct::Update(None)));
                ws.open_section(crate::ws_nav::Section::Pages);
                ws.notice = None;
            }
            let id = ws.workspace.page_of_file(FILE).map(|page| page.id.clone()).unwrap_or_default();
            ws.pages_ui.page = Some(id.clone());
            if ws.phone {
                ws.sheet = Sheet::Pages(crate::ws_pages::PageSheet::Page { id });
            }
        }
        _ => ws.notice = Some(Words::new("azworkspace-ask-other")),
    }
}

#[cfg(test)]
#[path = "ws_e2e_fleet_test.rs"]
mod ws_e2e_fleet_test;
