use azlin_mesh::{
    kept::Offered,
    list::{Removed, Signed, MOST_BYTES, MOST_KNOWN_BYTES},
};
use azul_crypto::{
    rng::OsRng,
    sig::{SigningKeys, VerifyKeys},
};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands::{make_keys, Keys},
    control::{trust, Trusted},
    fixtures::{link, link_of, member_of},
    records::{fingerprint, generate_control_key, public_text},
};

const NOW: u64 = 1_800_000_000;

/// The day when the network `main` of these tests was founded.
const ORIGIN: [u8; 16] = [7; 16];

/// A server that no test runs: its keys are made of the byte.
fn member(name: &str, byte: u8) -> Member {
    Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: link(byte), addresses: vec![format!("203.0.113.{byte}").parse().unwrap()], place: None, port: None }
}

/// A server with its keys that trusts the control key `owner`.
fn server(dir: &TempDir, name: &str, owner: &VerifyKeys) -> Store {
    let store = Store::new(dir.path().join(name));
    make_keys(&store, Keys::Missing, &mut Vec::new()).unwrap();
    assert_eq!(trust(&store, &public_text(owner), false).unwrap(), Trusted::Set);
    store
}

/// A list of `network` with these servers, in the order of their names.
fn list_of(network: &str, serial: u64, members: &[&Member]) -> List {
    List { serial, issued: NOW, origin: ORIGIN, servers: members.iter().map(|member| member.server()).collect(), ..List::new(NetworkKind::Proxy, network) }
}

fn list(serial: u64, members: &[&Member]) -> List {
    list_of("main", serial, members)
}

/// `list` as the list with this serial that took the servers `gone` out.
fn without(list: List, gone: &[&Member]) -> List {
    let mut removed: Vec<Removed> = gone.iter().map(|member| Removed { id: member.link, serial: list.serial }).collect();
    removed.sort_by_key(|removed| removed.id);
    List { removed, ..list }
}

fn sign(list: List, owner: &SigningKeys) -> String {
    Signed::sign(list, owner, &mut OsRng).unwrap().text().to_string()
}

/// The code with which the server refuses `text`.
fn refused(store: &Store, text: &str) -> String {
    accept(store, text).unwrap_err().code
}

/// The serial and the names of the list of `main` that the server holds.
fn holds(store: &Store) -> Option<(u64, Vec<String>)> {
    held(store, "main").unwrap().map(|list| (list.serial, list.members.into_iter().map(|member| member.name).collect()))
}

fn listed(serial: u64, names: &[&str]) -> Option<(u64, Vec<String>)> {
    Some((serial, names.iter().map(ToString::to_string).collect()))
}

fn new(serial: u64, was: Option<u64>) -> Taken {
    Taken::New { network: "main".to_string(), serial, was }
}

fn out(network: &str, serial: u64) -> Taken {
    Taken::Out { network: network.to_string(), serial }
}

/// Fails when an entry loses something on the way through a signed list: an address, the port, the place or its label.
#[test]
fn an_entry_is_written_and_read_the_one_way() {
    let mut fra = member("fra1", 1);
    fra.addresses.push("2001:db8::10".parse().unwrap());
    fra.place = Some(Position::parse("50.11,8.68", Some("Frankfurt am Main")).unwrap());
    let entry = fra.server();
    assert_eq!(entry.note, format!("key {} place 50.11,8.68 label Frankfurt am Main", fra.id));
    assert_eq!(entry.addresses.iter().map(ToString::to_string).collect::<Vec<_>>(), ["203.0.113.1:80", "[2001:db8::10]:80"]);
    let on_port = Member { port: Some(8080), ..member("ham1", 2) };
    assert_eq!(on_port.server().addresses[0].to_string(), "203.0.113.2:8080");
    let nowhere = Member { addresses: Vec::new(), ..member("sfo1", 3) };
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let text = sign(list(4, &[&fra, &on_port, &nowhere]), &secret);
    let read = ServerList::of(judge(None, &text, NetworkKind::Proxy, "main", &public).unwrap().held.list()).unwrap();
    assert_eq!(read, ServerList { network: "main".to_string(), origin: ORIGIN, serial: 4, issued: NOW, members: vec![fra, on_port.clone(), nowhere] });
    assert_eq!((read.member(&on_port.id), read.member("none")), (Some(&on_port), None));
}

/// Two ways to write one entry would be two lists that say the same with other bytes. Fails when a second way is read, or when the sentence does not say what is
/// wrong.
#[test]
fn an_entry_that_is_not_one_of_a_web_server_is_refused_with_the_reason() {
    let good = member("fra1", 1).server();
    let id = "01".repeat(16);
    assert!(Member::of(&good).is_ok());
    let noted = |note: String| Server { note, ..good.clone() };
    let at = |addresses: &[&str]| Server { addresses: addresses.iter().map(|address| address.parse().unwrap()).collect(), ..good.clone() };
    let cases = [
        (noted(String::new()), "its key is missing"),
        (noted(format!("KEY {id}")), "its key is missing"),
        (noted(format!("key {}", &id[2..])), "32 lower case hexadecimal digits"),
        (noted(format!("key {}", id.replace("01", "0A"))), "32 lower case hexadecimal digits"),
        (noted(format!("key {id} label Frankfurt")), "a label and no place"),
        (noted(format!("key {id} place 99,0")), "out of range"),
        (noted(format!("key {id} place 50.110,8.68")), "the one way"),
        (at(&["203.0.113.1:80", "203.0.113.1:80"]), "named twice"),
        (at(&["203.0.113.1:80", "203.0.113.2:8080"]), "the one way"),
        (at(&["203.0.113.1:0"]), "the one way"),
    ];
    for (entry, words) in cases {
        let why = Member::of(&entry).unwrap_err();
        assert!(why.contains("fra1") && why.contains(words), "{words}: {why}");
    }
    // The owner signed it, and still no server takes it: nobody could say which key that server has.
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let text = sign(List { servers: vec![noted(String::new())], ..list(1, &[]) }, &secret);
    let failure = accept(&store, &text).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("list-malformed", exit::REFUSED), "{}", failure.message);
    assert!(!file(&store, "main").exists());
}

