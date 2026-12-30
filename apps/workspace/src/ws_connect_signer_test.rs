//! End-to-end Pages Domain Connect flow through `ws_connect` against the local testbeds lab
//! (real `azworkspace_signer` with throw-away RSA key, `DcProvider` simulator in Cloudflare,
//! GoDaddy and Other flavours, loopback authoritative DNS server, `Browser`, and `FakeConnect`).
//! Nothing leaves this computer.

use std::{net::Ipv4Addr, path::PathBuf, sync::Arc};

use azul::prelude::RefAny;
use azworkspace_core::{
    admin_model::{Role, Workspace},
    connect::{ConnectFix, Proof, Step, Way},
    connect_fake::FakeConnect,
    dns::{DnsLookup, Kind, MicroDns},
    domain_connect::Service,
    limits::Limits,
    networks::NetworkKind,
    pages::PagesCtx,
    words::Words,
};
use azworkspace_testbeds::{
    browser::Browser,
    dc_sim::{Config, Event, Flavour},
    dns_server::Rdata,
    lab::{Lab, DOMAIN},
};

use crate::{
    has_id,
    screen,
    ws::{production_signer, Services, Sheet, Ws},
    ws_actions::Effect,
    ws_connect::{self, index, ConnectAct, ConnectField, ConnectSheet, Choosing, Job, Out, Row, Target, World},
    ws_fakes::{SampleReach, SampleSigner, SHOP_ADDRESSES},
};

struct Run {
    opened_urls: Vec<String>,
    copied: Vec<String>,
    notices: Vec<Words>,
}

impl Run {
    fn new() -> Run {
        Run { opened_urls: Vec::new(), copied: Vec::new(), notices: Vec::new() }
    }
}

fn pump(ws: &mut Ws, cmds: Vec<ws_connect::Cmd>, run: &mut Run) {
    let mut queue = Vec::new();
    for cmd in cmds {
        match cmd {
            screen::Cmd::Open(sheet) => ws.sheet = Sheet::PageConnect(sheet),
            screen::Cmd::Close => ws.close_sheet(),
            screen::Cmd::Notice(words) => {
                ws.notice = words.clone();
                if let Some(w) = words {
                    run.notices.push(w);
                }
            }
            screen::Cmd::Copy(text) | screen::Cmd::CopySays(text, _) => run.copied.push(text),
            screen::Cmd::CopySecret(text) => run.copied.push(text.to_string()),
            screen::Cmd::Out(Out::OpenUrl(url)) => run.opened_urls.push(url),
            screen::Cmd::Out(Out::OpenUpdates) => crate::ws_host_fleet::open(ws),
            screen::Cmd::Out(Out::Update { group, proxies }) => panic!("the servers of this bed are new: {group} {proxies:?}"),
            screen::Cmd::Out(Out::Job { work, .. }) => queue.push(work),
            screen::Cmd::Save | screen::Cmd::Log(..) | screen::Cmd::Notify(_) | screen::Cmd::Unfocus => {}
        }
    }
    while let Some(work) = queue.pop() {
        let world = World {
            http: ws.services.http.clone(),
            dns: ws.services.connect_dns.clone(),
            keyring: ws.services.keyring_for_jobs(),
            reach: ws.services.reach.clone(),
            backend: ws.services.backends.connect.clone(),
            fleet: ws.services.backends.fleet.clone(),
            signer: ws.services.signer.clone(),
            limits: ws.limits.clone(),
        };
        let answer = ws_connect::run(Job { work, world, flow: 0 });
        let pre = crate::ws_host::Pre::of(ws);
        let next = {
            let f = crate::ws_host::facts!(ws, pre, false);
            ws_connect::apply(&mut ws.connect_ui, &mut ws.workspace, &f, answer)
        };
        pump(ws, next, run);
    }
}

