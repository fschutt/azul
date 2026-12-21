//! The scenes of the Pages section: the sample workspace with pages in it (`sample_with_pages`),
//! with the day fixed to the one it was made on, so that "certificate ends in 9 days" and the dates
//! of the versions stay where the pictures were drawn. The scenes of the other sections are in
//! `ws_e2e`.
//!
//! The share link the scenes type is made up (its key is one digit sixty-four times): no real link
//! is in a scene, and the link that is refused is refused before anything is read of it.

use std::sync::Arc;

use azworkspace_core::{admin_model::Workspace, connect::Step, connect_fake::FakeConnect, dns::{Kind, StaticDns}, groups::day_of, networks_sample::sample_with_networks, pages::PageMode, pages_sample::sample_with_pages};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Act,
    ws_connect::{ConnectAct, ConnectField, ConnectSheet},
    ws_e2e::{press, reset},
    ws_fakes::{CASE_SHOP_HOST, CASE_SHOP_ZONE, SAMPLE_ZONE_TOKEN, SHOP_ADDRESSES},
    ws_nav::Section,
    ws_pages::{PageSheet, PagesAct},
};

/// The scenes this file makes.
const SCENES: [&str; 27] = [
    "pages",
    "pages-empty",
    "pages-limited",
    "page-detail",
    "page-link-detail",
    "pages-vms",
    "links",
    "sheet-page-add",
    "sheet-page-add-proxy",
    "sheet-page-refused",
    "sheet-page-address",
    "sheet-page-link",
    "sheet-page-link-refused",
    "sheet-page-versions",
    "sheet-page-remove",
    "sheet-pages-vm-add",
    "page-connect-card",
    "sheet-page-connect-domain",
    "sheet-page-connect-token",
    "sheet-page-connect-target",
    "sheet-page-connect-progress",
    "sheet-page-connect-red",
    "sheet-page-connect-again",
    "sheet-page-connect-provider-key",
    "sheet-page-connect-served",
    "sheet-page-connect-no-owner-key",
    "sheet-page-connect-ask-token",
];

/// A share link that is made up: the key is the digit 1 sixty-four times.
const MADE_UP_LINK: &str = "https://view.example.org/s/9f3a1c#k=1111111111111111111111111111111111111111111111111111111111111111";

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The window on the sample with pages, on the tab `tab` of the Pages section.
fn start(ws: &mut Ws, tab: usize) {
    reset(ws, sample_with_pages());
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::Pages);
    ws.tab = tab;
}

/// The id of the page with this name.
fn page(ws: &Ws, name: &str) -> String {
    ws.workspace.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).unwrap_or_default()
}

/// The id of the Pages VM with this name.
fn vm(ws: &Ws, name: &str) -> String {
    ws.workspace.pages_vm_servers().iter().find(|s| s.name == name).map(|s| s.id.clone()).unwrap_or_default()
}

/// The shop of "Connect": the sample with networks, whose first page is the shop at `shop.example.com`, served by the network
/// `main` of two servers (web-fra-1 at 198.51.100.31, web-ams-1 at 198.51.100.32). Its zone `example.com` is at Cloudflare in
/// the sample run, with a token for that zone alone. The page of the shop is open; its id is returned.
fn shop(ws: &mut Ws) -> String {
    reset(ws, sample_with_networks());
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::Pages);
    ws.tab = 0;
    ws.services.backends.connect = Arc::new(FakeConnect::new());
    let id = page(ws, "Company site");
    if let Some(found) = ws.workspace.pages.list.iter_mut().find(|p| p.id == id) {
        found.name = "Shop".to_string();
        found.file = "Shop.sdt".to_string();
        found.address = CASE_SHOP_HOST.to_string();
    }
    for (old, new) in [("Pages VM 1", "web-fra-1"), ("Pages VM 2", "web-ams-1"), ("Pages VM 3", "web-par-1")] {
        if let Some(server) = ws.workspace.servers.iter_mut().find(|s| s.name == old) {
            server.name = new.to_string();
        }
    }
    ws.pages_ui.page = Some(id.clone());
    id
}

