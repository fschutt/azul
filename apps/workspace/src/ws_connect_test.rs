//! "Connect" of a page in the window: the shop of the scenes (`shop.example.com`, the network `main` of two servers), the
//! Cloudflare simulator with zone-scoped tokens, a static DNS and the stand-in of azproxy. No real token, no network.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use azul::prelude::*;
use azul_storage::keyring::{CountingKeyring, GatedKeyring, KeyringGate, KeyringStore};
use azworkspace_core::{
    connect::{zone_token_entry, CertKind, ConnectFix, Step, Way},
    connect_fake::FakeConnect,
    dns::{DnsLookup, Kind, StaticDns},
    fleet_fake::{FakeFleet, OLD},
    limits::Limits,
    providers::{ProviderId, SavedKey},
    words::Outcome,
};
use azworkspace_testbeds::{
    cloudflare_sim::{CloudflareSim, Token},
    net::VirtualNet,
};

use super::*;
use crate::{
    has_id,
    ws::{Services, Sheet, Ws},
    ws_actions::Act,
    ws_e2e::press,
    ws_fakes::{CASE_SHOP_HOST, CASE_SHOP_ZONE, SHOP_ADDRESSES},
};

const TOKEN: &str = "zone-token-example-com-test-000000000";

/// A DNS whose answers a test changes while the flow runs.
struct SwitchDns(Mutex<StaticDns>);

impl SwitchDns {
    fn answering(addresses: &[&str]) -> Arc<SwitchDns> {
        let dns = StaticDns::new().with(CASE_SHOP_ZONE, Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"]).with(CASE_SHOP_HOST, Kind::A, addresses);
        Arc::new(SwitchDns(Mutex::new(dns)))
    }

    fn answer(&self, addresses: &[&str]) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set(CASE_SHOP_HOST, Kind::A, addresses);
    }
}

impl DnsLookup for SwitchDns {
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lookup(name, kind)
    }
}

/// The Cloudflare account of the tests: the zone of the shop, a token for it alone, and the tokens that go wrong.
struct Cf {
    net: VirtualNet,
    sim: CloudflareSim,
    zone: String,
}

fn cloudflare() -> Cf {
    let sim = CloudflareSim::new();
    let zone = sim.add_zone(CASE_SHOP_ZONE, "active");
    let _other = sim.add_zone("other.example", "active");
    sim.add_zone_token(TOKEN, &[CASE_SHOP_ZONE], true);
    sim.add_zone_token("token-of-another-zone", &["other.example"], true);
    sim.add_zone_token("token-without-dns-edit", &[CASE_SHOP_ZONE], false);
    sim.add_token_with(Token { value: "token-that-was-rolled".to_string(), status: "disabled".to_string(), can_read: true, can_edit: true });
    let net = VirtualNet::new();
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    Cf { net, sim, zone }
}

/// The shop of the scenes with the world of a test: the account, the DNS, the stand-in of azproxy.
fn shop_with(cf: &Cf, dns: Arc<dyn DnsLookup>, fake: &FakeConnect) -> (Ws, String) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), Limits::default(), Services::sample(), None);
    crate::ws_e2e::scene(&mut ws, "page-connect-card").expect("the shop");
    ws.services.http = Arc::new(cf.net.clone());
    ws.services.connect_dns = dns;
    ws.services.backends.connect = Arc::new(fake.clone());
    let page = ws.pages_ui.page.clone().expect("the shop is open");
    (ws, page)
}

fn shop() -> (Ws, String, Cf, FakeConnect) {
    let cf = cloudflare();
    let fake = FakeConnect::new();
    let (ws, page) = shop_with(&cf, SwitchDns::answering(&SHOP_ADDRESSES), &fake);
    (ws, page, cf, fake)
}

fn go(ws: &mut Ws, act: ConnectAct) {
    press(ws, Act::PageConnect(act));
}

/// The card and what the sheet asks for, as the person fills it in; "Connect" is not pressed yet.
fn fill(ws: &mut Ws, page: &str, token: &str) {
    go(ws, ConnectAct::Open { page: page.to_string() });
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Token), token);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");
}

fn rows(ws: &Ws) -> Vec<&'static str> {
    ws.connect_ui
        .rows
        .iter()
        .map(|row| match row {
            Row::Waiting => "waiting",
            Row::Running => "running",
            Row::Done => "done",
            Row::Skipped => "skipped",
            Row::Failed(_) => "failed",
        })
        .collect()
}

fn stop_at(ws: &Ws, step: Step) -> Stop {
    match &ws.connect_ui.rows[index(step)] {
        Row::Failed(stop) => stop.clone(),
        other => panic!("{step:?} is {other:?}"),
    }
}

fn show(ws: &Ws, which: &ConnectSheet) -> (&'static str, Dom) {
    crate::ws_host_connect::sheet(ws, &RefAny::new(()), which)
}

fn open_sheet(ws: &Ws) -> ConnectSheet {
    match &ws.sheet {
        Sheet::PageConnect(sheet) => sheet.clone(),
        other => panic!("no sheet of Connect: {other:?}"),
    }
}