fn dispatch(ws: &mut Ws, act: ConnectAct, run: &mut Run) {
    let pre = crate::ws_host::Pre::of(ws);
    let sheet = match &ws.sheet {
        Sheet::PageConnect(sheet) => Some(sheet.clone()),
        _ => None,
    };
    let cmds = {
        let f = crate::ws_host::facts!(ws, pre, true);
        ws_connect::update(&mut ws.connect_ui, &ws.workspace, &f, sheet.as_ref(), act)
    };
    pump(ws, cmds, run);
}

fn lab_dns(lab: &Lab) -> Arc<MicroDns> {
    Arc::new(MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![lab.server.address().to_string()]) })
}

fn setup(lab: &Lab, port_80_open: bool) -> (Ws, String, FakeConnect, Arc<MicroDns>) {
    let dns = lab_dns(lab);
    let fake = FakeConnect::new();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    crate::ws_e2e::scene(&mut ws, "page-connect-card").expect("the shop");
    ws.services.http = Arc::new(lab.net.clone());
    ws.services.signer = Some(production_signer(Arc::new(lab.net.clone())));
    ws.services.connect_dns = dns.clone();
    ws.services.reach = Arc::new(SampleReach(port_80_open));
    ws.services.backends.connect = Arc::new(fake.clone());
    let page = ws.pages_ui.page.clone().expect("the shop page");
    (ws, page, fake, dns)
}

fn network_id_with_count(ws: &Ws, count: usize) -> String {
    ws.workspace.networks_of_kind(NetworkKind::Pages).into_iter().find(|n| n.members.len() == count).expect("network").id.clone()
}

fn set_network_ips(ws: &mut Ws, net_id: &str, ips: &[&str]) {
    let members = ws.workspace.network(net_id).expect("network").members.clone();
    assert_eq!(members.len(), ips.len());
    for (id, ip) in members.iter().zip(ips) {
        ws.workspace.server_mut(id).expect("server").ipv4 = Some((*ip).to_string());
    }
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

fn open_and_start(ws: &mut Ws, page: &str, host: &str, net_id: &str, run: &mut Run) {
    dispatch(ws, ConnectAct::Open { page: page.to_string() }, run);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Host), host);
    dispatch(ws, ConnectAct::Find, run);
    dispatch(ws, ConnectAct::Way(Way::DomainConnect), run);
    dispatch(ws, ConnectAct::Target(Target::Network(net_id.to_string())), run);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Source), "~/Sites/shop");
    dispatch(ws, ConnectAct::Start, run);
}

