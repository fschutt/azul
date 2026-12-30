//! Certificates whose key a server has that was taken out. "RED when" names the fault that a test is there for.

use std::sync::{Arc, Mutex};

use azlin_mesh::list::{List, Removed, Signed};
use azul_crypto::{
    compat::Es256Key,
    rng::{testing::SeqRng, OsRng},
    sig::SigningKeys,
};
use azul_storage::{testing::TempDir, Transport};

use super::*;
use crate::{
    acme_serve::{Memory, Renewer},
    acme_site::{use_account, Responder, Way},
    ca::{ca, Ca, Prover, SharedCa, DIRECTORY, HOST, NOW},
    netsite::{self, NetworkSite},
    pki,
    plan::Mode,
};

const END: u64 = NOW + 60 * DAY;

fn limits() -> Limits {
    Limits::default()
}

fn key(number: u8) -> Es256Key {
    Es256Key::from_secret(&[number; 32]).unwrap()
}

/// A server with the website, which the owner put on the network `main` and under the authority of the tests.
fn server(dir: &TempDir, name: &str) -> (Store, Store) {
    let store = Store::new(dir.path().join(name));
    let site = store.ensure_site(HOST).unwrap();
    let settings = Settings { directory: DIRECTORY.to_string(), contact: None, terms: Some("https://ca.test/terms.pdf".to_string()), way: Way::Http, names: Vec::new() };
    perm::write_file(&site.acme_file(), settings.to_text().as_bytes(), 0o600, true).unwrap();
    perm::make_private_dir(&netsite::dir(&store)).unwrap();
    let text = NetworkSite { network: "main".to_string(), origin: crate::fixtures::ORIGIN, list: 1, host: HOST.to_string(), publisher: [1; 32], mode: Mode::Auto, closed: false, approval: None, start: None, gone: false, issued: NOW };
    perm::write_file(&netsite::dir(&store).join(format!("{HOST}.txt")), format!("{}sig 00\n", text.body()).as_bytes(), 0o600, true).unwrap();
    (store, site)
}

/// Puts a certificate for the key `number` in place, which ends at `end`. Gives its digest.
fn put(site: &Store, number: u8, end: u64) -> [u8; 32] {
    let chain = pki::chain_for_es256(&[HOST], (NOW - 30 * DAY, end), 9, key(number).public_sec1());
    let bundle = certs::join_bundle(&chain, acme::key_pem(&key(number)).as_bytes());
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&site.bundle_file(), &bundle, 0o600, true).unwrap();
    certs::check(&bundle, &limits(), Policy::Hybrid, NOW, Some(HOST)).unwrap().leaf_sha256
}

/// A look at the website in the network `main`, from which `count` servers were taken out.
fn look(site: &Store, host: &str, count: usize, limits: &Limits, now: u64) -> Result<Vec<String>, Failure> {
    super::look(site, host, Removals { origin: crate::fixtures::ORIGIN, count }, limits, now)
}

fn stand(site: &Store, leaf: &[u8; 32]) -> Option<Stand> {
    note_of(site).unwrap().find(leaf).map(|known| known.stand)
}

fn authority() -> Arc<Ca> {
    Arc::new(ca(&Arc::new(Mutex::new(Vec::new()))))
}

fn revoke_at(site: &Store, authority: &Arc<Ca>, now: u64) -> Vec<String> {
    let handle = Arc::clone(authority);
    let connect = move |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Ok(Box::new(SharedCa(Arc::clone(&handle)))) };
    revoke_due(site, HOST, &limits(), &connect, &|_| {}, now).unwrap()
}

/// The public keys whose certificates the authority took back.
fn taken_back(authority: &Arc<Ca>) -> Vec<Vec<u8>> {
    authority.state.lock().unwrap().revoked.iter().map(|(_, public)| public.clone()).collect()
}