/// The fingerprint is the name of a server inside azproxy. Fails when two servers of a list may have the same one: a pause or a share for one would count for both.
#[test]
fn two_servers_with_one_key_are_no_list() {
    let twin = Member { link: link(2), ..member("b", 1) };
    assert_eq!(ServerList::of(&list(1, &[&member("a", 1), &twin])).unwrap_err(), "a and b have the same key");
    assert!(ServerList::of(&list(1, &[&member("a", 1), &member("b", 2)])).is_ok());
}

/// The serial alone says which list is newer. Fails when a server goes back to an older list, when it takes a second list with the number of its own, or when a
/// clock has a say in it.
#[test]
fn a_server_takes_a_higher_serial_keeps_the_same_and_refuses_older_and_twins() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let (a, b) = (member_of("a", &store, "203.0.113.1"), member("b", 2));
    let two = sign(list(2, &[&a]), &secret);
    assert_eq!(accept(&store, &two).unwrap(), new(2, None));
    assert_eq!(accept(&store, &two).unwrap(), Taken::Same { network: "main".to_string(), serial: 2 });
    let before = fs::read_to_string(file(&store, "main")).unwrap();
    assert_eq!(refused(&store, &sign(list(1, &[&a, &b]), &secret)), "list-older");
    assert_eq!(refused(&store, &sign(list(2, &[&a, &b]), &secret)), "list-conflict");
    assert_eq!(fs::read_to_string(file(&store, "main")).unwrap(), before, "what was refused changed the file");
    // The clock of the owner was years ahead when he signed this one, and right again for the next.
    let ahead = List { issued: NOW + 300_000_000, ..list(3, &[&a, &b]) };
    assert_eq!(accept(&store, &sign(ahead, &secret)).unwrap(), new(3, Some(2)));
    assert_eq!(accept(&store, &sign(list(4, &[&a]), &secret)).unwrap(), new(4, Some(3)));
    assert_eq!((holds(&store), joined(&store).unwrap()), (listed(4, &["a"]), Joined::In("main".to_string())));
}

/// Each code is one reason, and none of these lists changes what the server holds. Fails when one of the checks is missing.
#[test]
fn a_list_that_the_owner_did_not_sign_for_this_network_is_refused_with_its_reason() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let a = member_of("a", &store, "203.0.113.1");
    let good = sign(list(9, &[&a]), &secret);
    let cases = |has_one: bool| {
        let mut cases = vec![
            (sign(list(9, &[&a]), &stranger), "list-signature"),
            (good.replacen("serial 9\n", "serial 8\n", 1), "list-signature"),
            (sign(List { kind: NetworkKind::Ci, ..list(9, &[&a]) }, &secret), "list-kind"),
            (good.replacen("\nsig ", &format!("\n{}\nsig ", "x".repeat(MOST_BYTES)), 1), "list-too-large"),
            ("azlin-servers 2\nkind proxy\nnetwork main\n".to_string(), "list-malformed"),
            ("a page\n".to_string(), "list-malformed"),
            (String::new(), "list-malformed"),
        ];
        if has_one {
            cases.push((sign(List { origin: [8; 16], ..list(9, &[&a]) }, &secret), "list-founded-again"));
        }
        cases
    };
    for (text, code) in cases(false) {
        assert_eq!(refused(&store, &text), code);
        assert!(!file(&store, "main").exists(), "{code}: the server had no list, and has one now");
    }
    let _taken = accept(&store, &sign(list(1, &[&a]), &secret)).unwrap();
    for (text, code) in cases(true) {
        assert_eq!((refused(&store, &text), holds(&store)), (code.to_string(), listed(1, &["a"])));
    }
    // The text that the changed one was made from is a good one.
    assert_eq!(accept(&store, &good).unwrap(), new(9, Some(1)));
}

/// Fails when a server that has no owner yet takes the word of anybody.
#[test]
fn a_server_that_trusts_no_owner_takes_no_list() {
    let dir = TempDir::new("azproxy-list");
    let (_, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = Store::new(dir.path().join("lone"));
    make_keys(&store, Keys::Missing, &mut Vec::new()).unwrap();
    let text = sign(list(1, &[&member_of("a", &store, "203.0.113.1")]), &secret);
    assert_eq!(refused(&store, &text), "no-owner-control-key");
    assert_eq!((joined(&store).unwrap(), mine(&store).unwrap()), (Joined::NoNetwork, None));
}

/// Nobody can read which number the damaged file had. So another server may not replace it (its list may be one from before a removal), and the owner may. Fails
/// when a damaged file counts as no list, or when anybody but the owner writes over it.
#[test]
fn a_damaged_list_gives_way_to_the_next_one_of_the_owner_and_to_no_other() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let (a, b) = (member_of("a", &store, "203.0.113.1"), member("b", 2));
    let path = file(&store, "main");
    perm::make_private_dir(&super::dir(&store)).unwrap();
    fs::write(&path, "torn\n").unwrap();
    let says_damaged = |what: &str| {
        let answers = [held(&store, "main").unwrap_err(), mine(&store).unwrap_err(), has_to_be_in(&store, "main", &ORIGIN, "other").unwrap_err()];
        for failure in answers {
            assert_eq!((failure.code.as_str(), failure.exit), ("list-damaged", 78), "{what}: {}", failure.message);
        }
    };
    says_damaged("no list");
    let one = sign(list(1, &[&a, &b]), &secret);
    assert_eq!(refused(&store, &sign(list(9, &[&a, &b]), &stranger)), "list-signature");
    let offered = kept(&store, "main").unwrap().offer_from_server(&one);
    assert!(matches!(offered, Ok(Offered { stored: Stored::Not(_), .. })), "{offered:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "torn\n");
    let in_place = Taken::InPlaceOfDamaged { network: "main".to_string(), serial: 1 };
    assert_eq!(accept(&store, &one).unwrap(), in_place);
    assert_eq!(fs::read_to_string(super::dir(&store).join("main.txt.damaged")).unwrap(), "torn\n");
    assert_eq!((holds(&store), joined(&store).unwrap()), (listed(1, &["a", "b"]), Joined::In("main".to_string())), "the file beside it is no second network");
    assert_eq!(accept(&store, &one).unwrap(), Taken::Same { network: "main".to_string(), serial: 1 });
    // One byte of a list that the server took is another one.
    fs::write(&path, one.replacen(&format!("issued {NOW}"), &format!("issued {}", NOW + 1), 1)).unwrap();
    says_damaged("a changed byte");
    assert_eq!(accept(&store, &one).unwrap(), in_place);
    // A file without an end is not read to its end.
    fs::write(&path, one.clone() + &"\n".repeat(MOST_KNOWN_BYTES)).unwrap();
    says_damaged("too long");
    assert_eq!(accept(&store, &one).unwrap(), in_place);
    assert_eq!(holds(&store), listed(1, &["a", "b"]));
}

/// A server is in one network. Fails when a list of `side` puts a server of `main` into both, or when one of `side` that does not name it takes it out of `main`.
#[test]
fn the_list_of_another_network_neither_moves_a_server_nor_takes_it_out() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let a = member_of("a", &store, "203.0.113.1");
    let _taken = accept(&store, &sign(list(1, &[&a]), &secret)).unwrap();
    let failure = accept(&store, &sign(list_of("side", 9, &[&a]), &secret)).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("other-network", exit::REFUSED));
    assert!(failure.message.contains("in the network main") && failure.message.contains("azproxy network move SERVER side"), "{}", failure.message);
    assert_eq!(accept(&store, &sign(list_of("side", 9, &[&member("b", 2)]), &secret)).unwrap(), out("side", 9));
    assert!(!file(&store, "side").exists());
    assert_eq!(mine(&store).unwrap().map(|list| (list.network, list.serial)), Some(("main".to_string(), 1)));
}