#[test]
fn the_card_has_the_button_and_it_opens_the_host_of_the_page() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    let card = crate::ws_pages_ui::page_card(&ws.workspace, &ws.deploy_ui, &ws.file_ui, &ws.connect_ui, &crate::screen::Stage::new("").facts(), &RefAny::new(()), &page);
    assert!(has_id(&card, "workspace-page-connect"));
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    assert_eq!(ws.sheet, Sheet::PageConnect(ConnectSheet::Setup { page: page.clone() }));
    assert_eq!(ws.connect_ui.drafts.host, CASE_SHOP_HOST);
    // nobody pressed anything more: the address of the page was looked up, and its servers were asked
    let found = ws.connect_ui.found.clone().expect("found");
    assert_eq!((found.zone.as_str(), found.way, found.provider.as_deref()), (CASE_SHOP_ZONE, Way::Cloudflare, Some("Cloudflare")));
    assert_eq!(ws.connect_ui.servers, Servers::Ready(SiteThere::NotThere));
    assert_eq!(lacks(&ws.connect_ui, &ws.workspace), Some(Lacks::Token));
    let (title, dom) = show(&ws, &open_sheet(&ws));
    assert_eq!(title, "azworkspace-pageconnect-title");
    for id in ["workspace-connect-host", "workspace-connect-provider", "workspace-connect-token", "workspace-connect-token-rights", "workspace-connect-servers", "workspace-connect-source", "workspace-connect-start"] {
        assert!(has_id(&dom, id), "{id}");
    }
    // the other ways and servers are behind "Change"
    assert!(!has_id(&dom, "workspace-connect-way-manual") && !has_id(&dom, "workspace-connect-target-0") && !has_id(&dom, "workspace-connect-next"));
    go(&mut ws, ConnectAct::Choose(Choosing::Way));
    assert!(has_id(&show(&ws, &open_sheet(&ws)).1, "workspace-connect-way-manual"));
    go(&mut ws, ConnectAct::Choose(Choosing::Servers));
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-target-0") && !has_id(&dom, "workspace-connect-way-manual"));
}

/// Another host in the field: what is known is about the old one, so the sheet goes back to the one question.
#[test]
fn another_host_is_looked_up_before_anything_else() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fill(&mut ws, &page, TOKEN);
    assert_eq!(lacks(&ws.connect_ui, &ws.workspace), None);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Host), "www.example.com");
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-next") && !has_id(&dom, "workspace-connect-start") && !has_id(&dom, "workspace-connect-token"));
    go(&mut ws, ConnectAct::Start);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-need-host"));
    assert!(fake.calls().is_empty());
    // Enter in the field looks it up
    go(&mut ws, ConnectAct::Enter);
    assert_eq!(ws.connect_ui.looked, "www.example.com");
    assert_eq!(lacks(&ws.connect_ui, &ws.workspace), None);
}

/// The answer to a question about other servers goes nowhere.
#[test]
fn other_servers_are_asked_anew() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    go(&mut ws, ConnectAct::Open { page });
    let flow = ws.connect_ui.flow;
    let other = targets(&ws.workspace).into_iter().find(|t| Some(t) != ws.connect_ui.target.as_ref()).expect("another target");
    go(&mut ws, ConnectAct::Target(other.clone()));
    assert_eq!((ws.connect_ui.target.as_ref(), &ws.connect_ui.servers), (Some(&other), &Servers::Ready(SiteThere::NotThere)));
    let kept = ws.connect_ui.servers.clone();
    let next = crate::ws_host_connect::apply(&mut ws, flow, Answer::Servers(Servers::Ready(SiteThere::There)));
    assert!(next.jobs.is_empty());
    assert_eq!(ws.connect_ui.servers, kept);
}

/// The page was made by "Open website file": the servers sheet knows where it comes from, and "Connect" is ready at once.
#[test]
fn a_page_that_came_from_a_file_asks_for_no_source() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    if let Some(found) = ws.workspace.pages.list.iter_mut().find(|p| p.id == page) {
        found.source = Some(azworkspace_core::page_file::PageSource { path: "/Users/me/shop.sdt".to_string(), ..Default::default() });
    }
    go(&mut ws, ConnectAct::Open { page });
    assert_eq!(ws.connect_ui.drafts.source, "/Users/me/shop.sdt");
}

#[test]
fn a_member_who_may_not_change_the_pages_gets_no_sheet() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "clara")).map(|p| p.id.clone());
    go(&mut ws, ConnectAct::Open { page });
    assert!(!matches!(ws.sheet, Sheet::PageConnect(_)));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pages-not-allowed"));
}

#[test]
fn every_row_is_green_on_the_way_of_a_zone_token() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, cf, fake) = shop();
    fill(&mut ws, &page, TOKEN);
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-source") && has_id(&dom, "workspace-connect-start"));
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(ws.connect_ui.kinds.get(&page).map(Vec::as_slice), Some(&[("main".to_string(), CertKind::Kept { by: "Let's Encrypt".to_string() })][..]));
    assert_eq!(ws.sheet, Sheet::PageConnect(ConnectSheet::Progress { page }));
    let mut written: Vec<String> = cf.sim.records(&cf.zone).into_iter().filter(|(kind, name, ..)| kind == "A" && name == CASE_SHOP_HOST).map(|(_, _, content, ..)| content).collect();
    written.sort();
    assert_eq!(written, SHOP_ADDRESSES);
    assert_eq!(fake.calls(), ["register shop.example.com --network main", "certificate shop.example.com http"]);
    let (title, dom) = show(&ws, &open_sheet(&ws));
    assert_eq!(title, "azworkspace-pageconnect-title");
    for slug in ["token", "records", "resolves", "registered", "certificate"] {
        assert!(has_id(&dom, &format!("workspace-connect-row-{slug}")), "{slug}");
        assert!(!has_id(&dom, &format!("workspace-connect-fix-{slug}")), "{slug}");
    }
}

#[test]
fn a_token_that_is_not_active_is_red_with_a_new_token() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    fill(&mut ws, &page, "token-that-was-rolled");
    go(&mut ws, ConnectAct::Start);
    let stop = stop_at(&ws, Step::Token);
    assert_eq!(stop.fix, ConnectFix::NewToken);
    assert_eq!(rows(&ws), ["failed", "waiting", "waiting", "waiting", "waiting"]);
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-fix-token") && has_id(&dom, "workspace-connect-again-token") && has_id(&dom, "workspace-connect-new-token"));
}

#[test]
fn a_token_of_another_zone_is_red_on_the_token_row() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    fill(&mut ws, &page, "token-of-another-zone");
    go(&mut ws, ConnectAct::Start);
    assert_eq!(stop_at(&ws, Step::Token).fix, ConnectFix::AddZone);
}