/// RED when a removal leaves the certificate in use as good, when the old one is taken back while it is still shown, or when its key stays on the disk afterwards.
#[test]
fn a_certificate_whose_key_went_is_taken_back_after_a_new_one_is_in_place() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let old = put(&site, 1, END);
    assert_eq!(look(&site, HOST, 0, &limits(), NOW).unwrap(), Vec::<String>::new());
    assert_eq!((stand(&site, &old), is_out(&site, &old)), (Some(Stand::Good), false));
    let lines = look(&site, HOST, 1, &limits(), NOW + 10).unwrap();
    assert!(matches!(lines.as_slice(), [line] if line.contains("has the key of the certificate: a new one is ordered")), "{lines:?}");
    assert_eq!((stand(&site, &old), shown_out(&site)), (Some(Stand::Out { since: NOW + 10, from: From::List }), Some(old)));
    let authority = authority();
    assert_eq!(revoke_at(&site, &authority, NOW + 10 * DAY), Vec::<String>::new(), "it is still shown");

    let new = put(&site, 2, END + DAY);
    let _lines = look(&site, HOST, 1, &limits(), NOW + 20).unwrap();
    assert_eq!((stand(&site, &old), stand(&site, &new), shown_out(&site)), (Some(Stand::ToRevoke { at: NOW + 20 + LATER }), Some(Stand::Good), None));
    assert_eq!(revoke_at(&site, &authority, NOW + 20 + LATER - 1), Vec::<String>::new());
    let lines = revoke_at(&site, &authority, NOW + 20 + LATER);
    assert!(matches!(lines.as_slice(), [line] if line.contains("ca.test has taken the certificate")), "{lines:?}");
    assert_eq!(taken_back(&authority), [key(1).public_sec1().to_vec()]);
    assert_eq!((stand(&site, &old), copy_file(&site, &old).exists(), copy_file(&site, &new).exists()), (Some(Stand::Over), false, true));
    assert!(authority.problems().is_empty(), "{:?}", authority.problems());
}

/// The certificate was renewed a week before the removal, and the old one is good for weeks. RED when only the one in use counts.
#[test]
fn a_certificate_from_before_the_renewal_is_taken_back_too() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let before = put(&site, 1, END);
    let _lines = look(&site, HOST, 0, &limits(), NOW).unwrap();
    let _now = put(&site, 2, END + 60 * DAY);
    let _lines = look(&site, HOST, 0, &limits(), NOW + 10).unwrap();
    assert_eq!(stand(&site, &before), Some(Stand::Good), "no server went");
    let _lines = look(&site, HOST, 1, &limits(), NOW + 7 * DAY).unwrap();
    let authority = authority();
    let _lines = revoke_at(&site, &authority, NOW + 8 * DAY);
    assert_eq!(taken_back(&authority), [key(1).public_sec1().to_vec()]);
    // One that has ended needs no note and no key.
    let _lines = look(&site, HOST, 1, &limits(), END + 1).unwrap();
    assert_eq!(stand(&site, &before), None);
}

/// Another server had asked first, and once the authority is away. RED when that is a trouble for ever, or when a failure counts as done.
#[test]
fn a_request_that_failed_is_made_again_and_one_that_another_server_made_is_enough() {
    let dir = TempDir::new("azproxy-cert-out");
    let ((_one, first), (_two, second)) = (server(&dir, "one"), server(&dir, "two"));
    let authority = authority();
    for site in [&first, &second] {
        put(site, 1, END);
        let _lines = look(site, HOST, 0, &limits(), NOW).unwrap();
        let _lines = look(site, HOST, 1, &limits(), NOW).unwrap();
        put(site, 2, END + DAY);
        let _lines = look(site, HOST, 1, &limits(), NOW).unwrap();
    }
    let away = |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Err("no route".to_string()) };
    let lines = revoke_due(&first, HOST, &limits(), &away, &|_| {}, NOW + LATER).unwrap();
    assert!(matches!(lines.as_slice(), [line] if line.contains("no route")), "{lines:?}");
    assert_eq!(revoke_at(&second, &authority, NOW + LATER).len(), 1);
    assert_eq!(revoke_at(&first, &authority, NOW + LATER + AGAIN - 1), Vec::<String>::new());
    assert_eq!(revoke_at(&first, &authority, NOW + LATER + AGAIN), Vec::<String>::new());
    assert!(taken_back(&authority).len() == 1 && note_of(&first).unwrap().certificates.iter().all(|known| !matches!(known.stand, Stand::ToRevoke { .. })));
}