/// Fails when a server goes on in a network whose list does not name it any more, or when it cannot come back.
#[test]
fn a_list_that_does_not_name_the_server_takes_it_out_and_a_later_one_puts_it_in_again() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let (a, b) = (member_of("a", &store, "203.0.113.1"), member("b", 2));
    assert_eq!(accept(&store, &sign(list(1, &[&b]), &secret)).unwrap(), out("main", 1), "it never was in it");
    assert!(!file(&store, "main").exists());
    let _taken = accept(&store, &sign(list(2, &[&a, &b]), &secret)).unwrap();
    let taken = accept(&store, &sign(without(list(3, &[&b]), &[&a]), &secret)).unwrap();
    assert_eq!(taken, out("main", 3));
    assert!(taken.line().contains(NOT_NAMED), "the owner's computer looks for these words: {}", taken.line());
    assert_eq!((joined(&store).unwrap(), holds(&store)), (Joined::NoNetwork, None));
    // The owner puts it in again, and it has a new key for its links.
    make_keys(&store, Keys::NewLink, &mut Vec::new()).unwrap();
    let again = member_of("a", &store, "203.0.113.1");
    assert_ne!(again.link, a.link);
    assert_eq!(accept(&store, &sign(without(list(4, &[&again, &b]), &[&a]), &secret)).unwrap(), new(4, None));
    assert_eq!(holds(&store), listed(4, &["a", "b"]));
}

/// Two computers of the owner signed at the same time, and the list with the lower number takes a server out. Fails when that removal is lost because the other list
/// has the higher number.
#[test]
fn a_removal_in_an_older_list_counts_as_well() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (store, other) = (server(&dir, "a", &public), server(&dir, "c", &public));
    let (a, b, c) = (member_of("a", &store, "203.0.113.1"), member("b", 2), member_of("c", &other, "203.0.113.3"));
    let three = sign(list(3, &[&a, &b, &c]), &secret);
    for store in [&store, &other] {
        let _taken = accept(store, &three).unwrap();
    }
    let older = sign(without(list(2, &[&a, &b]), &[&c]), &secret);
    assert_eq!(accept(&store, &older).unwrap(), new(3, Some(3)));
    assert_eq!(holds(&store), listed(3, &["a", "b"]), "the number stays, and c is out");
    assert_eq!(accept(&other, &older).unwrap(), out("main", 3), "c itself is out as well");
    assert_eq!(joined(&other).unwrap(), Joined::NoNetwork);
}

/// A removal is for ever. Fails when the removed server comes back with a list from before, or with a later one that forgot the removal.
#[test]
fn a_removed_server_stays_out_whatever_it_brings() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let (a, b, c) = (member_of("a", &store, "203.0.113.1"), member("b", 2), member("c", 3));
    let one = sign(list(1, &[&a, &b]), &secret);
    let _taken = accept(&store, &one).unwrap();
    let _taken = accept(&store, &sign(without(list(2, &[&a]), &[&b]), &secret)).unwrap();
    assert_eq!(refused(&store, &one), "list-older");
    assert!(matches!(kept(&store, "main").unwrap().offer_from_server(&one), Err(Refused::Older { serial: 1, held: 2 })));
    assert_eq!(holds(&store), listed(2, &["a"]));
    // Signed from a copy of before the removal: c is put in, and b is not back.
    assert_eq!(accept(&store, &sign(list(3, &[&a, &b, &c]), &secret)).unwrap(), new(3, Some(2)));
    assert_eq!(holds(&store), listed(3, &["a", "c"]));
    assert!(kept(&store, "main").unwrap().read().unwrap().unwrap().list().is_removed(&b.link));
}

/// The list names the server by a key for its links that it does not have any more. Fails when the server takes that for "I am out" and lets its network go, or when
/// it takes the list and nobody lets it in.
#[test]
fn a_list_with_another_key_for_this_server_is_refused_and_does_not_take_it_out() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let old = member_of("a", &store, "203.0.113.1");
    let two = sign(list(2, &[&old, &member("b", 2)]), &secret);
    let _taken = accept(&store, &sign(list(1, &[&old]), &secret)).unwrap();
    make_keys(&store, Keys::NewLink, &mut Vec::new()).unwrap();
    let failure = accept(&store, &two).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("list-other-key", exit::REFUSED));
    assert!(failure.message.contains("azproxy network move SERVER main"), "{}", failure.message);
    assert_eq!(holds(&store), listed(1, &["a"]), "it is still in the network");
    let now = member_of("a", &store, "203.0.113.1");
    assert_eq!((now.id == old.id, now.link == old.link), (true, false));
    assert_eq!(accept(&store, &sign(list(2, &[&now]), &secret)).unwrap(), new(2, Some(1)));
}

