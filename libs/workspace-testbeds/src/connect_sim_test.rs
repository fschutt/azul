//! "Connect" of a page (`azworkspace_core::connect`) against the Cloudflare simulator on the virtual network, with a
//! zone-scoped token, and DNS from a static resolver. Nothing leaves the machine and no real token is used.

use std::{net::IpAddr, sync::Arc};

use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    connect::{certify, register, resolves, ConnectFix, Connector, Goes, Plan, Points, Proof, Resolved, Serve, Step, Stop, Yes},
    connect_fake::FakeConnect,
    dns::{Kind, StaticDns},
    limits::Limits,
    stalwart_plan::Secret,
};

use crate::{
    cloudflare_sim::{CloudflareSim, Token},
    net::VirtualNet,
};

const HOST: &str = "www.example.org";
const ZONE_TOKEN: &str = "zone-token-example-org-0000000000";

struct World {
    net: VirtualNet,
    sim: CloudflareSim,
    zone_id: String,
    other_id: String,
}

fn world() -> World {
    let net = VirtualNet::new();
    let sim = CloudflareSim::new();
    let zone_id = sim.add_zone("example.org", "active");
    let other_id = sim.add_zone("other.example", "active");
    sim.add_zone_token(ZONE_TOKEN, &["example.org"], true);
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    World { net, sim, zone_id, other_id }
}

fn client<'a>(world: &'a World, token: &str) -> Cloudflare<'a> {
    Cloudflare::new(&world.net, Secret::new(token), Endpoints::production(), Limits::default())
}

fn plan() -> Plan {
    Plan::new(HOST, &[IpAddr::from([198, 51, 100, 31]), IpAddr::from([198, 51, 100, 32])]).expect("a plan")
}

/// The plan after a yes to what this stop showed.
fn agreed(stop: &Stop) -> Plan {
    let Goes::Records(records) = &stop.goes else { panic!("no records in {stop:?}") };
    Plan { given_up: records.clone(), ..plan() }
}

fn at_host(world: &World) -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = world.sim.records(&world.zone_id).into_iter().filter(|(_, name, ..)| name == HOST).map(|(kind, _, content, ..)| (kind, content)).collect();
    list.sort();
    list
}

#[test]
fn every_step_is_green_with_a_zone_token() {
    let w = world();
    let cf = client(&w, ZONE_TOKEN);
    let connector = Connector::new(&cf);
    let zone = connector.token(&plan()).expect("the token sees the zone");
    assert_eq!(zone.name, "example.org");
    let done = connector.records(&plan(), &zone).expect("written");
    assert_eq!(done.created.len(), 2);
    assert_eq!(at_host(&w), [("A".to_string(), "198.51.100.31".to_string()), ("A".to_string(), "198.51.100.32".to_string())]);
    // the records are ours: a second run keeps them
    let again = connector.records(&plan(), &zone).expect("kept");
    assert_eq!((again.created.len(), again.kept.len()), (0, 2));
    let dns = StaticDns::new().with(HOST, Kind::A, &["198.51.100.31", "198.51.100.32"]);
    assert_eq!(resolves(&dns, &plan(), 100, 100), Ok(Resolved::Done));
    let fake = FakeConnect::new();
    let serve = Serve::Network("main".to_string());
    register(&fake, &serve, HOST, Some(&Points::Folder("site".to_string()))).expect("registered");
    let token = Secret::new(ZONE_TOKEN);
    assert_eq!(certify(&fake, &serve, HOST, true, Some(&token), &Yes::default()).map(|(proof, _)| proof), Ok(Proof::Http));
}

#[test]
fn a_token_that_is_not_active_stops_with_a_new_token() {
    let w = world();
    w.sim.add_token_with(Token { value: "old-token".to_string(), status: "disabled".to_string(), can_read: true, can_edit: true });
    let cf = client(&w, "old-token");
    let stop = Connector::new(&cf).token(&plan()).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Token, ConnectFix::NewToken));
}