/// RED when the word of another server counts for a certificate that is not the one in use, or again and again: each time costs an order, and the authority gives five
/// in a week.
#[test]
fn the_word_of_another_server_counts_once_for_each_removal() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let first = put(&site, 1, END);
    let _lines = look(&site, HOST, 3, &limits(), NOW).unwrap();
    hear(&site, HOST, &[7; 32], &limits(), NOW).unwrap();
    assert!(!has_work(&site, NOW), "nobody here knows that one");
    hear(&site, HOST, &first, &limits(), NOW).unwrap();
    assert!(has_work(&site, NOW));
    let _lines = look(&site, HOST, 3, &limits(), NOW).unwrap();
    assert_eq!(stand(&site, &first), Some(Stand::Out { since: NOW, from: From::Peer }));
    let second = put(&site, 2, END + DAY);
    let _lines = look(&site, HOST, 3, &limits(), NOW + 10).unwrap();
    hear(&site, HOST, &second, &limits(), NOW).unwrap();
    let _lines = look(&site, HOST, 3, &limits(), NOW + 20).unwrap();
    assert_eq!(stand(&site, &second), Some(Stand::Good));
    let _lines = look(&site, HOST, 4, &limits(), NOW + 30).unwrap();
    let third = put(&site, 3, END + 2 * DAY);
    let _lines = look(&site, HOST, 4, &limits(), NOW + 40).unwrap();
    hear(&site, HOST, &third, &limits(), NOW).unwrap();
    let _lines = look(&site, HOST, 4, &limits(), NOW + 50).unwrap();
    assert_eq!(stand(&site, &third), Some(Stand::Out { since: NOW + 50, from: From::Peer }));
}

/// Three servers went from `main`, and this server goes into `shop`. RED when the 3 of `main` holds there: the first server that goes from `shop` would keep keys that
/// count as good. Also RED when the 3 of a network counts as three servers that went while this one was in it.
#[test]
fn the_number_of_removals_belongs_to_one_network() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let (main, shop) = (crate::fixtures::ORIGIN, [7; 16]);
    let look_in = |origin: Origin, count: usize, now: u64| super::look(&site, HOST, Removals { origin, count }, &limits(), now).unwrap();
    let first = put(&site, 1, END);
    let _lines = look_in(main, 3, NOW);
    let _lines = look_in(shop, 0, NOW + 10);
    assert_eq!((stand(&site, &first), note_of(&site).unwrap().removals), (Some(Stand::Good), Removals { origin: shop, count: 0 }));
    let _lines = look_in(shop, 1, NOW + 20);
    assert_eq!(stand(&site, &first), Some(Stand::Out { since: NOW + 20, from: From::List }), "one went from shop");
    let second = put(&site, 2, END + DAY);
    let _lines = look_in(shop, 1, NOW + 30);
    let _lines = look_in(main, 3, NOW + 40);
    assert_eq!(stand(&site, &second), Some(Stand::Good), "nobody went from main since this server is in it again");
    let _lines = look_in(main, 4, NOW + 50);
    assert_eq!(stand(&site, &second), Some(Stand::Out { since: NOW + 50, from: From::List }));
}

/// RED when the word that counted in `main` uses up the one of `shop`, because two servers went from each.
#[test]
fn the_word_of_another_server_counts_again_in_another_network() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let mut now = NOW;
    for (number, origin) in [(1, crate::fixtures::ORIGIN), (2, [7; 16])] {
        let leaf = put(&site, number, END + u64::from(number) * DAY);
        let _lines = super::look(&site, HOST, Removals { origin, count: 2 }, &limits(), now).unwrap();
        hear(&site, HOST, &leaf, &limits(), now).unwrap();
        now += 10;
        let _lines = super::look(&site, HOST, Removals { origin, count: 2 }, &limits(), now).unwrap();
        assert_eq!(stand(&site, &leaf), Some(Stand::Out { since: now, from: From::Peer }), "certificate {number}");
    }
}