/// The shop with "Connect" pressed and its provider found; `upto` is the sheet the scene stops on.
fn shop_connect(ws: &mut Ws, upto: &str) -> String {
    let id = shop(ws);
    press(ws, Act::PageConnect(ConnectAct::Open { page: id.clone() }));
    if upto == "domain" {
        press(ws, Act::PageConnect(ConnectAct::Find));
        return id;
    }
    press(ws, Act::PageConnect(ConnectAct::Find));
    press(ws, Act::PageConnect(ConnectAct::Go(ConnectSheet::Credentials { page: id.clone() })));
    ws.connect_ui.drafts.set(ConnectField::Token, SAMPLE_ZONE_TOKEN);
    if upto == "token" {
        return id;
    }
    press(ws, Act::PageConnect(ConnectAct::Go(ConnectSheet::Target { page: id.clone() })));
    ws.connect_ui.drafts.set(ConnectField::Source, "~/Sites/shop");
    id
}

/// Opens a sheet as its button does.
fn open(ws: &mut Ws, sheet: PageSheet) {
    press(ws, Act::Pages(PagesAct::Sheet(sheet)));
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "pages" => {
            start(ws, 0);
            ws.pages_ui.page = Some(page(ws, "Company site"));
        }
        "pages-empty" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
            ws.open_section(Section::Pages);
        }
        "pages-limited" => {
            // a member of the workspace: every button is there and dim, and one line says why
            start(ws, 0);
            ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "clara").map(azworkspace_core::admin_model::Person::address);
            ws.pages_ui.page = Some(page(ws, "Company site"));
        }
        "page-detail" => {
            start(ws, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            ws.sheet = Sheet::Pages(PageSheet::Page { id });
        }
        "page-link-detail" => {
            start(ws, 0);
            ws.pages_ui.page = Some(page(ws, "Product launch"));
        }
        "pages-vms" => start(ws, 1),
        "links" => start(ws, 2),
        "sheet-page-add" => {
            start(ws, 0);
            open(ws, PageSheet::Add);
            ws.pages_ui.drafts.file = "Report.sdt".to_string();
            ws.pages_ui.drafts.name = "Quarterly report".to_string();
        }
        "sheet-page-add-proxy" => {
            start(ws, 0);
            open(ws, PageSheet::Add);
            ws.pages_ui.drafts.file = "Shop.sdt".to_string();
            ws.pages_ui.drafts.name = "Shop".to_string();
            press(ws, Act::Pages(PagesAct::DraftMode(PageMode::Proxy)));
            ws.pages_ui.drafts.address = "shop.example.org".to_string();
            for name in ["Pages VM 1", "Pages VM 2"] {
                let id = vm(ws, name);
                press(ws, Act::Pages(PagesAct::DraftVm(id)));
            }
        }
        "sheet-page-refused" => {
            start(ws, 0);
            open(ws, PageSheet::Add);
            ws.pages_ui.drafts.file = "Shop.sdt".to_string();
            press(ws, Act::Pages(PagesAct::DraftMode(PageMode::Proxy)));
            // an address of a machine, not a name: the model refuses and nothing is added
            ws.pages_ui.drafts.address = "198.51.100.7".to_string();
            press(ws, Act::Pages(PagesAct::SavePage));
        }
        "sheet-page-address" => {
            start(ws, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, PageSheet::Address { id });
        }
        "sheet-page-link" => {
            start(ws, 0);
            let id = page(ws, "Handbook");
            ws.pages_ui.page = Some(id.clone());
            open(ws, PageSheet::Link { id });
            ws.pages_ui.drafts.link = MADE_UP_LINK.to_string();
        }
        "sheet-page-link-refused" => {
            start(ws, 0);
            let id = page(ws, "Handbook");
            ws.pages_ui.page = Some(id.clone());
            open(ws, PageSheet::Link { id });
            // not an https address: refused, and the field is empty again
            ws.pages_ui.drafts.link = "http://view.example.org/s/9f3a1c".to_string();
            press(ws, Act::Pages(PagesAct::SaveLink));
        }
        "sheet-page-versions" => {
            start(ws, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, PageSheet::Versions { id });
        }
        "sheet-page-remove" => {
            start(ws, 0);
            let id = page(ws, "Press kit");
            open(ws, PageSheet::Remove { id });
        }
        "sheet-pages-vm-add" => {
            start(ws, 1);
            press(ws, Act::Pages(PagesAct::AddVm));
            ws.drafts.server_name = "Pages VM 4".to_string();
            ws.drafts.server_host = "198.51.100.34".to_string();
        }
        "page-connect-card" => {
            let id = shop(ws);
            ws.sheet = Sheet::Pages(PageSheet::Page { id });
        }
        "sheet-page-connect-domain" => {
            shop_connect(ws, "domain");
        }
        "sheet-page-connect-token" => {
            shop_connect(ws, "token");
        }
        "sheet-page-connect-target" => {
            shop_connect(ws, "target");
        }
        "sheet-page-connect-progress" => {
            shop_connect(ws, "target");
            press(ws, Act::PageConnect(ConnectAct::Start));
        }
        "sheet-page-connect-red" | "sheet-page-connect-again" => {
            shop_connect(ws, "target");
            // the first registration on the servers fails (a server did not answer), the next works
            let fake = FakeConnect::new();
            fake.fail_register_once();
            ws.services.backends.connect = Arc::new(fake);
            press(ws, Act::PageConnect(ConnectAct::Start));
            if name == "sheet-page-connect-again" {
                press(ws, Act::PageConnect(ConnectAct::Again(Step::Registered)));
            }
        }
        "sheet-page-connect-provider-key" => {
            // the same shop, with its DNS at Hetzner and no Hetzner key saved yet
            let id = shop(ws);
            ws.services.connect_dns = Arc::new(
                StaticDns::new().with(CASE_SHOP_ZONE, Kind::Ns, &["hydrogen.ns.hetzner.com", "oxygen.ns.hetzner.com"]).with(CASE_SHOP_HOST, Kind::A, &SHOP_ADDRESSES),
            );
            press(ws, Act::PageConnect(ConnectAct::Open { page: id.clone() }));
            press(ws, Act::PageConnect(ConnectAct::Find));
            press(ws, Act::PageConnect(ConnectAct::Go(ConnectSheet::Credentials { page: id })));
        }
        "sheet-page-connect-served" => {
            shop_connect(ws, "target");
            // the network main serves shop.example.com already: Registered sends nothing
            let fake = FakeConnect::new();
            fake.serve_already(CASE_SHOP_HOST);
            ws.services.backends.connect = Arc::new(fake);
            press(ws, Act::PageConnect(ConnectAct::Start));
        }
        "sheet-page-connect-ask-token" => {
            shop_connect(ws, "target");
            // the authority does not reach port 80: the DNS proof would leave the token on the servers
            let fake = FakeConnect::new();
            fake.fail_http_proof();
            ws.services.backends.connect = Arc::new(fake);
            press(ws, Act::PageConnect(ConnectAct::Start));
        }
        "sheet-page-connect-no-owner-key" => {
            shop_connect(ws, "target");
            // this computer has no owner key of azproxy: Registered stops and offers the import
            let fake = FakeConnect::new();
            fake.lose_owner_key();
            ws.services.backends.connect = Arc::new(fake);
            press(ws, Act::PageConnect(ConnectAct::Start));
        }
        other => return Err(format!("no scene named {other} in the Pages section")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_pages_test.rs"]
mod ws_e2e_pages_test;