#[test]
fn a_token_without_dns_edit_is_red_on_the_token_row_and_nothing_is_written() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, cf, _) = shop();
    fill(&mut ws, &page, "token-without-dns-edit");
    go(&mut ws, ConnectAct::Start);
    assert_eq!(stop_at(&ws, Step::Token).fix, ConnectFix::TokenPermission);
    assert_eq!(rows(&ws)[1], "waiting");
    assert!(cf.sim.records(&cf.zone).is_empty());
    let stop = stop_at(&ws, Step::Token);
    assert_eq!((stop.words.key.as_str(), stop.words.get("right")), ("azworkspace-connect-token-lacks", Some("Zone / DNS / Edit")));
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-tokens-page") && has_id(&dom, "workspace-connect-new-token"));
    // a new token: the sheet asks for it again, and only for it
    go(&mut ws, ConnectAct::NewToken);
    assert_eq!(open_sheet(&ws), ConnectSheet::Setup { page });
    assert_eq!(lacks(&ws.connect_ui, &ws.workspace), Some(Lacks::Token));
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Token), TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
}

#[test]
fn records_in_the_way_go_after_replace() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, cf, _) = shop();
    cf.sim.put_record(&cf.zone, "A", CASE_SHOP_HOST, "203.0.113.80", None, None);
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    let stop = stop_at(&ws, Step::Records);
    assert_eq!(stop.fix, ConnectFix::ReplaceRecords);
    assert!(stop.words.get("records").unwrap_or_default().contains("203.0.113.80"));
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-replace") && has_id(&dom, "workspace-connect-fix-records") && has_id(&dom, "workspace-connect-replace-deletes"));
    go(&mut ws, ConnectAct::Replace);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert!(!cf.sim.records(&cf.zone).iter().any(|(_, _, content, ..)| content == "203.0.113.80"));
}

/// "Replace" is about the records that its row showed: neither one that came later nor the ones of the next flow go with it.
#[test]
fn a_yes_to_replace_is_used_once_and_for_what_was_shown() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, cf, _) = shop();
    let there = |cf: &Cf, address: &str| cf.sim.records(&cf.zone).iter().any(|(_, _, content, ..)| content == address);
    cf.sim.put_record(&cf.zone, "A", CASE_SHOP_HOST, "203.0.113.80", None, None);
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    cf.sim.put_record(&cf.zone, "A", CASE_SHOP_HOST, "203.0.113.81", None, None);
    go(&mut ws, ConnectAct::Replace);
    let stop = stop_at(&ws, Step::Records);
    assert!(stop.words.get("records").unwrap_or_default().contains("203.0.113.81"), "{stop:?}");
    assert!(there(&cf, "203.0.113.80") && there(&cf, "203.0.113.81"));
    go(&mut ws, ConnectAct::Replace);
    assert_eq!(rows(&ws), ["done"; 5]);
    // the same record is back, and "Connect" starts anew
    cf.sim.put_record(&cf.zone, "A", CASE_SHOP_HOST, "203.0.113.80", None, None);
    go(&mut ws, ConnectAct::NewToken);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Token), TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(stop_at(&ws, Step::Records).fix, ConnectFix::ReplaceRecords);
    assert!(there(&cf, "203.0.113.80"));
}

#[test]
fn dns_that_does_not_answer_yet_is_asked_again_by_the_timer() {
    let _words = crate::l10n::in_english();
    let cf = cloudflare();
    let fake = FakeConnect::new();
    let dns = SwitchDns::answering(&[]);
    let (mut ws, page) = shop_with(&cf, dns.clone(), &fake);
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done", "done", "running", "waiting", "waiting"]);
    let at = ws.connect_ui.next_at.expect("asked again later");
    assert_eq!(crate::ws_host_connect::due(&ws, at - 1), None);
    assert_eq!(crate::ws_host_connect::due(&ws, at), Some(ConnectAct::Poll));
    // the records arrive; the timer's second comes
    dns.answer(&SHOP_ADDRESSES);
    ws.connect_ui.next_at = Some(0);
    go(&mut ws, ConnectAct::Poll);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(ws.connect_ui.next_at, None);
}

#[test]
fn an_orange_cloud_is_red_on_the_resolves_row() {
    let _words = crate::l10n::in_english();
    let cf = cloudflare();
    let (mut ws, page) = shop_with(&cf, SwitchDns::answering(&["104.16.10.20"]), &FakeConnect::new());
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    let stop = stop_at(&ws, Step::Resolves);
    assert_eq!((stop.fix, stop.words.key.as_str()), (ConnectFix::ReplaceRecords, "azworkspace-connect-orange-cloud"));
}

#[test]
fn a_failed_http_proof_falls_back_to_the_dns_proof_with_the_token_in_memory() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.fail_http_proof();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    // the servers keep the token: nothing is sent before the person says yes
    let stop = stop_at(&ws, Step::Certificate);
    assert_eq!((stop.fix, stop.words.key.as_str()), (ConnectFix::SendToken, "azworkspace-connect-cert-failed"));
    assert!(!fake.calls().iter().any(|line| line.contains("dns")), "{:?}", fake.calls());
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-send-token") && has_id(&dom, "workspace-connect-fix-certificate"));
    go(&mut ws, ConnectAct::SendToken);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(fake.calls().last().map(String::as_str), Some("certificate shop.example.com dns token"));
    assert!(fake.calls().iter().all(|line| !line.contains(TOKEN)));
    assert!(!format!("{:?}", ws.connect_ui).contains(TOKEN), "no Debug output holds the token");
}

/// The names that the proxies of the shop's network have.
fn proxies(ws: &Ws) -> Vec<String> {
    let network = &ws.workspace.networks.list[0];
    network.members.iter().map(|id| ws.workspace.program_name(id, azworkspace_core::installs::Program::Azproxy)).collect()
}