/// Fails when a folder with the lists of two networks means one of them, or none. Other files in the folder are no networks.
#[test]
fn the_lists_of_two_networks_on_one_server_are_a_failure_and_not_a_choice() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let a = member_of("a", &store, "203.0.113.1");
    let _taken = accept(&store, &sign(list(1, &[&a]), &secret)).unwrap();
    for name in ["main.txt.damaged", "side.txt~", "side", "a b.txt"] {
        fs::write(super::dir(&store).join(name), "x").unwrap();
    }
    assert_eq!(joined(&store).unwrap(), Joined::In("main".to_string()));
    fs::write(file(&store, "side"), sign(list_of("side", 1, &[&a]), &secret)).unwrap();
    let next = sign(list(2, &[&a]), &secret);
    for failure in [joined(&store).unwrap_err(), mine(&store).unwrap_err(), accept(&store, &next).unwrap_err()] {
        assert_eq!((failure.code.as_str(), failure.exit), ("two-networks", 78));
        assert!(failure.message.contains("main, side"), "{}", failure.message);
    }
    fs::remove_file(file(&store, "side")).unwrap();
    assert_eq!(accept(&store, &next).unwrap(), new(2, Some(1)));
}

/// The check before a pause, a share or a right for one network. Fails when a server that is out, or in another network, takes such a word.
#[test]
fn a_word_for_a_network_counts_only_on_a_server_that_the_list_names() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let (a, b) = (member_of("a", &store, "203.0.113.1"), member("b", 2));
    let code = |network: &str| has_to_be_in(&store, network, &ORIGIN, "pause-elsewhere").map_err(|failure| (failure.code, failure.exit));
    let refusal = Err(("pause-elsewhere".to_string(), exit::REFUSED));
    assert_eq!(code("main"), refusal, "without a list");
    let _taken = accept(&store, &sign(list(1, &[&a, &b]), &secret)).unwrap();
    assert_eq!((code("main"), code("side")), (Ok(()), refusal.clone()));
    // Another server brought this one: the file is there, and this server is not in it.
    fs::write(file(&store, "main"), sign(without(list(2, &[&b]), &[&a]), &secret)).unwrap();
    assert_eq!(code("main"), refusal);
}

/// A server hears from another one that it is out: its file has the newest list, and no command of the owner takes it away. Fails when it stays, and when it leaves
/// although the list names it by one of its two keys.
#[test]
fn a_server_leaves_when_the_list_in_its_file_names_it_by_no_key() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let (a, b, path) = (member_of("a", &store, "203.0.113.1"), member("b", 2), file(&store, "main"));
    let own = link_of(&store);
    assert_eq!(leave_when_out(&store, "main").unwrap(), Stays::Out, "without a list");
    perm::make_private_dir(&super::dir(&store)).unwrap();
    let other_link = Member { link: link(9), ..a.clone() };
    let other_key = Member { id: fingerprint(&[9; 32]), ..a.clone() };
    for (what, member) in [("both keys", &a), ("the key for its records", &other_link), ("the key for its links", &other_key)] {
        let text = sign(list(2, &[member, &b]), &secret);
        fs::write(&path, &text).unwrap();
        assert_eq!(leave_when_out(&store, "main").unwrap(), Stays::WithKey(own), "{what}");
        assert_eq!(fs::read_to_string(&path).unwrap(), text, "{what}");
    }
    // One that cannot be read says neither the one nor the other.
    fs::write(&path, "torn").unwrap();
    assert_eq!(leave_when_out(&store, "main").unwrap_err().code, "list-damaged");
    assert_eq!(fs::read_to_string(&path).unwrap(), "torn");
    fs::write(&path, sign(without(list(3, &[&b]), &[&a]), &secret)).unwrap();
    assert_eq!(leave_when_out(&store, "main").unwrap(), Stays::Out);
    assert_eq!((path.exists(), joined(&store).unwrap()), (false, Joined::NoNetwork));
}

/// The side of the owner's computer, with servers that take and refuse a list as real ones do.
#[cfg(feature = "install")]
mod on_the_computer_of_the_owner {
    use azlin_sdt::network::Network;

    use super::*;
    use crate::{
        home::ProxyRecord,
        mesh::Resolve,
        scripted::Servers,
    };

    /// The logins of these servers name addresses, so nothing is looked up.
    fn numbers(_: &str) -> Vec<IpAddr> {
        panic!("the logins name addresses")
    }

    fn network(members: &[&str]) -> Network {
        Network { name: "main".to_string(), epoch: 0, members: members.iter().map(ToString::to_string).collect() }
    }

    /// What [`catch_up`] says when every server was asked and none knew anything new.
    fn asked() -> CaughtUp {
        CaughtUp { found: Found::NothingNewer, silent: Vec::new(), newest: Newest::One, regained: Vec::new(), leaves: Vec::new(), bare: Vec::new(), fresh: Vec::new(), turn: Turn::default() }
    }