#[test]
fn full_domain_connect_flow_works_for_every_provider_flavour_one_and_two_servers_and_apex_or_subdomain() {
    let _words = crate::l10n::in_english();
    let cases = [
        (Config::cloudflare(), 1usize, DOMAIN, vec!["198.51.100.31"]),
        (Config::cloudflare(), 2usize, "shop.example.org", SHOP_ADDRESSES.to_vec()),
        (Config::godaddy(), 1usize, "docs.example.org", vec!["198.51.100.31"]),
        (Config::godaddy(), 2usize, DOMAIN, SHOP_ADDRESSES.to_vec()),
        (Config::other(), 1usize, DOMAIN, vec!["198.51.100.31"]),
        (Config::other(), 2usize, "app.example.org", SHOP_ADDRESSES.to_vec()),
    ];
    for (config, count, host, ips) in cases {
        let label = format!("{:?} {count}-server {host}", config.flavour);
        let config_is_unknown = config.flavour == Flavour::Other;
        let lab = Lab::new(config).expect("a lab");
        let (mut ws, page, fake, dns) = setup(&lab, true);
        let net_id = network_id_with_count(&ws, count);
        set_network_ips(&mut ws, &net_id, &ips);

        let mut run = Run::new();
        open_and_start(&mut ws, &page, host, &net_id, &mut run);

        assert_eq!(rows(&ws), ["skipped", "running", "running", "waiting", "waiting"], "{label}");
        assert!(ws.connect_ui.token.is_none(), "{label}: no token stored");
        if config_is_unknown {
            // only an unsigned answer names this company: nothing opens before the person has read its host
            assert!(run.opened_urls.is_empty(), "{label}");
            let (_, dom) = crate::ws_host_connect::sheet(&ws, &RefAny::new(()), &ConnectSheet::Progress { page: page.clone() });
            assert!(crate::ws_mac_test::texts(std::slice::from_ref(&dom)).iter().any(|text| text.contains("dc.dns-example.net")), "{label}: the host is named");
            dispatch(&mut ws, ConnectAct::OpenDcLink, &mut run);
        }
        assert_eq!(run.opened_urls.len(), 1, "{label}: one approval link emitted");
        let url = run.opened_urls[0].clone();
        assert_eq!(ws.connect_ui.dc_url.as_deref(), Some(url.as_str()), "{label}");
        assert!(dns.lookup(host, Kind::A).unwrap_or_default().is_empty(), "{label}: DNS still empty before approval");

        // UI offers Open in browser and Copy link while waiting
        let (_, dom) = crate::ws_host_connect::sheet(&ws, &RefAny::new(()), &ConnectSheet::Progress { page: page.clone() });
        assert!(has_id(&dom, "workspace-connect-dc-open"), "{label}");
        assert!(has_id(&dom, "workspace-connect-dc-copy"), "{label}");

        // Open and Copy buttons trigger the expected host effects
        let mut effects = Vec::new();
        crate::ws_host_connect::reduce(&mut ws, ConnectAct::OpenDcLink, &mut effects);
        assert_eq!(effects, vec![Effect::OpenUrl(url.clone())], "{label}");
        let mut copy_effects = Vec::new();
        crate::ws_host_connect::reduce(&mut ws, ConnectAct::CopyDcLink, &mut copy_effects);
        assert_eq!(copy_effects, vec![Effect::Copy(url.clone())], "{label}");

        // Approve in the simulated browser -> 302 -> DNS updated -> Poll finishes flow
        let browser = Browser::new(&lab.net);
        let opened = browser.get(&url).expect("consent page");
        assert_eq!(opened.status, 200, "{label}: {}", opened.body);
        assert!(dns.lookup(host, Kind::A).unwrap_or_default().is_empty(), "{label}: still empty until approve");
        let back = browser.post(&opened.form_ending("approve").expect("approve form")).expect("approved");
        assert_eq!(back.status, 302, "{label}");

        ws.connect_ui.next_at = Some(0);
        dispatch(&mut ws, ConnectAct::Poll, &mut run);

        assert_eq!(rows(&ws), ["skipped", "done", "done", "done", "done"], "{label}");
        assert_eq!(lab.signer.counters().signed, 1, "{label}");
        let mut resolved = dns.lookup(host, Kind::A).expect("A records");
        resolved.sort();
        let mut expected = ips.clone();
        expected.sort();
        assert_eq!(resolved, expected, "{label}");
        assert_eq!(fake.certified(), [(host.to_string(), Proof::Http)], "{label}");
    }
}

#[test]
fn closed_port_80_stops_on_certificate_with_use_dns_proof() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::cloudflare()).expect("a lab");
    let (mut ws, page, _fake, _dns) = setup(&lab, false);
    let net_id = network_id_with_count(&ws, 1);
    set_network_ips(&mut ws, &net_id, &["198.51.100.31"]);
    let host = "docs.example.org";

    let mut run = Run::new();
    open_and_start(&mut ws, &page, host, &net_id, &mut run);
    let browser = Browser::new(&lab.net);
    let opened = browser.get(&run.opened_urls[0]).expect("consent page");
    assert_eq!(browser.post(&opened.form_ending("approve").expect("approve")).expect("approved").status, 302);

    ws.connect_ui.next_at = Some(0);
    dispatch(&mut ws, ConnectAct::Poll, &mut run);

    assert_eq!(rows(&ws), ["skipped", "done", "done", "done", "failed"]);
    match &ws.connect_ui.rows[index(Step::Certificate)] {
        Row::Failed(stop) => {
            assert_eq!(stop.fix, ConnectFix::UseDnsProof);
            assert_eq!(stop.words.key, "azworkspace-connect-port-80-closed");
        }
        other => panic!("expected UseDnsProof stop, got {other:?}"),
    }
}