#[test]
fn servers_that_are_too_old_or_silent_come_first_and_nothing_is_started() {
    let _words = crate::l10n::in_english();
    for silent in [false, true] {
        let (mut ws, page, cf, fake) = shop();
        let fleet = if silent { proxies(&ws).iter().fold(FakeFleet::up_to_date(), |fleet, name| fleet.silent(name)) } else { FakeFleet::new() };
        ws.services.backends.fleet = Arc::new(fleet);
        fill(&mut ws, &page, TOKEN);
        let late = match &ws.connect_ui.servers {
            Servers::NotReady(late) => late.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(late.len(), 2);
        assert!(late.iter().all(|(_, why)| if silent { matches!(why, NotReady::Silent(_)) } else { *why == NotReady::TooOld(OLD.to_string()) }), "{late:?}");
        go(&mut ws, ConnectAct::Start);
        assert_eq!(open_sheet(&ws), ConnectSheet::Setup { page: page.clone() }, "the sheet stays");
        assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-need-servers"));
        assert_eq!(rows(&ws), ["waiting"; 5]);
        assert!(fake.calls().is_empty() && cf.sim.records(&cf.zone).is_empty(), "nothing was written anywhere");
        let (_, dom) = show(&ws, &open_sheet(&ws));
        assert!(has_id(&dom, "workspace-connect-not-ready") && has_id(&dom, "workspace-connect-ask-servers"));
        assert_eq!((has_id(&dom, "workspace-connect-update-servers"), has_id(&dom, "workspace-connect-open-updates")), (!silent, silent));
        if silent {
            go(&mut ws, ConnectAct::OpenUpdates);
            assert_eq!((ws.view(), ws.sheet == Sheet::None), (crate::ws_nav::View::Fleet, true));
        }
    }
}

#[test]
fn update_servers_updates_them_and_the_flow_goes_on() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    let fleet = Arc::new(FakeFleet::new());
    ws.services.backends.fleet = fleet.clone();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::UpdateServers);
    assert_eq!(fleet.calls(), [format!("update {}", proxies(&ws).join(" "))]);
    assert_eq!(rows(&ws), ["done"; 5], "nobody pressed Connect");
    assert_eq!(ws.running, 0);
    // with something missing the sheet waits for it
    ws.close_sheet();
    let (mut ws, page, _, fake) = shop();
    ws.services.backends.fleet = Arc::new(FakeFleet::new());
    fill(&mut ws, &page, "");
    go(&mut ws, ConnectAct::UpdateServers);
    assert_eq!((open_sheet(&ws), &ws.connect_ui.servers), (ConnectSheet::Setup { page }, &Servers::Ready(SiteThere::NotThere)));
    assert_eq!((lacks(&ws.connect_ui, &ws.workspace), fake.calls().len()), (Some(Lacks::Token), 0));
}

/// A network has one version on all its servers. Servers in no network have nothing to do with each other: only the one of the page is updated.
#[test]
fn a_server_in_no_network_is_updated_alone() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    let network = Target::Network(ws.workspace.networks.list[0].id.clone());
    let group = group_of(&ws.workspace, &network);
    assert_eq!(updated_with(&ws.workspace, &network, &group), proxies(&ws));
    let (first, all) = (ws.workspace.networks.list[0].members[0].clone(), proxies(&ws));
    ws.workspace.networks.list.clear();
    let fleet = Arc::new(FakeFleet::new());
    ws.services.backends.fleet = fleet.clone();
    fill(&mut ws, &page, "");
    go(&mut ws, ConnectAct::Target(Target::Server(first)));
    assert!(ws_fleet::proxies_of(&ws.workspace, ALONE).len() > 1);
    go(&mut ws, ConnectAct::UpdateServers);
    assert_eq!(fleet.calls(), [format!("update {}", all[0])]);
}

/// The update of another server runs already: it is not taken for the one of this page.
#[test]
fn the_update_of_another_server_is_not_waited_for() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    let (first, all) = (ws.workspace.networks.list[0].members[0].clone(), proxies(&ws));
    ws.workspace.networks.list.clear();
    fill(&mut ws, &page, "");
    go(&mut ws, ConnectAct::Target(Target::Server(first)));
    ws.fleet_ui.run = Some(Run { network: ALONE.to_string(), back: false, running: true, proxies: vec![all[1].clone()], steps: BTreeMap::new() });
    go(&mut ws, ConnectAct::UpdateServers);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-busy"));
    assert!(!matches!(ws.connect_ui.doing, Doing::Updating { .. }));
}

/// "Stop renewal" failed while something else was opened: a server still holds the token, and that is said.
#[test]
fn what_the_page_card_asked_for_is_told_after_the_sheet_changed() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    let flow = ws.connect_ui.flow;
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    ws.connect_ui.doing = Doing::Finding;
    crate::ws_host_connect::apply(&mut ws, flow, Answer::Looked { page: page.clone(), result: Err(Words::new("azworkspace-connect-cert-not-said")) });
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-connect-cert-not-said"));
    crate::ws_host_connect::apply(&mut ws, flow, Answer::Looked { page: page.clone(), result: Ok(vec![("main".to_string(), CertKind::SelfSigned)]) });
    assert_eq!(ws.connect_ui.kinds[&page][0].1, CertKind::SelfSigned);
    assert_eq!(ws.connect_ui.doing, Doing::Finding, "what the sheet waits for is still awaited");
}

#[test]
fn an_update_that_fails_starts_nothing_and_says_why() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    let second = proxies(&ws)[1].clone();
    ws.services.backends.fleet = Arc::new(FakeFleet::new().breaking(&second));
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::UpdateServers);
    assert!(matches!(&ws.connect_ui.servers, Servers::NotReady(late) if late.len() == 2), "{:?}", ws.connect_ui.servers);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-fleet-stopped"));
    assert!(ws.connect_ui.idle() && fake.calls().is_empty());
}