    /// Fails when `install` leaves a list that says something else than what is so, when it signs one that says the same, or when it signs without knowing who is in
    /// the network.
    #[test]
    fn the_list_is_signed_anew_when_a_server_is_not_as_it_says_and_when_nobody_has_it() {
        let (servers, home) = Servers::new(&["one", "three", "two"]);
        let mut network = network(&["one", "two"]);
        home.save_network(&network).unwrap();
        let again = || {
            let done = renew(&servers, &home, "main", "two", numbers, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new());
            (done, servers.given())
        };
        let (key, away) = (home.control_key_file(), home.dir().join("away"));
        fs::rename(&key, &away).unwrap();
        let (done, given) = again();
        assert!(matches!(done, Renewed::Same) && given.is_empty(), "this computer cannot sign: {done:?}");
        fs::rename(&away, &key).unwrap();
        // The second one does not answer, so the next look gives the list again.
        servers.silence("two", true);
        let Renewed::Signed(published) = again().0 else { panic!("a network that has no list yet") };
        assert_eq!((published.list.serial, published.given, published.failed.len(), published.caught.silent.len()), (1, vec!["one".to_string()], 1, 1));
        servers.silence("two", false);
        assert!(matches!(again().0, Renewed::Signed(published) if published.failed.is_empty() && published.list.serial == 1), "the same list again: nothing in it changed");
        let (done, given) = again();
        assert!(matches!(done, Renewed::Same) && given.is_empty(), "{done:?}");
        // One that says the key of another server gets no list signed, and the owner can still take it out.
        let path = home.dir().join("lists/main.txt");
        let signed = fs::read_to_string(&path).unwrap();
        let is_now = |record: ProxyRecord| home.save_record(&record).unwrap();
        is_now(ProxyRecord { link: servers.record("one").link, ..servers.record("two") });
        let (done, given) = again();
        assert!(matches!(&done, Renewed::NotSigned(failure) if failure.code == "twin-key" && failure.message.contains("one and two")) && given.is_empty(), "{done:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), signed);
        let mut alone = network.clone();
        alone.remove("two").unwrap();
        assert_eq!(build(&home, &alone, &asked(), &["two"], numbers).unwrap().len(), 1);
        assert_eq!(build(&home, &alone, &asked(), &[], numbers).unwrap().len(), 2, "only the command that takes a server out takes it out");
        // A server that was set up anew has another key, and one that moved another address or port.
        let member = |done: Renewed, serial: u64| match done {
            Renewed::Signed(published) => {
                assert_eq!(published.list.serial, serial);
                published.list.members.into_iter().find(|member| member.name == "two").unwrap()
            }
            done => panic!("{done:?}"),
        };
        is_now(ProxyRecord { link: link(3), ..servers.record("two") });
        assert_eq!(member(again().0, 2).link, link(3));
        is_now(ProxyRecord { link: link(3), bridge_public: vec![9; 32], ..servers.record("two") });
        assert_eq!(member(again().0, 3).id, fingerprint(&[9; 32]));
        // The right keys again. The list named the key for the links as removed meanwhile, so the server gets a new one.
        let old = servers.record("two").link;
        is_now(ProxyRecord { peer_port: Some(8080), ..servers.record("two") });
        let two = member(again().0, 4);
        assert_eq!((two.port, two.link == servers.record("two").link, two.link == old), (Some(8080), true, false));
        // Where it does not answer it is not: this computer may have an address from before, and the list stands.
        is_now(ProxyRecord { login: "deploy@192.0.2.77".to_string(), ..servers.record("two") });
        assert_eq!(member(again().0, 4).addresses, ["192.0.2.12".parse::<IpAddr>().unwrap()]);
        servers.moves("two", "192.0.2.77", &home);
        assert_eq!(member(again().0, 5).addresses, ["192.0.2.77".parse::<IpAddr>().unwrap()]);
        assert!(matches!(again().0, Renewed::Same));
        // One that joined here and that no list names yet.
        network.add("three").unwrap();
        home.save_network(&network).unwrap();
        assert!(matches!(again().0, Renewed::Signed(published) if published.list.members.len() == 3 && published.list.serial == 6 && published.failed.is_empty()));
        assert!(matches!(again().0, Renewed::Same));
        // A file here that is no list, or longer than one: the servers have the list.
        let signed = fs::read_to_string(&path).unwrap();
        for torn in ["torn".to_string(), "x".repeat(MOST_KNOWN_BYTES + 1)] {
            fs::write(&path, &torn).unwrap();
            assert!(matches!(saved(&home, "main").unwrap(), Saved::Damaged(_)));
            let (done, given) = again();
            assert!(matches!(done, Renewed::Same) && given.is_empty(), "{done:?}");
            assert_eq!(fs::read_to_string(&path).unwrap(), signed);
            assert!(torn.starts_with(&fs::read_to_string(home.dir().join("lists/main.txt.damaged")).unwrap()));
        }
        // A server that has lost its list is alone until it has one.
        servers.loses_its_list("three");
        assert!(matches!(again().0, Renewed::Signed(published) if published.list.serial == 6 && published.given.len() == 3));
        assert_eq!(servers.held("three"), servers.held("one"));
        // When no server answers either, nobody knows who is in the network, and nothing is signed.
        fs::write(&path, "torn").unwrap();
        let silence = |is_silent: bool| ["one", "three", "two"].iter().for_each(|name| servers.silence(name, is_silent));
        silence(true);
        let (done, given) = again();
        assert!(matches!(&done, Renewed::NotSigned(failure) if failure.code == "nobody-says" && failure.message.contains("is damaged") && failure.message.contains("(one, three)")) && given.is_empty(), "{done:?}");
        // The word of the server that the command is about is none about the others.
        servers.silence("two", false);
        servers.loses_its_list("two");
        assert!(matches!(again().0, Renewed::NotSigned(failure) if failure.code == "nobody-says"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "torn");
        silence(false);
        assert!(matches!(again().0, Renewed::Signed(published) if published.list.serial == 6 && published.failed.is_empty()));
        assert_eq!(servers.held("two"), servers.held("one"));
    }

    /// The control key is lost, and the servers trust the new one. Fails when the lists of the old key stay in the way, here or on a server.
    #[test]
    fn a_new_control_key_founds_the_network_again() {
        /// Another address at each question.
        fn turns(_: &str) -> Vec<IpAddr> {
            static ASKED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
            vec![IpAddr::from([192, 0, 2, 100 + ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst)])]
        }
        let (servers, home) = Servers::new(&["one", "two"]);
        servers.found(&home, "main", &["one", "two"]);
        let at = |resolve: Resolve| match renew(&servers, &home, "main", "two", resolve, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new()) {
            Renewed::Signed(done) => (done.list.serial, done.given.len(), done.failed.len()),
            done => panic!("{done:?}"),
        };
        fs::rename(home.control_key_file(), home.dir().join("lost")).unwrap();
        home.control_keys(true).unwrap();
        for name in ["one", "two"] {
            servers.trusts(name, &home);
        }
        assert_eq!(at(numbers), (1, 2, 0));
        assert_eq!((servers.held("one"), servers.held("two")), (listed(1, &["one", "two"]), listed(1, &["one", "two"])));
        // A name with many addresses: each look-up may say others, and the servers have the list all the same.
        servers.moves("two", "two.example.org", &home);
        assert_eq!(at(turns), (2, 2, 0));
    }

    /// This computer has lost its list, `one` holds a damaged one, and `two` is off. Fails when the damaged file counts as the word that nobody is in the network:
    /// it would be founded anew, and `two` would never take a list again.
    #[test]
    fn a_damaged_list_on_a_server_is_no_answer_about_who_is_in_the_network() {
        let (servers, home) = Servers::new(&["one", "two"]);
        servers.found(&home, "main", &["one", "two"]);
        let path = home.dir().join("lists/main.txt");
        fs::remove_file(&path).unwrap();
        servers.loses_its_list("one");
        servers.silence("two", true);
        let mut err = Vec::new();
        let done = renew(&servers, &home, "main", "two", numbers, NOW, &mut OsRng, &mut Vec::new(), &mut err);
        assert!(matches!(&done, Renewed::NotSigned(failure) if failure.code == "nobody-says"), "{done:?}");
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("the server list of main on one is damaged"), "{err}");
        assert!(!path.exists() && servers.given().is_empty());
        // When two is back, the network goes on from its list, and one gets that.
        servers.silence("two", false);
        let done = renew(&servers, &home, "main", "one", numbers, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new());
        assert!(matches!(&done, Renewed::Signed(published) if published.list.serial == 1 && published.failed.is_empty()), "{done:?}");
        assert_eq!(servers.held("one"), listed(1, &["one", "two"]));
    }