#[test]
fn a_token_of_another_zone_does_not_see_the_host() {
    let w = world();
    w.sim.add_zone_token("other-token", &["other.example"], true);
    let cf = client(&w, "other-token");
    let stop = Connector::new(&cf).token(&plan()).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Token, ConnectFix::AddZone));
    assert_eq!((stop.words.key.as_str(), stop.words.get("right")), ("azworkspace-connect-not-listed", Some("Zone / Zone / Read")));
    // and its calls on the zone it does not see are refused
    assert_eq!(cf.records(&w.zone_id).unwrap_err().key, "azworkspace-cf-token-denied");
    assert!(cf.records(&w.other_id).is_ok());
}

#[test]
fn a_token_without_dns_edit_stops_on_the_token_row_before_anything_is_written() {
    let w = world();
    w.sim.add_zone_token("read-only", &["example.org"], false);
    let cf = client(&w, "read-only");
    let stop = Connector::new(&cf).token(&plan()).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Token, ConnectFix::TokenPermission));
    assert_eq!(stop.words.get("right"), Some("Zone / DNS / Edit"));
    assert!(at_host(&w).is_empty());
}

/// Where Cloudflare does not tell the right to change records, the token counts as good, and the first write says it.
#[test]
fn a_right_that_cloudflare_does_not_tell_is_seen_at_the_records() {
    let w = world();
    w.sim.add_zone_token("read-only", &["example.org"], false);
    w.sim.say_nothing_about_dns();
    let cf = client(&w, "read-only");
    let connector = Connector::new(&cf);
    let zone = connector.token(&plan()).expect("nothing speaks against it");
    let stop = connector.records(&plan(), &zone).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Token, ConnectFix::TokenPermission));
    assert!(at_host(&w).is_empty());
}

#[test]
fn records_of_somebody_else_go_only_when_the_person_says_replace() {
    let w = world();
    w.sim.put_record(&w.zone_id, "A", HOST, "203.0.113.9", None, None);
    let cf = client(&w, ZONE_TOKEN);
    let connector = Connector::new(&cf);
    let zone = connector.token(&plan()).expect("zone");
    let stop = connector.records(&plan(), &zone).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Records, ConnectFix::ReplaceRecords));
    assert!(stop.words.get("records").unwrap_or_default().contains("203.0.113.9"));
    assert_eq!(at_host(&w), [("A".to_string(), "203.0.113.9".to_string())]);
    // another record came to light after the question: the yes was not about it
    let yes = agreed(&stop);
    w.sim.put_record(&w.zone_id, "A", HOST, "203.0.113.10", None, None);
    let more = connector.records(&yes, &zone).unwrap_err();
    assert!(more.words.get("records").unwrap_or_default().contains("203.0.113.10"), "{more:?}");
    assert_eq!(at_host(&w).len(), 2, "nothing went");
    let done = connector.records(&agreed(&more), &zone).expect("replaced");
    assert_eq!(done.deleted, ["A 203.0.113.9", "A 203.0.113.10"]);
    assert_eq!(at_host(&w).len(), 2);
}

#[test]
fn an_orange_cloud_is_in_the_way_and_shows_in_dns() {
    let w = world();
    w.sim.put_proxied_record(&w.zone_id, "A", HOST, "198.51.100.31");
    let cf = client(&w, ZONE_TOKEN);
    let connector = Connector::new(&cf);
    let zone = connector.token(&plan()).expect("zone");
    let stop = connector.records(&plan(), &zone).unwrap_err();
    assert_eq!(stop.fix, ConnectFix::ReplaceRecords);
    assert!(stop.words.get("records").unwrap_or_default().contains("proxied"));
    let dns = StaticDns::new().with(HOST, Kind::A, &["104.16.2.3"]);
    let orange = resolves(&dns, &plan(), 100, 100).unwrap_err();
    assert_eq!((orange.step, orange.words.key.as_str()), (Step::Resolves, "azworkspace-connect-orange-cloud"));
    connector.records(&agreed(&stop), &zone).expect("replaced");
    assert!(!w.sim.records(&w.zone_id).is_empty());
}