/// While the update runs the sheet shows its steps, and closing the sheet leaves the update alone.
#[test]
fn an_update_that_runs_is_shown_with_its_steps() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    fill(&mut ws, &page, TOKEN);
    let group = ws.workspace.networks.list[0].id.clone();
    let steps: BTreeMap<String, UpdateStep> = [(proxies(&ws)[0].clone(), UpdateStep::Updating)].into();
    ws.fleet_ui.run = Some(Run { network: group.clone(), back: false, running: true, proxies: proxies(&ws), steps: steps.clone() });
    ws.connect_ui.doing = Doing::Updating { group: group.clone(), steps: BTreeMap::new() };
    assert!(crate::ws_host_connect::servers_moved(&mut ws).jobs.is_empty());
    assert_eq!(ws.connect_ui.doing, Doing::Updating { group, steps });
    assert!(has_id(&show(&ws, &open_sheet(&ws)).1, "workspace-connect-updating"));
    // it is over: the servers are asked again
    ws.fleet_ui.run = None;
    let next = crate::ws_host_connect::servers_moved(&mut ws);
    assert_eq!((next.jobs.len(), ws.connect_ui.doing.clone()), (1, Doing::Asking(Then::Connect)));
    ws.close_sheet();
    assert!(crate::ws_host_connect::servers_moved(&mut ws).jobs.is_empty());
}

/// The site was on the servers when the sheet asked, and is gone when the step asks: the row leads to the one question.
#[test]
fn a_site_that_is_gone_from_the_servers_is_asked_for_again() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.serve_already(CASE_SHOP_HOST);
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Token), TOKEN);
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-source"), "the servers have the site: nobody is asked where it is");
    let empty = FakeConnect::new();
    ws.services.backends.connect = Arc::new(empty.clone());
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done", "done", "done", "failed", "waiting"]);
    assert_eq!(stop_at(&ws, Step::Registered).fix, ConnectFix::NameSource);
    assert!(has_id(&show(&ws, &open_sheet(&ws)).1, "workspace-connect-name-source") && empty.calls().is_empty());
    go(&mut ws, ConnectAct::NameSource);
    assert_eq!(open_sheet(&ws), ConnectSheet::Setup { page });
    assert_eq!(lacks(&ws.connect_ui, &ws.workspace), Some(Lacks::Source));
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
}

#[test]
fn a_hand_made_certificate_is_never_done_and_goes_only_when_the_person_says_so() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.hold(CertKind::SelfSigned);
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done", "done", "done", "done", "failed"]);
    let stop = stop_at(&ws, Step::Certificate);
    assert_eq!((stop.fix, stop.words.key.as_str()), (ConnectFix::ReplaceCertificate, "azworkspace-connect-cert-self-signed"));
    assert!(!fake.calls().iter().any(|call| call.starts_with("certificate")), "nothing was ordered: {:?}", fake.calls());
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-replace-certificate"));
    // Try again without the word of the person stops in the same way
    go(&mut ws, ConnectAct::Again(Step::Certificate));
    assert_eq!(stop_at(&ws, Step::Certificate).fix, ConnectFix::ReplaceCertificate);
    go(&mut ws, ConnectAct::ReplaceCertificate);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(fake.calls().last().map(String::as_str), Some("certificate shop.example.com http replace"));
    assert_eq!(ws.connect_ui.yes.replace, [("main".to_string(), CertKind::SelfSigned)], "the row says what went");
}

#[test]
fn the_page_says_which_certificate_its_servers_show_and_keeps_it_when_the_sheet_closes() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.hold(CertKind::SelfSigned);
    let card = |ws: &Ws| crate::ws_host_pages::page_card(ws, &RefAny::new(()), &page);
    assert!(has_id(&card(&ws), "workspace-page-cert-look") && !has_id(&card(&ws), "workspace-page-cert-0"));
    go(&mut ws, ConnectAct::Look { page: page.clone() });
    assert_eq!(ws.connect_ui.kinds[&page][0].1, CertKind::SelfSigned);
    assert!(ws.connect_ui.idle() && has_id(&card(&ws), "workspace-page-cert-0"));
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    press(&mut ws, Act::CloseSheet);
    assert_eq!(ws.connect_ui.kinds[&page][0].1, CertKind::SelfSigned);
    assert!(fake.calls().is_empty(), "a look orders nothing");
}

#[test]
fn stop_renewal_asks_first_and_the_servers_keep_nothing() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    let card = |ws: &Ws| crate::ws_host_pages::page_card(ws, &RefAny::new(()), &page);
    assert!(!has_id(&card(&ws), "workspace-page-cert-stop"));
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    press(&mut ws, Act::CloseSheet);
    assert!(has_id(&card(&ws), "workspace-page-cert-stop"));
    let stop = Act::PageConnect(ConnectAct::StopRenewal { page: page.clone() });
    press(&mut ws, Act::Ask(Box::new(stop.clone())));
    assert!(matches!(ws.sheet, Sheet::Question(_)));
    assert_eq!(crate::ws_question::words(&ws, &stop).1.get("host"), Some(CASE_SHOP_HOST));
    press(&mut ws, Act::Sure(Box::new(stop)));
    assert_eq!(fake.calls().last().map(String::as_str), Some("stop renewal shop.example.com main"));
    assert!(matches!(ws.connect_ui.kinds[&page][0].1, CertKind::ByHand { .. }), "{:?}", ws.connect_ui.kinds);
    assert!(!has_id(&card(&ws), "workspace-page-cert-stop"));
}

#[test]
fn a_registration_that_fails_once_is_green_after_try_again() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.fail_register_once();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done", "done", "done", "failed", "waiting"]);
    assert_eq!(stop_at(&ws, Step::Registered).fix, ConnectFix::TryAgain);
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-fix-registered") && has_id(&dom, "workspace-connect-again-registered"));
    go(&mut ws, ConnectAct::Again(Step::Registered));
    assert_eq!(rows(&ws), ["done"; 5]);
}

#[test]
fn the_records_by_hand_are_shown_and_dns_decides() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, cf, _) = shop();
    fill(&mut ws, &page, "");
    go(&mut ws, ConnectAct::Way(Way::Manual));
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["skipped", "skipped", "done", "done", "done"]);
    assert!(cf.sim.records(&cf.zone).is_empty(), "nothing was written by the app");
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-rows"), "the records are in place: there is nothing to add");
    ws.connect_ui.rows[index(Step::Resolves)] = Row::Running;
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-rows") && has_id(&dom, "workspace-connect-copy"));
    let (rows, text) = manual(&ws.connect_ui).expect("the rows");
    assert_eq!(rows.len(), 2);
    assert!(SHOP_ADDRESSES.iter().all(|address| text.contains(address)));
}