    /// Settings and deploy keys name the network of each server. RED when a server gets a text for the network that it was in before, or for none although it is in one:
    /// it refuses the text then, and the person cannot change who may see his site.
    #[test]
    fn a_text_for_servers_names_the_network_that_each_one_is_in() {
        let (servers, home) = Servers::new(&["alone", "one"]);
        servers.found(&home, "main", &["one"]);
        let origin = saved(&home, "main").unwrap().list().unwrap().origin;
        let id = |name: &str| fingerprint(&servers.record(name).bridge_public);
        let elsewhere = ForServer::in_network("9".repeat(32), [9; 16]);
        let of = |ids: &[String], before: &[ForServer]| for_servers(&home, ids, before).unwrap();
        assert_eq!(of(&[id("one"), id("alone")], &[]), [ForServer::in_network(id("one"), origin), ForServer::alone(id("alone"))]);
        // One that only another computer knows keeps what the text before said; one that is known here does not.
        let before = [elsewhere.clone(), ForServer::in_network(id("alone"), [9; 16])];
        assert_eq!(of(&[elsewhere.id.clone(), id("alone")], &before), [elsewhere, ForServer::alone(id("alone"))]);
        fs::write(home.dir().join("lists/main.txt"), "torn").unwrap();
        assert_eq!(for_servers(&home, &[id("alone")], &[]).unwrap_err().code, "list-damaged", "it could name the server");
    }

    /// `one` came into the network with uploads of the shop. RED when a first version begins without them while `one` is off, or when a network of the same name that is
    /// founded later still waits for them.
    #[test]
    fn a_server_that_came_with_files_of_a_site_is_known_until_it_says_something_else() {
        let (servers, home) = Servers::new(&["one", "two"]);
        servers.found(&home, "main", &["one", "two"]);
        let hosts = |hosts: &[&str]| hosts.iter().map(ToString::to_string).collect::<Vec<_>>();
        note_came(&home, "main", "one", &hosts(&["shop.test", "blog.test"])).unwrap();
        note_came(&home, "main", "two", &hosts(&["shop.test"])).unwrap();
        assert_eq!((came_with(&home, "main", "shop.test").unwrap(), came_with(&home, "main", "blog.test").unwrap()), (hosts(&["one", "two"]), hosts(&["one"])));
        note_came(&home, "main", "one", &hosts(&["blog.test"])).unwrap();
        assert_eq!(came_with(&home, "main", "shop.test").unwrap(), ["two"]);
        let known = saved(&home, "main").unwrap().list().unwrap();
        crate::fixtures::keep_list(&home, &ServerList { origin: [9; 16], serial: 1, ..known }, &home.control_keys(false).unwrap().keys);
        assert_eq!(came_with(&home, "main", "shop.test").unwrap(), Vec::<String>::new());
    }

