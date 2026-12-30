use azrun::bridge::Link;
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::{carry::note, *};
use crate::records::{self, Body, Record};

const HOST: &str = "shop.example.org";
const NOW: u64 = 1_800_000_000;
const PASSWORD: &str = "Kestrel-9-lagoon";

fn proxy() -> (TempDir, Store) {
    let dir = TempDir::new("azproxy-firstrun");
    let store = Store::new(dir.path());
    let mut out = Vec::new();
    crate::commands::make_keys(&Store::new(dir.path()), crate::commands::Keys::Missing, &mut out).unwrap();
    store.site(HOST).unwrap().ensure().unwrap();
    (dir, store)
}

fn wish() -> Wish {
    Wish { outside: false, values: vec![("admin".into(), "ada".into())], secrets: vec![("password".into(), PASSWORD.into())] }
}

fn sealed(store: &Store, id: u8) -> Sealed {
    seal(&store.bridge_public().unwrap(), HOST, Do::Setup, [id; 16], &wish(), &mut OsRng).unwrap()
}

/// Every byte that the server wrote.
fn all_files(dir: &std::path::Path) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() { out.extend(all_files(&path)) } else { out.extend(std::fs::read(path).unwrap()) }
    }
    out
}

fn contains(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|part| part == text.as_bytes())
}

#[test]
fn an_order_is_for_one_server_one_site_and_one_number() {
    let ((_a, one), (_b, other)) = (proxy(), proxy());
    let order = sealed(&one, 1);
    assert!(!contains(&order.bytes, PASSWORD));
    assert_eq!(unseal(&one, HOST, &order).unwrap(), wish());
    assert!(unseal(&other, HOST, &order).is_err());
    assert!(unseal(&one, "blog.example.org", &order).is_err());
    assert!(unseal(&one, HOST, &Sealed { id: [2; 16], ..order.clone() }).is_err());
    assert!(unseal(&one, HOST, &Sealed { what: Do::Password, ..order }).is_err());
}

#[test]
fn a_record_carries_the_longest_order_and_nothing_of_it_in_the_clear() {
    let (_dir, store) = proxy();
    let host = format!("{}.example.org", "a.".repeat(118) + "a");
    let long = Wish { values: vec![("title".into(), "x".repeat(MOST_PLAIN - 120))], ..wish() };
    let order = seal(&store.bridge_public().unwrap(), &host, Do::Setup, [7; 16], &long, &mut OsRng).unwrap();
    let record = Record { proxy: crate::records::ForServer::alone("0".repeat(32)), seq: u64::MAX >> 12, issued: NOW, until: None, body: Body::Setup { host, order } };
    let line = record.to_line();
    assert!(line.len() <= records::MAX_RECORD_BYTES, "{}", line.len());
    assert!(!line.contains(PASSWORD));
    assert_eq!(Record::from_line(&line).unwrap(), record);
    assert_eq!(record.counter(), format!("setup:{}", match &record.body { Body::Setup { host, .. } => host.as_str(), _ => "" }));
    let too_long = Wish { values: vec![("title".into(), "x".repeat(MOST_PLAIN))], ..wish() };
    assert!(seal(&store.bridge_public().unwrap(), HOST, Do::Setup, [7; 16], &too_long, &mut OsRng).is_err());
}