#[test]
fn every_sheet_has_a_name_and_a_title() {
    let _words = crate::l10n::in_english();
    let (ws, page, _, _) = shop();
    for (which, name_of) in [(ConnectSheet::Setup { page: page.clone() }, "page-connect"), (ConnectSheet::Progress { page }, "page-connect-progress")] {
        assert_eq!(name(&which), name_of);
        assert_eq!(show(&ws, &which).0, "azworkspace-pageconnect-title");
    }
}

// ---- the keychain ----

/// A closed gate over a keyring that counts, as at the start of the app (not a sample run).
fn behind_a_gate(ws: &mut Ws) -> Arc<CountingKeyring> {
    let counting = Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let person: Arc<dyn KeyringStore> = Arc::new(GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a workspace action"));
    let timer: Arc<dyn KeyringStore> = Arc::new(GatedKeyring::new(counting.clone(), gate.clone()));
    ws.services = Services { sample_dns: None, keyring: person, timer_keyring: timer, gate, ..ws.services.clone() };
    ws.proof.given();
    counting
}

/// The shop behind a closed gate over a keyring that counts.
fn closed_shop() -> (Ws, String, Arc<CountingKeyring>) {
    let cf = cloudflare();
    let (mut ws, page) = shop_with(&cf, SwitchDns::answering(&SHOP_ADDRESSES), &FakeConnect::new());
    let counting = behind_a_gate(&mut ws);
    (ws, page, counting)
}

#[test]
fn the_keychain_is_untouched_until_connect_is_pressed_and_a_good_token_is_kept_for_its_zone() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, counting) = closed_shop();
    assert_eq!(counting.operations(), 0, "the start reads nothing");
    fill(&mut ws, &page, TOKEN);
    assert_eq!((counting.counts(), counting.names().len()), ((2, 0, 0), 0), "the host and its zone were asked for, and nothing was there");
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(counting.names(), [zone_token_entry(CASE_SHOP_ZONE)]);
    assert_eq!((counting.counts(), &ws.connect_ui.kept), ((2, 1, 0), &Kept::Saved));
    assert!(ws.connect_ui.drafts.token.is_empty(), "it is in the keychain and not in the field any more");
    // closing forgets the token; the next flow finds it at the zone and does not ask
    ws.close_sheet();
    assert!(ws.connect_ui.token.is_none() && matches!(ws.connect_ui.access, Access::NotLooked));
    fill(&mut ws, &page, "");
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-token-saved") && !has_id(&dom, "workspace-connect-token"));
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!((counting.counts(), &ws.connect_ui.kept), ((4, 1, 0), &Kept::AsBefore));
}

/// The sheet shows no field when the keychain has a token: what was typed for another host must not be used in its place.
#[test]
fn a_typed_token_that_is_no_longer_shown_is_gone() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, counting) = closed_shop();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    ws.close_sheet();
    go(&mut ws, ConnectAct::Open { page });
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Token), "token-of-another-zone");
    go(&mut ws, ConnectAct::Find);
    assert!(ws.connect_ui.drafts.token.is_empty() && matches!(ws.connect_ui.access, Access::Token(_)));
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");
    go(&mut ws, ConnectAct::Start);
    assert_eq!((rows(&ws), counting.names()), (vec!["done"; 5], vec![zone_token_entry(CASE_SHOP_ZONE)]));
}

#[test]
fn a_token_that_is_no_good_is_not_kept() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, counting) = closed_shop();
    for token in ["token-that-was-rolled", "token-of-another-zone", "token-without-dns-edit", "nobody-knows-this-one"] {
        fill(&mut ws, &page, token);
        go(&mut ws, ConnectAct::Start);
        assert_eq!(rows(&ws)[0], "failed", "{token}");
        assert!(counting.names().is_empty(), "{token}");
        ws.close_sheet();
    }
}

#[test]
fn the_timer_never_reaches_the_keychain() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, counting) = closed_shop();
    let dns = SwitchDns::answering(&[]);
    ws.services.connect_dns = dns.clone();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    let before = counting.operations();
    ws.connect_ui.next_at = Some(0);
    go(&mut ws, ConnectAct::Poll);
    assert_eq!(counting.operations(), before, "asking DNS again reads no credential");
}

#[test]
fn a_provider_key_is_pasted_saved_and_kept_in_the_keychain() {
    let _words = crate::l10n::in_english();
    let cf = cloudflare();
    let dns = StaticDns::new().with(CASE_SHOP_ZONE, Kind::Ns, &["hydrogen.ns.hetzner.com", "oxygen.ns.hetzner.com"]).with(CASE_SHOP_HOST, Kind::A, &SHOP_ADDRESSES);
    let (mut ws, page) = shop_with(&cf, Arc::new(dns), &FakeConnect::new());
    let counting = behind_a_gate(&mut ws);
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    assert_eq!(ws.connect_ui.way(), Some(Way::Provider(ProviderId::Hetzner)));
    assert!(matches!(ws.connect_ui.access, Access::Missing));
    assert_eq!(counting.counts(), (1, 0, 0), "Find asked whether a key is there");
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-provider-key-field") && has_id(&dom, "workspace-connect-save-key"));
    assert!(!has_id(&dom, "workspace-connect-provider-key"));
    // Save with nothing pasted keeps nothing
    go(&mut ws, ConnectAct::SaveKey);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-provider-key-empty"));
    assert!(counting.names().is_empty());
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::ProviderKey), "  hetzner-dns-token-0000  ");
    go(&mut ws, ConnectAct::SaveKey);
    assert!(matches!(ws.connect_ui.access, Access::Key));
    assert!(ws.connect_ui.drafts.provider_key.is_empty(), "the pasted text is wiped");
    assert_eq!(counting.names(), [ProviderId::Hetzner.entry_name()]);
    let kept = SavedKey::load(ProviderId::Hetzner, counting.as_ref()).expect("readable").expect("kept");
    assert_eq!(kept.get("token"), Some("hetzner-dns-token-0000"));
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-provider-key-field") && has_id(&dom, "workspace-connect-provider-key"));
}