#[test]
fn cancelling_on_provider_page_leaves_dns_empty_and_keeps_waiting() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::godaddy()).expect("a lab");
    let (mut ws, page, _fake, dns) = setup(&lab, true);
    let net_id = network_id_with_count(&ws, 1);
    set_network_ips(&mut ws, &net_id, &["198.51.100.31"]);
    let host = "cancel.example.org";

    let mut run = Run::new();
    open_and_start(&mut ws, &page, host, &net_id, &mut run);
    let browser = Browser::new(&lab.net);
    let opened = browser.get(&run.opened_urls[0]).expect("consent page");
    let back = browser.post(&opened.form_ending("cancel").expect("cancel")).expect("cancelled");
    assert_eq!(back.status, 302);
    assert!(back.location.as_deref().is_some_and(|loc| loc.contains("access_denied")));

    assert!(dns.lookup(host, Kind::A).unwrap_or_default().is_empty());
    ws.connect_ui.next_at = Some(0);
    dispatch(&mut ws, ConnectAct::Poll, &mut run);
    assert_eq!(rows(&ws), ["skipped", "running", "running", "waiting", "waiting"]);
    assert!(ws.connect_ui.next_at.is_some());
}

#[test]
fn approval_replaces_old_a_record_in_zone() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::other()).expect("a lab");
    let host = "old.example.org";
    lab.zone.add(host, Rdata::A(Ipv4Addr::new(203, 0, 113, 99)));
    let (mut ws, page, _fake, dns) = setup(&lab, true);
    let net_id = network_id_with_count(&ws, 2);
    set_network_ips(&mut ws, &net_id, &SHOP_ADDRESSES);

    let mut run = Run::new();
    open_and_start(&mut ws, &page, host, &net_id, &mut run);
    assert_eq!(dns.lookup(host, Kind::A).unwrap(), vec!["203.0.113.99"]);
    dispatch(&mut ws, ConnectAct::OpenDcLink, &mut run);

    let browser = Browser::new(&lab.net);
    let opened = browser.get(&run.opened_urls[0]).expect("consent page");
    assert_eq!(browser.post(&opened.form_ending("approve").expect("approve")).expect("approved").status, 302);

    ws.connect_ui.next_at = Some(0);
    dispatch(&mut ws, ConnectAct::Poll, &mut run);
    assert_eq!(rows(&ws), ["skipped", "done", "done", "done", "done"]);
    let mut resolved = dns.lookup(host, Kind::A).unwrap();
    resolved.sort();
    assert_eq!(resolved, SHOP_ADDRESSES);
}

#[test]
fn signer_down_fails_records_cleanly_and_provider_sees_no_open() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::cloudflare()).expect("a lab");
    let (mut ws, page, _fake, _dns) = setup(&lab, true);
    ws.services.signer = Some(Arc::new(SampleSigner { works: false }));
    let net_id = network_id_with_count(&ws, 1);
    set_network_ips(&mut ws, &net_id, &["198.51.100.31"]);

    let mut run = Run::new();
    open_and_start(&mut ws, &page, "down.example.org", &net_id, &mut run);

    assert!(run.opened_urls.is_empty());
    assert!(ws.connect_ui.dc_url.is_none());
    assert_eq!(rows(&ws), ["skipped", "failed", "waiting", "waiting", "waiting"]);
    match &ws.connect_ui.rows[index(Step::Records)] {
        Row::Failed(stop) => assert_eq!(stop.words.key, "azworkspace-dc-signer-unreachable"),
        other => panic!("expected signer failure, got {other:?}"),
    }
    assert!(lab.provider.events().iter().all(|event| !matches!(event, Event::Opened { .. })));
}