/// The others name every certificate that is out, also one from before a renewal. RED when the word about that one takes the place of the word about the one in use.
#[test]
fn only_the_word_about_the_certificate_in_use_is_written_down() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let before = put(&site, 1, END);
    let _lines = look(&site, HOST, 0, &limits(), NOW).unwrap();
    let in_use = put(&site, 2, END + DAY);
    let _lines = look(&site, HOST, 0, &limits(), NOW + 10).unwrap();
    hear(&site, HOST, &before, &limits(), NOW + 20).unwrap();
    assert!(!has_work(&site, NOW + 20), "that one is not in use any more");
    for leaf in [&in_use, &before] {
        hear(&site, HOST, leaf, &limits(), NOW + 20).unwrap();
    }
    let _lines = look(&site, HOST, 0, &limits(), NOW + 30).unwrap();
    assert_eq!((stand(&site, &in_use), stand(&site, &before)), (Some(Stand::Out { since: NOW + 30, from: From::Peer }), Some(Stand::Good)));
}

/// RED when this server says that a certificate is out only as long as it shows it itself: one that was off meanwhile still shows it, and hears of it from nobody.
#[test]
fn a_certificate_that_is_out_is_told_to_the_others_until_it_ends() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let old = put(&site, 1, END);
    let _lines = look(&site, HOST, 0, &limits(), NOW).unwrap();
    assert!(told_out(&site, NOW).is_empty(), "no key is out");
    let _lines = look(&site, HOST, 1, &limits(), NOW).unwrap();
    assert_eq!(told_out(&site, NOW), [old]);
    let new = put(&site, 2, END + DAY);
    let _lines = look(&site, HOST, 1, &limits(), NOW).unwrap();
    assert_eq!((stand(&site, &old), told_out(&site, NOW)), (Some(Stand::ToRevoke { at: NOW + LATER }), vec![old]));
    let _lines = revoke_at(&site, &authority(), NOW + LATER);
    assert_eq!((stand(&site, &old), told_out(&site, NOW + LATER)), (Some(Stand::Over), vec![old]));
    let _lines = look(&site, HOST, 2, &limits(), NOW + DAY).unwrap();
    assert_eq!(told_out(&site, NOW + DAY), [new, old], "a second server went");
    assert_eq!(told_out(&site, END), [new], "the old one has ended");
}

/// RED when a note that was cut off counts as nothing out.
#[test]
fn a_damaged_note_counts_as_a_key_that_is_out() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let leaf = put(&site, 1, END);
    let _lines = look(&site, HOST, 1, &limits(), NOW).unwrap();
    let text = std::fs::read_to_string(file(&site)).unwrap();
    assert_eq!(Note::parse(&text), note_of(&site));
    std::fs::write(file(&site), &text[..text.len() - 3]).unwrap();
    let _lines = look(&site, HOST, 1, &limits(), NOW + 5).unwrap();
    assert_eq!(stand(&site, &leaf), Some(Stand::Out { since: NOW + 5, from: From::List }));
    for stand in [Stand::Good, Stand::Out { since: 1, from: From::List }, Stand::Out { since: 2, from: From::Peer }, Stand::ToRevoke { at: 3 }, Stand::Over] {
        assert_eq!(Stand::parse(&stand.words()), Some(stand));
    }
}