#[test]
fn a_pasted_key_of_several_parts_fills_the_fields_in_order() {
    let _words = crate::l10n::in_english();
    let fields = pasted_fields(ProviderId::Porkbun, "pk1_abc\nsk1_def").expect("two parts");
    assert_eq!(fields, [("api_key", "pk1_abc"), ("secret_key", "sk1_def")]);
    assert!(pasted_fields(ProviderId::Hetzner, "one two").is_err(), "more parts than fields");
    assert_eq!(pasted_fields(ProviderId::Ovh, "a b c").expect("the region is left out").len(), 3);
}

#[test]
fn a_site_the_network_serves_is_skipped_and_the_row_says_so() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.serve_already(CASE_SHOP_HOST);
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(ws.connect_ui.registration, Some(Registration::AlreadyServed));
    assert_eq!(fake.calls(), ["certificate shop.example.com http"], "nothing was registered");
    // Try again from the row: the flag is set again by the answer, not kept from before
    go(&mut ws, ConnectAct::Again(Step::Registered));
    assert_eq!(ws.connect_ui.registration, Some(Registration::AlreadyServed));
}

#[test]
fn the_page_takes_the_connected_host_as_its_address() {
    let _words = crate::l10n::in_english();
    let cf = cloudflare();
    let www = "www.example.com";
    let dns = StaticDns::new().with(CASE_SHOP_ZONE, Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"]).with(www, Kind::A, &SHOP_ADDRESSES);
    let (mut ws, page) = shop_with(&cf, Arc::new(dns), &FakeConnect::new());
    assert_eq!(ws.workspace.page(&page).map(|p| p.address.clone()).as_deref(), Some(CASE_SHOP_HOST));
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Host), www);
    go(&mut ws, ConnectAct::Find);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Token), TOKEN);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");
    let rev = ws.workspace.pages.rev;
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(ws.workspace.page(&page).map(|p| p.address.clone()).as_deref(), Some(www));
    assert!(ws.workspace.pages.rev > rev, "changed through the setter of the Address sheet");
}

#[test]
fn without_an_owner_key_registered_stops_and_the_imported_key_lets_it_go_on() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, fake) = shop();
    fake.lose_owner_key();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done", "done", "done", "failed", "waiting"]);
    let stop = stop_at(&ws, Step::Registered);
    assert_eq!((stop.fix, stop.words.key.as_str()), (ConnectFix::ImportKey, azworkspace_core::connect::NO_OWNER_KEY));
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-owner-key") && has_id(&dom, "workspace-connect-import-key"));
    assert!(!has_id(&dom, "workspace-connect-again-registered"));
    // nothing pasted: nothing happens
    go(&mut ws, ConnectAct::ImportKey);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-owner-key-empty"));
    assert!(!fake.has_owner_key());
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::OwnerKey), "azproxy-owner-key 1 suite 3 root 00");
    go(&mut ws, ConnectAct::ImportKey);
    assert!(fake.has_owner_key());
    assert!(ws.connect_ui.drafts.owner_key.is_empty(), "the pasted key is wiped");
    assert_eq!(rows(&ws), ["done"; 5], "Registered ran again by itself");
    assert!(!format!("{:?}", ws.connect_ui).contains("root 00"), "no Debug output holds the key");
}

// ---- Domain Connect ----

fn sample_dc_discovery(one: TemplateState, two: TemplateState) -> DcDiscovery {
    DcDiscovery {
        discovery: Discovery {
            input: CASE_SHOP_HOST.to_string(),
            zone: CASE_SHOP_ZONE.to_string(),
            host: Some("shop".to_string()),
            name_servers: vec!["anna.ns.cloudflare.com".to_string(), "bob.ns.cloudflare.com".to_string()],
            endpoint: Some("api.cloudflare.com/client/v4/dns/domainconnect".to_string()),
            found_by: Some(azworkspace_core::domain_connect::FoundBy::Txt),
            settings: Some(azworkspace_core::domain_connect::ProviderSettings {
                provider_id: "cloudflare.com".to_string(),
                provider_name: "Cloudflare".to_string(),
                provider_display_name: Some("Cloudflare".to_string()),
                url_api: "https://api.cloudflare.com/client/v4/dns/domainconnect".to_string(),
                url_sync_ux: Some("https://dash.cloudflare.com/domainconnect".to_string()),
                url_async_ux: None,
            }),
            template: one,
            problems: Vec::new(),
        },
        one_server: one,
        two_servers: two,
    }
}

#[test]
fn domain_connect_chip_requires_sync_url_template_and_signer() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    go(&mut ws, ConnectAct::Open { page });
    go(&mut ws, ConnectAct::Choose(Choosing::Way));

    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-way-domain-connect"), "not offered without DC discovery");

    ws.connect_ui.dc = Some(sample_dc_discovery(TemplateState::NotOnboarded, TemplateState::NotOnboarded));
    ws.connect_ui.can_sign = true;
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-way-domain-connect"), "not offered when no template is Known");

    ws.connect_ui.dc = Some(sample_dc_discovery(TemplateState::Known, TemplateState::Known));
    ws.connect_ui.can_sign = false;
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-way-domain-connect"), "not offered without signer");

    ws.connect_ui.can_sign = true;
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-way-domain-connect"));

    go(&mut ws, ConnectAct::Way(Way::DomainConnect));
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-dc-note"));
    assert!(!has_id(&dom, "workspace-connect-token"));
    assert!(!has_id(&dom, "workspace-connect-dc-warning"));
}