    /// Somebody wrote on `one` a list of his own over the list of the owner. RED when the owner hears nothing of it.
    #[test]
    fn a_list_on_a_server_that_another_key_signed_is_named() {
        let (servers, home) = Servers::new(&["one", "two"]);
        servers.found(&home, "main", &["one", "two"]);
        let list = mine(servers.store("one")).unwrap().unwrap();
        let stranger = generate_control_key(&mut OsRng).unwrap().1;
        fs::write(file(servers.store("one"), "main"), crate::fixtures::signed_list(&list, &stranger)).unwrap();
        let mut err = Vec::new();
        let _done = renew(&servers, &home, "main", "two", numbers, NOW, &mut OsRng, &mut Vec::new(), &mut err);
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("the server list of main on one was changed, or it is signed by another key than yours") && !err.contains("main on two"), "{err}");
    }

    /// Two computers founded a network with one name, each with a server of its own. Fails when the list of the one replaces the list of the other: the servers of
    /// that one would be out without a word.
    #[test]
    fn two_networks_with_one_name_are_not_made_one() {
        let (servers, first) = Servers::new(&["one", "two"]);
        servers.found(&first, "main", &["one"]);
        let second = servers.computer("second", &first, &["two"]);
        servers.found(&second, "main", &["two"]);
        match renew(&servers, &first, "main", "two", numbers, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new()) {
            Renewed::NotSigned(failure) => {
                assert_eq!((failure.code.as_str(), failure.exit), ("list-founded-again", exit::REFUSED));
                assert!(failure.message.contains("two is in another network with the name main"), "{}", failure.message);
            }
            done => panic!("{done:?}"),
        }
        assert_eq!((servers.held("one"), servers.held("two"), servers.given()), (listed(1, &["one"]), listed(1, &["two"]), Vec::new()));
        assert_eq!(first.network("main").unwrap().members, ["one"]);
    }

    /// Fails when `install --network main` puts a server of `shop` into two networks.
    #[test]
    fn a_server_of_another_network_is_not_put_into_this_one() {
        let (servers, home) = Servers::new(&["one", "two"]);
        servers.found(&home, "shop", &["one"]);
        servers.found(&home, "main", &["two"]);
        match renew(&servers, &home, "main", "one", numbers, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new()) {
            Renewed::NotSigned(failure) => {
                assert_eq!((failure.code.as_str(), failure.exit), ("other-network", exit::REFUSED));
                assert!(failure.message.contains("one is in the network shop") && failure.message.contains("azproxy network move one main"), "{}", failure.message);
            }
            done => panic!("{done:?}"),
        }
        assert_eq!((servers.joined("one"), servers.held("two"), servers.given()), (Joined::In("shop".to_string()), listed(1, &["two"]), Vec::new()));
    }

    /// Fails when a server that was taken out is not told, so that it goes on as a member, or when the last one goes on as a network of its own.
    #[test]
    fn a_server_that_leaves_is_told_and_the_last_ones_get_the_empty_list() {
        let (servers, home) = Servers::new(&["one", "three", "two"]);
        let mut network = network(&["one", "three", "two"]);
        let change = |network: &Network, servers_left: &[&str], hear: Hears| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let left = Leavers { servers: servers_left, hear };
            let done = publish_change(&servers, &home, network, asked(), left, numbers, NOW, &mut OsRng, &mut out, &mut err).unwrap();
            (done, servers.given(), String::from_utf8(out).unwrap())
        };
        // Nothing was ever signed: the last server of a network leaves without a list.
        let (none, given, _) = change(&Network::new("other").unwrap(), &["one"], Hears::TheList);
        assert!(none.is_none() && given.is_empty());
        assert_eq!(change(&network, &[], Hears::Nothing).0.unwrap().list.serial, 1);
        network.remove("two").unwrap();
        let (done, given, out) = change(&network, &["two"], Hears::TheList);
        assert_eq!((done.unwrap().given, given), (vec!["one".to_string(), "three".to_string()], vec!["one".to_string(), "three".to_string(), "two".to_string()]));
        assert_eq!((servers.held("one"), servers.held("two"), servers.joined("two")), (listed(2, &["one", "three"]), None, Joined::NoNetwork));
        assert!(out.contains("two knows that it is out"), "{out}");
        // One that said itself that it is not in the network has nothing to hear.
        network.remove("three").unwrap();
        let (done, given, out) = change(&network, &["three"], Hears::Nothing);
        assert_eq!((done.unwrap().list.serial, given), (3, vec!["one".to_string()]));
        assert!(!out.contains("three"), "{out}");
        // The last one goes: its list names nobody, so it does not go on as a network by itself. This one cannot be reached.
        network.remove("one").unwrap();
        servers.silence("one", true);
        let (done, _, out) = change(&network, &["one"], Hears::TheList);
        let list = done.unwrap().list;
        assert!(list.members.is_empty() && list.serial == 4);
        assert!(out.contains("one was not told that it is out"), "{out}");
        assert!(change(&network, &[], Hears::Nothing).0.is_none());
    }

    /// The list names every server that was ever taken out, and there is room for 512. Fails when the owner hears of it only when nobody can be taken out any more.
    #[test]
    fn the_owner_hears_in_time_that_few_servers_can_still_be_taken_out() {
        for (removed, words) in [(411, None), (412, Some("; 99 more servers can be taken out of this network, then make a new one"))] {
            let (servers, home) = Servers::new(&["one", "two"]);
            let keys = home.control_keys(false).unwrap().keys;
            let members = [member_of("one", servers.store("one"), "192.0.2.10"), member_of("two", servers.store("two"), "192.0.2.11")];
            let gone = (1..=removed).map(|number| Removed { id: LinkId::parse(&format!("{number:096x}")).unwrap(), serial: 1 }).collect();
            let list = List { removed: gone, ..list(2, &[&members[0], &members[1]]) };
            perm::make_private_dir(&home.dir().join("lists")).unwrap();
            fs::write(home.dir().join("lists/owner.pub"), public_text(&keys.verify_keys())).unwrap();
            fs::write(home.dir().join("lists/main.txt"), sign(list, &keys)).unwrap();
            let done = publish_change(&servers, &home, &network(&["one"]), asked(), Leavers { servers: &["two"], hear: Hears::Nothing }, numbers, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new()).unwrap().unwrap();
            assert_eq!((done.list.serial, done.removals_left), (3, 511 - removed));
            assert_eq!(done.line().contains("can be taken out"), words.is_some(), "{}", done.line());
            assert!(words.is_none_or(|words| done.line().contains(words)), "{}", done.line());
        }
    }
}

/// A server with its real folders, in no network yet.
fn with_folders(dir: &TempDir, owner: &VerifyKeys) -> Store {
    let base = rooms::Base::new(dir.path().join("state"));
    let store = base.begin(&mut OsRng).unwrap().store().clone();
    make_keys(&store, Keys::Missing, &mut Vec::new()).unwrap();
    assert_eq!(trust(&store, &public_text(owner), false).unwrap(), Trusted::Set);
    store
}

fn now(store: &Store) -> Store {
    rooms::again(store).unwrap()
}

#[test]
fn a_server_goes_in_and_out_by_its_lists_and_works_in_a_new_folder_each_time() {
    let dir = TempDir::new("azproxy-list");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = with_folders(&dir, &public);
    let own = member_of("a", &store, "203.0.113.1");
    let other = member("b", 9);
    let _in = accept(&store, &sign(list(1, &[&own, &other]), &owner)).unwrap();
    let first = now(&store);
    assert_eq!(joined(&first).unwrap(), Joined::In("main".to_string()));
    assert_eq!(accept(&store, &sign(without(list(2, &[&other]), &[&own]), &owner)).unwrap(), out("main", 2));
    assert_eq!(joined(&now(&store)).unwrap(), Joined::NoNetwork);
    // Somebody kept the first list. It does not bring the server back, and a later one does.
    let taken = accept(&store, &sign(list(1, &[&own, &other]), &owner));
    assert!(!matches!(taken, Ok(Taken::New { .. })), "{taken:?}");
    assert_eq!(joined(&now(&store)).unwrap(), Joined::NoNetwork);
    // The list names the key of its links as removed for ever, so it comes back with a new one, as with `azproxy network add`.
    let removed = own;
    now(&store).new_link_key().unwrap();
    let own = member_of("a", &now(&store), "203.0.113.1");
    let _in = accept(&store, &sign(List { removed: vec![Removed { id: removed.link, serial: 2 }], ..list(3, &[&own, &other]) }, &owner)).unwrap();
    assert_eq!(mine(&now(&store)).unwrap().unwrap().serial, 3);
    let rooms: std::collections::BTreeSet<_> = [&store, &first, &now(&store)].into_iter().map(|store| store.room_root().to_path_buf()).collect();
    assert_eq!(rooms.len(), 3);
    assert_eq!((entered_with(&first).unwrap(), entered_with(&store).unwrap(), entered_with(&now(&store)).unwrap()), (1, 0, 3));
    fs::write(now(&store).room_root().join(ENTERED), "three").unwrap();
    assert_eq!(entered_with(&now(&store)).unwrap_err().code, "entered-unread");
}