#[test]
fn loopback_ip_is_refused_by_real_signer_policy_and_provider_sees_nothing() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::godaddy()).expect("a lab");
    let (mut ws, page, _fake, _dns) = setup(&lab, true);
    let net_id = network_id_with_count(&ws, 1);
    set_network_ips(&mut ws, &net_id, &["127.0.0.1"]);

    let mut run = Run::new();
    open_and_start(&mut ws, &page, "loop.example.org", &net_id, &mut run);

    assert!(run.opened_urls.is_empty());
    assert_eq!(lab.signer.counters().signed, 0);
    assert!(lab.provider.events().iter().all(|event| !matches!(event, Event::Opened { .. })));
    match &ws.connect_ui.rows[index(Step::Records)] {
        Row::Failed(stop) => assert_eq!(stop.words.key, "azworkspace-dc-signer-refused"),
        other => panic!("expected signer refusal, got {other:?}"),
    }
}

#[test]
fn unonboarded_template_is_not_offered_or_refused_on_start() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::godaddy()).expect("a lab");
    lab.provider.set_onboarded(Service::PagesProxyTwo.id(), false);
    let (mut ws, page, _fake, _dns) = setup(&lab, true);
    let two_net = network_id_with_count(&ws, 2);
    set_network_ips(&mut ws, &two_net, &SHOP_ADDRESSES);

    // 1-server template is still onboarded so DC chip appears, but 2-server target is refused
    let mut run = Run::new();
    open_and_start(&mut ws, &page, "two.example.org", &two_net, &mut run);
    assert!(run.opened_urls.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-dc-why-no-template"));
    assert_eq!(lab.signer.counters().signed, 0);

    // when neither template is onboarded, the DC chip is hidden
    lab.provider.set_onboarded(Service::PagesProxy.id(), false);
    let mut run = Run::new();
    dispatch(&mut ws, ConnectAct::Open { page: page.clone() }, &mut run);
    ws.keep_draft(&crate::ws::Field::PageConnect(ConnectField::Host), "none.example.org");
    dispatch(&mut ws, ConnectAct::Find, &mut run);
    dispatch(&mut ws, ConnectAct::Choose(Choosing::Way), &mut run);
    let (_, dom) = crate::ws_host_connect::sheet(&ws, &RefAny::new(()), &ConnectSheet::Setup { page });
    assert!(!has_id(&dom, "workspace-connect-way-domain-connect"));
}

#[test]
fn three_servers_and_ipv6_are_rejected_before_signing() {
    let _words = crate::l10n::in_english();
    let lab = Lab::new(Config::cloudflare()).expect("a lab");
    let (mut ws, page, _fake, _dns) = setup(&lab, true);
    let net_id = network_id_with_count(&ws, 2);
    set_network_ips(&mut ws, &net_id, &["2001:db8::1", "2001:db8::2"]);

    let mut run = Run::new();
    open_and_start(&mut ws, &page, "v6.example.org", &net_id, &mut run);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-dc-addresses"));
    assert!(run.opened_urls.is_empty());
    assert_eq!(lab.signer.counters().signed, 0);

    // add 3rd IPv4 server
    set_network_ips(&mut ws, &net_id, &SHOP_ADDRESSES);
    let extra = ws.workspace.pages_vm_servers().iter().find(|s| !ws.workspace.network(&net_id).unwrap().members.contains(&s.id)).unwrap().id.clone();
    ws.workspace.server_mut(&extra).unwrap().ipv4 = Some("198.51.100.33".to_string());
    let actor = ws.workspace.people.iter().find(|p| p.role == Role::Owner).map(|p| p.id.clone()).unwrap();
    let c = PagesCtx { actor: &actor, today: ws.today(), limits: &ws.limits };
    ws.workspace.set_network_member(&c, &net_id, &extra, true).unwrap();

    let mut run = Run::new();
    dispatch(&mut ws, ConnectAct::Start, &mut run);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pageconnect-dc-addresses"));
    assert!(run.opened_urls.is_empty());
    assert_eq!(lab.signer.counters().signed, 0);
}