#[test]
fn domain_connect_skips_token_waits_for_dns_suppresses_replace_and_exposes_open_and_copy() {
    let _words = crate::l10n::in_english();
    let cf = cloudflare();
    let dns = SwitchDns::answering(&[]);
    let (mut ws, page) = shop_with(&cf, dns.clone(), &FakeConnect::new());
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    ws.connect_ui.dc = Some(sample_dc_discovery(TemplateState::Known, TemplateState::Known));
    ws.connect_ui.can_sign = true;
    go(&mut ws, ConnectAct::Way(Way::DomainConnect));
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");
    go(&mut ws, ConnectAct::Start);

    assert_eq!(rows(&ws), ["skipped", "running", "running", "waiting", "waiting"]);
    assert!(ws.connect_ui.token.is_none());
    let url = ws.connect_ui.dc_url.clone().expect("signed URL stored");
    assert!(url.contains("/services/pages-proxy-2/apply?"), "{url}");
    assert!(url.contains("host=shop&"), "{url}");

    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(has_id(&dom, "workspace-connect-dc-open"));
    assert!(has_id(&dom, "workspace-connect-dc-copy"));

    let mut open_effects = Vec::new();
    crate::ws_host_connect::reduce(&mut ws, ConnectAct::OpenDcLink, &mut open_effects);
    assert_eq!(open_effects, vec![crate::ws_actions::Effect::OpenUrl(url.clone())]);

    let mut copy_effects = Vec::new();
    crate::ws_host_connect::reduce(&mut ws, ConnectAct::CopyDcLink, &mut copy_effects);
    assert_eq!(copy_effects, vec![crate::ws_actions::Effect::Copy(url)]);

    // orange cloud stops Resolves without offering Cloudflare Replace button
    dns.answer(&["104.16.10.20"]);
    ws.connect_ui.next_at = Some(0);
    go(&mut ws, ConnectAct::Poll);
    assert_eq!(stop_at(&ws, Step::Resolves).fix, ConnectFix::ReplaceRecords);
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-replace"), "no Replace button for Domain Connect");

    // once DNS matches and polling runs again, both Records and Resolves turn Done
    dns.answer(&SHOP_ADDRESSES);
    go(&mut ws, ConnectAct::Again(Step::Resolves));
    assert_eq!(rows(&ws), ["skipped", "done", "done", "done", "done"]);
    let (_, dom) = show(&ws, &open_sheet(&ws));
    assert!(!has_id(&dom, "workspace-connect-dc-open"));
    assert!(!has_id(&dom, "workspace-connect-dc-copy"));

    ws.close_sheet();
    assert!(ws.connect_ui.dc.is_none());
    assert!(ws.connect_ui.dc_url.is_none());
    assert!(!ws.connect_ui.can_sign);
}

#[test]
fn domain_connect_start_refuses_unonboarded_template_ipv6_and_three_servers() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _, _) = shop();
    go(&mut ws, ConnectAct::Open { page: page.clone() });
    ws.connect_ui.dc = Some(sample_dc_discovery(TemplateState::Known, TemplateState::NotOnboarded));
    ws.connect_ui.can_sign = true;
    go(&mut ws, ConnectAct::Way(Way::DomainConnect));
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");

    // main network has 2 servers, but pages-proxy-2 is NotOnboarded
    go(&mut ws, ConnectAct::Start);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-dc-why-no-template"));
    assert!(ws.connect_ui.dc_url.is_none());

    // 2 servers with IPv6 address refused
    ws.connect_ui.dc = Some(sample_dc_discovery(TemplateState::Known, TemplateState::Known));
    let first_server = match &ws.connect_ui.target {
        Some(Target::Network(id)) => ws.workspace.network(id).unwrap().members[0].clone(),
        other => panic!("expected network target, got {other:?}"),
    };
    let saved_ip = ws.workspace.server_mut(&first_server).unwrap().ipv4.clone();
    ws.workspace.server_mut(&first_server).unwrap().ipv4 = Some("2001:db8::1".to_string());
    go(&mut ws, ConnectAct::Start);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-dc-addresses"));
    ws.workspace.server_mut(&first_server).unwrap().ipv4 = saved_ip;

    // 3 servers in the network refused
    let net_id = match &ws.connect_ui.target {
        Some(Target::Network(id)) => id.clone(),
        other => panic!("expected network target, got {other:?}"),
    };
    let extra = ws.workspace.pages_vm_servers().iter().find(|s| !ws.workspace.network(&net_id).unwrap().members.contains(&s.id)).unwrap().id.clone();
    let actor = ws.workspace.people.iter().find(|p| p.role == azworkspace_core::admin_model::Role::Owner).map(|p| p.id.clone()).unwrap();
    let c = azworkspace_core::pages::PagesCtx { actor: &actor, today: ws.today(), limits: &ws.limits };
    ws.workspace.set_network_member(&c, &net_id, &extra, true).unwrap();
    go(&mut ws, ConnectAct::Start);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-dc-addresses"));
}

/// Each step counted twice: after a whole flow five were left, and the window asked about work that was long over.
#[test]
fn nothing_runs_any_more_when_a_flow_is_over() {
    let _words = crate::l10n::in_english();
    let (mut ws, page, _cf, _fake) = shop();
    fill(&mut ws, &page, TOKEN);
    go(&mut ws, ConnectAct::Start);
    assert_eq!(rows(&ws), ["done"; 5]);
    assert_eq!(ws.running, 0);
}

/// The sheet was closed while the key was on its way to the keychain, which refused it: nobody was told.
#[test]
fn a_key_that_was_not_kept_is_told_after_the_sheet_was_closed() {
    let (mut ws, _page, _cf, _fake) = shop();
    let flow = ws.connect_ui.flow;
    ws.connect_ui.forget();
    let why = Words::new("azworkspace-key-store-failed").arg("name", "the keychain");
    let _nothing = crate::ws_host_connect::apply(&mut ws, flow, Answer::KeySaved(Err(why.clone())));
    assert_eq!(ws.notice.take(), Some(why));
    let _nothing = crate::ws_host_connect::apply(&mut ws, flow, Answer::KeySaved(Ok(())));
    assert!(ws.notice.take().is_none() && matches!(ws.connect_ui.access, Access::NotLooked));
}
