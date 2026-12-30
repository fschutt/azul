use std::collections::BTreeSet;

use azlin_orders::{
    frame::{BuiltFor, Done, Facts, LastOrder, Looked, No, Undo},
    send::{Door, Processor, Reached},
    Ended, Keys, OrderSet, OsRng, PublicKey, Unsure,
};
use azlin_root::{
    accounts::{self, Accounts, Key, KeyPrint, Login, TookKeys, Whose},
    Seen as Read, SignIn,
};
use azul_crypto::sig::{default_suite, sig_keygen, SigningKeys};

use super::*;
use crate::{
    server_orders::server_orders_test::{framed, own as answered, with_key},
    ssh_keys::fingerprint_of_line,
};

const APP: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA azlin-workspace";

/// What the server knows: the list of who may give orders, with this computer in it, and the SSH keys of root.
struct Server {
    keys: SigningKeys,
    listed: Vec<Signer>,
}

fn computer(name: &str, role: Role) -> Signer {
    Signer { name: name.into(), role, key: PublicKey::of(&sig_keygen(default_suite(false), &mut OsRng).unwrap().0) }
}

impl Server {
    /// Anna works here with this role. Clara is in the list with two computers, and Dora is an owner too.
    fn new(role: Role) -> Server {
        let keys = sig_keygen(default_suite(false), &mut OsRng).unwrap().1;
        let anna = Signer { name: "Anna, laptop".into(), role, key: PublicKey::of(&keys.verify_keys()) };
        Server { keys, listed: vec![anna, computer("Clara, laptop", Role::Owner), computer("Clara, tower", Role::Admin), computer("Dora, desk", Role::Owner)] }
    }

    fn item(&self, at: usize) -> Ref {
        item_of(&self.listed[at])
    }

    /// The answer to a look, without these computers of the list.
    fn list(&self, without: &[usize]) -> (Door, Reached<Words>) {
        let stay = self.listed.iter().enumerate().filter(|(at, _)| !without.contains(at)).map(|(_, one)| one.clone()).collect::<Vec<Signer>>();
        let program = Facts { name: Order::NAME.into(), orders: Order::VERSION, version: Order::RELEASE, sha384: Digest::of(b"program"), built_for: BuiltFor::Linux(Processor::X86_64) };
        framed(Ended::Done(Done::Looked(Looked { program, keys: Keys::try_from(stay).unwrap(), last: LastOrder::None, undo: Undo::Quiet })))
    }

    fn take(&self, items: &[Ref], answers: Vec<(Door, Reached<Words>)>) -> Taken {
        with_key(&self.keys, answers, |owned, known| owned.take_ways_in(known, APP, items, &mut OsRng))
    }
}

fn set() -> (Door, Reached<Words>) {
    framed(Ended::Done(Done::KeysSet))
}

/// The accounts of the server: root lets in the key of this computer, and Clara's when she `is_there`.
fn accounts_with(is_there: bool) -> (Door, Reached<Words>) {
    let key = |print: String| Key::Is { print: KeyPrint::try_from(print).unwrap(), about: "ssh-ed25519".into() };
    let keys = [Some(fingerprint_of_line(APP).unwrap()), is_there.then(clara_print)].into_iter().flatten().map(key).collect();
    let root = accounts::Account { login: Login::try_from("root".to_string()).unwrap(), whose: Whose::Ours, keys, more_keys: 0, unread: Vec::new() };
    let found = Accounts { accounts: vec![root], sign_in: Read::Known(SignIn::KeyOnly), other_ways: Read::Known(BTreeSet::new()), connections: Read::Known(Vec::new()) };
    answered(Ended::Done(azlin_root::Done::Accounts(accounts::Done::Accounts(found))))
}

fn clara_print() -> String {
    fingerprint_of_line("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB clara@laptop").unwrap()
}

fn took() -> (Door, Reached<Words>) {
    answered(Ended::Done(azlin_root::Done::Accounts(accounts::Done::TookKeys(TookKeys { still: Vec::new(), open: Read::Known(Vec::new()) }))))
}

/// Nothing of this account runs any more.
fn ended() -> (Door, Reached<Words>) {
    answered(Ended::Done(azlin_root::Done::Accounts(accounts::Done::Ended { stays: Read::Known(BTreeSet::new()), stopped: Read::Known(BTreeSet::new()) })))
}

fn no_answer() -> (Door, Reached<Words>) {
    framed(Ended::NotKnown(Unsure::NoAnswer))
}