/// `web2` ordered so far. RED when the others order at the same time, or when nobody orders because `web2` is the one that went.
#[test]
fn the_next_server_orders_when_the_first_one_does_not() {
    let dir = TempDir::new("azproxy-cert-out");
    let (_store, site) = server(&dir, "one");
    let member = |name: &str| crate::serverlist::Member { name: name.to_string(), id: "ab".repeat(16), link: crate::fixtures::link(1), addresses: Vec::new(), place: None, port: None };
    let list = |names: &[&str]| ServerList { members: names.iter().map(|name| member(name)).collect(), ..crate::fixtures::no_servers("main") };
    let leaf = put(&site, 1, END);
    let _lines = look(&site, HOST, 0, &limits(), NOW).unwrap();
    let all = list(&["web1", "web2", "web3"]);
    assert_eq!(order_due(&site, HOST, &all, "web2", 1, &leaf), None, "no key is out");
    let _lines = look(&site, HOST, 1, &limits(), NOW).unwrap();
    let first = order_due(&site, HOST, &all, "web1", 1, &leaf).unwrap();
    assert!((NOW + FIRST..NOW + FIRST + APART).contains(&first), "without the name of another one this server orders");
    assert!(order_due(&site, HOST, &all, "web1", 10_000, &leaf).unwrap() < NOW + FIRST + MOST_SPREAD);
    perm::write_file(&site.acme_orderer_file(), b"web2\n", 0o600, true).unwrap();
    let places = |list: &ServerList, names: &[&str]| {
        let mut places: Vec<u64> = names.iter().map(|name| (order_due(&site, HOST, list, name, 1, &leaf).unwrap() - first) / NEXT_SERVER).collect();
        places.sort_unstable();
        places
    };
    assert_eq!(places(&all, &["web1", "web3"]), [1, 2]);
    assert_eq!(places(&list(&["web1", "web3"]), &["web1", "web3"]), [0, 1], "web2 went");
}

/// The server `one` of the network `main`, which has the account of the network, with the authority from which it orders. `two` is the other server.
struct Pair {
    one: Store,
    site: Store,
    two: Store,
    list: ServerList,
    owner: SigningKeys,
    authority: Arc<Ca>,
}

impl Pair {
    fn new(dir: &TempDir) -> Pair {
        let ((one, site), (two, _)) = (server(dir, "one"), server(dir, "two"));
        let (_, owner) = crate::records::generate_control_key(&mut OsRng).unwrap();
        let list = crate::fixtures::in_network("main", 1, &owner, &[("one", &one), ("two", &two)]);
        let account = acme::AccountName::of(&list.id(), DIRECTORY).unwrap();
        acme_site::keep_account(&one, &account, &acme::key_pem(&key(7)), &acme::thumbprint(&key(7))).unwrap();
        use_account(&site, &account).unwrap();
        let (authority, responder) = (authority(), Responder::new(&one));
        let prover: Prover = Arc::new(move |host, token| responder.answer(host, token));
        authority.with(|state| {
            state.http_prover = Some(prover);
            state.valid = (NOW - DAY, NOW + 89 * DAY);
        });
        Pair { one, site, two, list, owner, authority }
    }

    /// One pass of `one` at the time `now`. Gives its log.
    fn pass(&self, now: u64, seed: u8, memory: &mut Memory) -> Vec<String> {
        let handle = Arc::clone(&self.authority);
        let connect = move |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Ok(Box::new(SharedCa(Arc::clone(&handle)))) };
        let mut log = Vec::new();
        Renewer { proxy: &self.one, limits: &limits(), connect: &connect, sleep: &|_| {} }.pass_with(&|| now, &mut SeqRng::counting(seed, 4096), memory, &mut |line| log.push(line.to_string()));
        log
    }

    /// The owner takes `two` out of the network, and `one` hears of it.
    fn take_two_out(&self) {
        let without = List { serial: 2, issued: NOW, origin: self.list.origin, servers: vec![self.list.members[0].server()], removed: vec![Removed { id: crate::fixtures::link_of(&self.two), serial: 2 }], ..List::new(azlin_mesh::NetworkKind::Proxy, "main") };
        let _taken = crate::serverlist::accept(&self.one, Signed::sign(without, &self.owner, &mut OsRng).unwrap().text()).unwrap();
    }
}