/// A person signed an order for the server, and somebody held it back until the server was in another network. RED when the order is followed there.
#[test]
fn an_order_for_a_server_in_one_network_does_nothing_in_another() {
    use crate::{control::apply, records::{bundle_text, sign as sign_record, Body, Record}};
    let dir = TempDir::new("azproxy-list");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = with_folders(&dir, &public);
    let alone = here(&store).unwrap();
    assert_eq!(alone.network, None);
    let own = member_of("a", &store, "203.0.113.1");
    let _in = accept(&store, &sign(list(1, &[&own]), &owner)).unwrap();
    let now = now(&store);
    let inside = here(&now).unwrap();
    assert_eq!((inside.id.clone(), inside.network), (alone.id.clone(), Some(mine(&now).unwrap().unwrap().origin)));
    let elsewhere = ForServer::in_network(alone.id.clone(), [0x77; 16]);
    for (seq, server, code) in [(1, alone, Some("record-network")), (2, elsewhere, Some("record-network")), (3, ForServer { id: "0".repeat(32), ..inside.clone() }, Some("record-proxy")), (4, inside, None)] {
        let record = Record { proxy: server, seq, issued: NOW, until: None, body: Body::Proxy { limits: vec![("sites".to_string(), 4)] } };
        assert_eq!(Record::from_line(&record.to_line()).unwrap(), record);
        let report = apply(&now, &bundle_text(&[sign_record(&owner, &record, NOW, &mut OsRng).unwrap()]), NOW).unwrap();
        match code {
            Some(code) => assert!(report.applied == 0 && report.lines[0].contains(code), "{:?}", report.lines),
            None => assert_eq!(report.applied, 1, "{:?}", report.lines),
        }
    }
}

#[test]
fn a_folder_of_a_network_without_its_list_is_no_server_without_a_network() {
    let dir = TempDir::new("azproxy-list");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = with_folders(&dir, &public);
    let own = member_of("a", &store, "203.0.113.1");
    let _in = accept(&store, &sign(list(1, &[&own]), &owner)).unwrap();
    let room = now(&store);
    for path in [file(&room, "main"), self::dir(&room)] {
        if path.is_dir() { fs::remove_dir_all(&path).unwrap() } else { fs::remove_file(&path).unwrap() }
        assert_eq!(joined(&room).unwrap_err().code, "list-damaged");
        assert!(mine(&room).is_err() && leave_when_out(&room, "main").is_err());
        // Another network does not get in by this way, and the list of this one puts it right in the folder where the server is.
        let stranger = List { origin: [8; 16], ..list(9, &[&own]) };
        assert!(accept(&store, &sign(stranger, &owner)).is_err());
        let _back = accept(&store, &sign(list(2, &[&own]), &owner)).unwrap();
        assert_eq!((now(&store).room_root(), mine(&room).unwrap().unwrap().serial), (room.room_root(), 2));
    }
}

/// Fails when the list is believed that somebody put into the folder of another network: the folder says whose files the server gives to the members of a list.
#[test]
fn a_list_lies_only_in_the_folder_of_its_own_network() {
    let dir = TempDir::new("azproxy-list");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = with_folders(&dir, &public);
    let own = member_of("a", &store, "203.0.113.1");
    let _in = accept(&store, &sign(list(1, &[&own]), &owner)).unwrap();
    let room = now(&store);
    assert_eq!(held(&room, "main").unwrap().unwrap().serial, 1);
    fs::write(file(&room, "main"), sign(List { origin: [8; 16], ..list(2, &[&own]) }, &owner)).unwrap();
    assert_eq!(held(&room, "main").unwrap_err().code, "list-damaged");
}

#[test]
fn a_damaged_list_does_not_give_way_to_the_one_of_another_network_with_the_same_name() {
    let dir = TempDir::new("azproxy-list");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = with_folders(&dir, &public);
    let own = member_of("a", &store, "203.0.113.1");
    let _in = accept(&store, &sign(list(1, &[&own]), &owner)).unwrap();
    let room = now(&store);
    fs::write(file(&room, "main"), "damaged").unwrap();
    assert_eq!(refused(&store, &sign(List { origin: [8; 16], ..list(9, &[&own]) }, &owner)), "list-founded-again");
    assert_eq!(fs::read_to_string(file(&room, "main")).unwrap(), "damaged");
    let taken = accept(&store, &sign(list(2, &[&own]), &owner)).unwrap();
    assert_eq!(taken, Taken::InPlaceOfDamaged { network: "main".to_string(), serial: 2 });
}

/// The look of the running server comes once a second. It does not stand still for a command that hangs, and goes out at a later look.
#[test]
fn the_look_of_the_server_does_not_wait_for_a_command_that_is_under_way() {
    let dir = TempDir::new("azproxy-list");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = with_folders(&dir, &public);
    let own = member_of("a", &store, "203.0.113.1");
    let _in = accept(&store, &sign(list(1, &[&own]), &owner)).unwrap();
    let room = now(&store);
    // Another server handed over a list without this one.
    fs::write(file(&room, "main"), sign(without(list(2, &[&member("b", 9)]), &[&own]), &owner)).unwrap();
    let command = Store::open(store.base_root()).unwrap();
    assert_eq!(leave_when_out(&room, "main").unwrap_err().code, "busy");
    assert_eq!(now(&store).room_root(), room.room_root());
    drop(command);
    assert_eq!(leave_when_out(&room, "main").unwrap(), Stays::Out);
    assert_ne!(now(&store).room_root(), room.room_root());
}