/// What stays, why, and whether it is tried again.
fn stuck(taken: &Taken) -> Vec<(Vec<&Ref>, &str, bool)> {
    taken.stuck.iter().map(|stuck| (stuck.items.iter().collect(), stuck.off.why.key.as_str(), stuck.off.again)).collect()
}

fn ssh_key() -> Ref {
    Ref::new(RefKind::SshKey, clara_print(), "root: ssh-ed25519 clara@laptop")
}

fn same(found: &[Ref], wanted: &[Ref]) -> bool {
    found.len() == wanted.len() && wanted.iter().all(|one| found.iter().any(|item| item.same(one)))
}

#[test]
fn the_look_names_every_key_for_orders_but_the_one_of_this_computer() {
    let server = Server::new(Role::Owner);
    let seen = with_key(&server.keys, vec![server.list(&[]), accounts_with(true)], |owned, known| owned.look_at_ways_in(known, APP, &mut OsRng)).unwrap();
    let found: Vec<(RefKind, &str)> = seen.entries.iter().map(|entry| (entry.item.kind, entry.item.label.as_str())).collect();
    assert_eq!(found[..3], [(RefKind::OrderKey, "Clara, laptop"), (RefKind::OrderKey, "Clara, tower"), (RefKind::OrderKey, "Dora, desk")]);
    assert_eq!((found.len(), found[3].0), (4, RefKind::SshKey));
    // the name is what a computer said of itself, so it makes nobody the owner of the key
    assert!(seen.entries.iter().all(|entry| entry.person.is_none()));
}

/// Without this an administrator who left could put an SSH key back with one signed order.
#[test]
fn whoever_leaves_goes_out_of_the_list_of_those_who_give_orders() {
    let server = Server::new(Role::Owner);
    let items = [ssh_key(), server.item(1), server.item(2)];
    let taken = server.take(&items, vec![server.list(&[]), set(), server.list(&[1, 2]), accounts_with(true), took(), accounts_with(false)]);
    assert!(same(&taken.gone, &items), "{taken:?}");
    assert_eq!((taken.left, taken.stuck, taken.open), (Vec::new(), Vec::new(), None));
    // done a second time, when nothing is there any more: no change is sent
    let taken = server.take(&items[1..], vec![server.list(&[1, 2]), accounts_with(false)]);
    assert!(same(&taken.gone, &items[1..]) && taken.left.is_empty(), "{taken:?}");
}

/// The second look counts, and not that the server took the change.
#[test]
fn a_key_that_is_still_in_the_list_is_not_gone() {
    let server = Server::new(Role::Owner);
    let items = [server.item(1), server.item(2)];
    let taken = server.take(&items, vec![server.list(&[]), set(), server.list(&[1]), accounts_with(false)]);
    assert!(same(&taken.gone, &items[..1]) && same(&taken.left, &items[1..]) && taken.stuck.is_empty(), "{taken:?}");
}

/// Each answer of the server fails to come once. What it was for stays with the reason, and everything else of Clara goes in the same round.
#[test]
fn a_way_in_that_cannot_be_closed_does_not_keep_the_others_open() {
    let server = Server::new(Role::Owner);
    let items = [server.item(1), Ref::new(RefKind::ServerAccount, "clara", ""), ssh_key()];
    let [order_key, account, key] = [0, 1, 2];
    let all = || vec![server.list(&[]), set(), server.list(&[1]), accounts_with(true), ended(), took(), ended(), accounts_with(false)];
    // the answer that does not come, what is not asked after it, and what stays
    for (silent, not_asked, stays) in [
        (0, &[1, 2][..], Some(order_key)),
        (1, &[2][..], Some(order_key)),
        (2, &[][..], Some(order_key)),
        // the look at the end sees that everything is gone, and the account ended the second time
        (3, &[][..], None),
        (4, &[][..], None),
        (5, &[6][..], Some(key)),
        (6, &[][..], Some(account)),
        (7, &[][..], Some(key)),
    ] {
        let answers = all().into_iter().enumerate().filter(|(at, _)| !not_asked.contains(at)).map(|(at, answer)| if at == silent { no_answer() } else { answer }).collect();
        let taken = server.take(&items, answers);
        let gone: Vec<Ref> = items.iter().enumerate().filter(|(at, _)| Some(*at) != stays).map(|(_, item)| item.clone()).collect();
        assert!(same(&taken.gone, &gone) && taken.left.is_empty(), "{silent}: {taken:?}");
        let wanted: Vec<(Vec<&Ref>, &str, bool)> = stays.map(|at| (vec![&items[at]], "azworkspace-orders-no-answer", true)).into_iter().collect();
        assert_eq!(stuck(&taken), wanted, "{silent}");
    }
    // a server that is off is asked for each of them, and nothing counts as gone
    let taken = server.take(&items, vec![no_answer(), no_answer(), no_answer(), no_answer(), no_answer()]);
    assert!(taken.gone.is_empty() && same(&taken.not_gone().cloned().collect::<Vec<Ref>>(), &items), "{taken:?}");
}