#[test]
fn the_server_keeps_it_sealed_for_a_day_and_says_what_came_of_it() {
    let (dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    take(&site, HOST, &sealed(&store, 1), Giver::Owner, NOW, NOW + 5).unwrap();
    assert!(!contains(&all_files(dir.path()), PASSWORD));
    assert_eq!(Outcome::load(&site).unwrap().state, Stage::Waits(For::Version));
    // An older one than a day is not taken.
    assert!(take(&site, HOST, &sealed(&store, 2), Giver::Owner, NOW, NOW + KEEP_SECONDS + 1).is_err());
    assert_eq!(expire(&site, NOW + KEEP_SECONDS), None);
    assert!(sealed_file(&site).is_file());
    assert!(expire(&site, NOW + KEEP_SECONDS + 1).is_some());
    assert!(!sealed_file(&site).exists());
    let end = Outcome::load(&site).unwrap();
    assert_eq!((end.state, end.id.as_str()), (Stage::Refused(Why::TooOld), hex(&[1; 16]).as_str()));
    assert_eq!(Outcome::from_json(&end.to_json()), Some(end));
}

#[test]
fn a_look_hands_over_only_what_can_be_done_and_leaves_a_newer_order_alone() {
    let (_dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    let nowhere = crate::fixtures::runner_link(site.root().join("no.sock"));
    take(&site, HOST, &sealed(&store, 1), Giver::Owner, NOW, NOW).unwrap();
    let mut stand = Stand { version: 3, state: "starting", setup: Some(("", Stage::Waits(For::Order), "")), has_relay: false };
    assert!(follow(&site, HOST, &nowhere, &stand, NOW).is_empty());
    assert!(sealed_file(&site).is_file());
    // The runner does not answer: the order stays.
    stand.state = "unset";
    follow(&site, HOST, &nowhere, &stand, NOW);
    assert!(sealed_file(&site).is_file());
    assert_eq!(Outcome::load(&site).unwrap().state, Stage::Waits(For::Runner));
    // The runner tells of the order: it is over, and the secret goes.
    let id = hex(&[1; 16]);
    stand.setup = Some((&id, Stage::Done, "WordPress is set up"));
    let lines = follow(&site, HOST, &nowhere, &stand, NOW + 9);
    assert_eq!(lines, ["setup: shop.example.org: done: WordPress is set up"]);
    assert!(!sealed_file(&site).exists());
    assert_eq!(Outcome::load(&site).unwrap().said, "WordPress is set up");
    // What the runner still tells of the old one does nothing to a new one.
    take(&site, HOST, &sealed(&store, 2), Giver::Owner, NOW, NOW + 10).unwrap();
    assert!(!note(&site, &id, Do::Setup, Stage::Done, "", NOW + 11).unwrap());
    assert!(sealed_file(&site).is_file());
}

/// The runner keeps an order while the site is closed, and none beside an app that answers.
#[test]
fn an_order_that_waits_beside_an_app_that_answers_is_given_again() {
    let (_dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    let nowhere = crate::fixtures::runner_link(site.root().join("no.sock"));
    take(&site, HOST, &sealed(&store, 1), Giver::Owner, NOW, NOW).unwrap();
    let id = hex(&[1; 16]);
    for (state, waits_for, then) in [("unset", For::Look, For::Look), ("ready", For::Look, For::Runner), ("ready", For::OtherServer, For::Runner)] {
        let stand = Stand { version: 3, state, setup: Some((&id, Stage::Waits(waits_for), "")), has_relay: false };
        follow(&site, HOST, &nowhere, &stand, NOW);
        assert_eq!(Outcome::load(&site).unwrap().state, Stage::Waits(then), "{state} {waits_for:?}");
        assert!(sealed_file(&site).is_file());
    }
}

#[test]
fn an_order_that_cannot_be_written_leaves_no_note_that_it_waits() {
    let (_dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    // Something stands in the place of the file.
    std::fs::create_dir_all(sealed_file(&site).join("x")).unwrap();
    assert!(take(&site, HOST, &sealed(&store, 1), Giver::Owner, NOW, NOW).is_err());
    assert_eq!(Outcome::load(&site), None);
    std::fs::remove_dir_all(sealed_file(&site)).unwrap();
    take(&site, HOST, &sealed(&store, 2), Giver::Key, NOW, NOW + 1).unwrap();
}

#[test]
fn a_damaged_order_goes_and_the_owner_hears_of_it() {
    let (_dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    take(&site, HOST, &sealed(&store, 1), Giver::Owner, NOW, NOW).unwrap();
    std::fs::write(sealed_file(&site), "azproxy-setup-sealed 1\nissued x\n").unwrap();
    let stand = Stand { version: 1, state: "unset", setup: None, has_relay: false };
    assert_eq!(follow(&site, HOST, &crate::fixtures::runner_link(site.root().join("no.sock")), &stand, NOW + 1).len(), 1);
    assert!(!sealed_file(&site).exists());
    assert_eq!(Outcome::load(&site).unwrap().state, Stage::Refused(Why::Seal));
    std::fs::write(outcome_file(&site), "x").unwrap();
    assert_eq!(Outcome::load(&site).unwrap().state, Stage::NotKnown);
}

#[test]
fn a_setup_for_an_outside_database_waits_for_it() {
    let (_dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    let order = seal(&store.bridge_public().unwrap(), HOST, Do::Setup, [4; 16], &Wish { outside: true, ..wish() }, &mut OsRng).unwrap();
    take(&site, HOST, &order, Giver::Owner, NOW, NOW).unwrap();
    let stand = Stand { version: 1, state: "unset", setup: Some(("", Stage::Waits(For::Order), "")), has_relay: false };
    follow(&site, HOST, &crate::fixtures::runner_link(site.root().join("no.sock")), &stand, NOW);
    assert_eq!(Outcome::load(&site).unwrap().state, Stage::Waits(For::Database));
    assert!(sealed_file(&site).is_file());
}

#[test]
fn an_order_of_a_deploy_key_never_takes_the_place_of_another_one() {
    let (_dir, store) = proxy();
    let site = store.site(HOST).unwrap();
    take(&site, HOST, &sealed(&store, 1), Giver::Owner, NOW, NOW).unwrap();
    assert_eq!(take(&site, HOST, &sealed(&store, 2), Giver::Key, NOW, NOW + 1).unwrap_err().code, "setup-order");
    assert_eq!(Outcome::load(&site).unwrap().id, hex(&[1; 16]), "the owner's order waits as before");
    assert!(note(&site, &hex(&[1; 16]), Do::Setup, Stage::Refused(Why::Step), "", NOW + 2).unwrap());
    take(&site, HOST, &sealed(&store, 2), Giver::Key, NOW, NOW + 3).unwrap();
    take(&site, HOST, &sealed(&store, 3), Giver::Owner, NOW, NOW + 4).unwrap();
    assert_eq!(Outcome::load(&site).unwrap().id, hex(&[3; 16]));
}