/// The state folder cannot be written any more: the new certificate comes into its place, and the note still has the old one as the one that is shown. RED when each
/// pass orders one more because of that: the authority gives five in a week, and then none for a renewal.
#[cfg(unix)]
#[test]
fn a_state_folder_that_cannot_be_written_gives_one_new_certificate_and_not_one_at_each_pass() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-cert-out");
    let (pair, mut memory) = (Pair::new(&dir), Memory::default());
    let orders = || pair.authority.state.lock().unwrap().orders;
    let _issued = pair.pass(NOW, 1, &mut memory);
    let _noted = pair.pass(NOW + 10, 2, &mut memory);
    let old = note_of(&pair.site).unwrap().certificates[0].leaf;
    pair.take_two_out();
    let _noted = pair.pass(NOW + 20, 3, &mut memory);
    assert_eq!((stand(&pair.site, &old), orders()), (Some(Stand::Out { since: NOW + 20, from: From::List }), 1));
    let due_for = |in_use: &[u8; 32]| order_due(&pair.site, HOST, &pair.list, "one", 1, in_use);
    assert!(due_for(&old).is_some() && due_for(&[7; 32]).is_none(), "another certificate is in use than the one that is out");
    let mode = |bits: u32| std::fs::set_permissions(pair.site.state_dir(), std::fs::Permissions::from_mode(bits)).unwrap();
    mode(0o500);
    // root may write everywhere
    if std::fs::write(pair.site.state_dir().join("probe"), "").is_ok() {
        mode(0o700);
        return;
    }
    let due = NOW + 20 + FIRST + APART;
    let mut log = pair.pass(due, 4, &mut memory);
    let after_one = orders();
    log.extend(pair.pass(due + 10, 5, &mut memory));
    let note = stand(&pair.site, &old);
    mode(0o700);
    assert_eq!((after_one, orders()), (2, 2), "one new certificate in two passes: {log:?}");
    assert_eq!(note, Some(Stand::Out { since: NOW + 20, from: From::List }), "the note could not be written: {log:?}");
    // The folder can be written again: the note says what is in use, and nothing is ordered.
    let _noted = pair.pass(due + 20, 6, &mut memory);
    assert_eq!((stand(&pair.site, &old), orders()), (Some(Stand::ToRevoke { at: due + 20 + LATER }), 2));
}

/// The whole way on one server: a certificate, a list without `two`, a new certificate, the old one taken back. RED when any step does not follow from the one before.
#[test]
fn a_list_without_a_server_gives_a_new_certificate_and_ends_the_old_one() {
    let dir = TempDir::new("azproxy-cert-out");
    let pair = Pair::new(&dir);
    let (site, authority) = (&pair.site, &pair.authority);
    let pass = |now: u64, seed: u8| pair.pass(now, seed, &mut Memory::default());
    let _issued = pass(NOW, 1);
    assert_eq!(pass(NOW + 10, 2), Vec::<String>::new());
    let old = note_of(site).unwrap().certificates[0].leaf;
    pair.take_two_out();
    let log = pass(NOW + 20, 3);
    assert!(matches!(log.as_slice(), [line] if line.contains("a new one is ordered")), "{log:?}");
    // The weekly limit of the authority holds for this order too: it is asked once, and again when its time is over.
    authority.with(|state| state.rate_limited = true);
    let due = NOW + 20 + FIRST + APART;
    let log = pass(due, 4);
    assert!(log.iter().any(|line| line.contains("the authority's limit: ")), "{log:?}");
    authority.with(|state| state.rate_limited = false);
    let log = pass(due + APART, 5);
    assert!(!log.iter().any(|line| line.contains("asking ca.test for a certificate")), "before its time: {log:?}");
    let due = due + DAY;
    let log = pass(due, 6);
    assert!(log.iter().any(|line| line.contains("asking ca.test for a certificate: a server that was taken out of the network has the key")), "{log:?}");
    assert_eq!(authority.state.lock().unwrap().orders, 2);
    let _noted = pass(due + 120, 7);
    assert!(is_out(site, &old) && shown_out(site).is_none());
    let log = pass(due + 120 + LATER, 8);
    assert!(matches!(log.as_slice(), [line] if line.contains("has taken the certificate")), "{log:?}");
    assert_eq!((taken_back(authority).len(), authority.state.lock().unwrap().orders), (1, 2));
}