#[test]
fn an_admin_takes_the_ssh_key_and_the_key_for_orders_waits_for_an_owner() {
    let server = Server::new(Role::Admin);
    let items = [server.item(1), ssh_key()];
    let taken = server.take(&items, vec![server.list(&[]), accounts_with(true), took(), accounts_with(false)]);
    assert!(same(&taken.gone, &items[1..]) && taken.left.is_empty(), "{taken:?}");
    // it is asked again: an owner may do it in the meantime
    assert_eq!(stuck(&taken), [(vec![&items[0]], "azworkspace-orders-only-owner", true)]);
    let taken = server.take(&items, vec![server.list(&[]), accounts_with(true), took(), accounts_with(true)]);
    assert!(same(&taken.left, &items[1..]) && taken.stuck.len() == 1, "{taken:?}");
    // the owner did it
    let taken = server.take(&items, vec![server.list(&[1]), accounts_with(false), took(), accounts_with(false)]);
    assert!(same(&taken.gone, &items) && taken.stuck.is_empty(), "{taken:?}");
}

#[test]
fn the_key_of_this_computer_stays_in_the_list() {
    let server = Server::new(Role::Owner);
    let taken = server.take(&[server.item(1), server.item(0)], vec![server.list(&[]), set(), server.list(&[1]), accounts_with(false)]);
    assert!(same(&taken.gone, &[server.item(1)]), "{taken:?}");
    assert_eq!(stuck(&taken), [(vec![&server.item(0)], "azworkspace-access-shell-own", false)]);
}

/// Somebody else changed the list between the look and the order. The next try begins with the new list.
#[test]
fn a_list_that_changed_in_between_is_tried_again() {
    let server = Server::new(Role::Owner);
    let taken = server.take(&[server.item(1)], vec![server.list(&[]), framed(Ended::No(No::ListChanged)), accounts_with(false)]);
    assert_eq!(stuck(&taken), [(vec![&server.item(1)], "azworkspace-orders-list-changed", true)]);
}

#[test]
fn an_ssh_key_alone_asks_nothing_about_the_list() {
    let server = Server::new(Role::Admin);
    let taken = server.take(&[ssh_key()], vec![accounts_with(true), took(), accounts_with(false)]);
    assert!(same(&taken.gone, &[ssh_key()]), "{taken:?}");
}

#[test]
fn the_book_knows_whose_the_key_of_this_computer_is() {
    let server = Server::new(Role::Owner);
    let place = Place::Shell { server: "srv-1".into() };
    let signers = |own: &Signer, listed: &[Signer]| Signers::new(Keys::try_from(listed.to_vec()).unwrap(), own.key.print(), LastOrder::None);
    let held = |book: &Book| book.holdings.iter().map(|held| (held.person.clone(), held.item.id.clone())).collect::<Vec<(String, String)>>();
    let mut book = Book::default();
    note_own(&mut book, "srv-1", &signers(&server.listed[0], &server.listed), "person-1");
    assert_eq!(held(&book), [("person-1".to_string(), server.item(0).id)]);
    // the others are nobody's until a person says whose they are, and that stays
    book.assign(&place, server.item(1), "person-2", "Laptop", "person-1", 1).unwrap();
    note_own(&mut book, "srv-1", &signers(&server.listed[1], &server.listed), "person-1");
    assert_eq!(held(&book)[1], ("person-2".to_string(), server.item(1).id));
    // this computer got a new key: the old one is in no list any more, and another server has a list of its own
    note_own(&mut book, "srv-2", &signers(&server.listed[0], &server.listed), "person-1");
    let new = computer("Anna, laptop", Role::Owner);
    note_own(&mut book, "srv-1", &signers(&new, &[new.clone(), server.listed[1].clone()]), "person-1");
    let wanted = [("person-2".to_string(), server.item(1).id), ("person-1".to_string(), server.item(0).id), ("person-1".to_string(), item_of(&new).id)];
    assert_eq!(held(&book), wanted);
}
