use std::{
    convert::Infallible,
    fs,
    net::{SocketAddr, TcpListener},
};

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use super::*;
use crate::{
    help::{keys, Folder, NOW},
    link::answer,
    list::{List, Server, TakenOut},
    me::{Member, Members},
    peer::{Failed, ANSWERER_WAITS, HANDSHAKE_TIME},
};

/// A server of the network "main" on this machine: it answers what the crate answers, and says "app" to every other question.
struct Machine {
    net: Arc<Net>,
    address: SocketAddr,
}

impl Machine {
    fn new(folder: &Folder, name: &str, owner: &azul_crypto::sig::VerifyKeys) -> Machine {
        let kept = Arc::new(Kept::new(&folder.path().join(name), "main", owner.clone()));
        let looked = Arc::clone(&kept);
        let members: Members = Arc::new(move |network, id| if network == "main" { looked.held().member(id) } else { Member::No });
        let me = Arc::new(Me::new(keys().1, Arc::new(azlin_tls::strict_provider()), members).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let machine = Machine { net: Arc::new(Net::new(me, kept, "main")), address: listener.local_addr().unwrap() };
        let net = Arc::clone(&machine.net);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let net = Arc::clone(&net);
                thread::spawn(move || {
                    if let Ok(mut link) = answer(net.me(), stream.unwrap(), Vec::new(), Instant::now() + HANDSHAKE_TIME) {
                        drop(net.serve(&mut link, ANSWERER_WAITS, &mut |link, _| link.reply(b"app", b"", b"", Instant::now() + LONG)));
                    }
                });
            }
        });
        machine
    }

    fn server(&self, name: &str) -> Server {
        Server { name: name.to_string(), id: *self.net.me().id(), addresses: vec![self.address], note: String::new() }
    }

    fn change(&self, owner: &SigningKeys, change: &dyn Fn(&mut List)) {
        self.net
            .kept()
            .change(owner, NOW, &mut OsRng, |list| {
                change(list);
                Ok::<(), Infallible>(())
            })
            .unwrap();
    }
}

fn three(folder: &Folder) -> (SigningKeys, [Machine; 3]) {
    let (public, secret) = keys();
    let machines = ["a", "b", "c"].map(|name| Machine::new(folder, name, &public));
    let [a, b, c] = &machines;
    a.change(&secret, &|list| [(a, "a"), (b, "b"), (c, "c")].into_iter().for_each(|(machine, name)| list.put(machine.server(name))));
    let text = a.net.kept().held().list().unwrap().text().to_string();
    for machine in [b, c] {
        machine.net.kept().offer(&text).unwrap();
    }
    (secret, machines)
}

#[test]
fn a_new_list_goes_round_and_a_server_that_it_takes_out_is_out() {
    let folder = Folder::new("round");
    let (secret, [a, b, c]) = three(&folder);
    let ask = |from: &Machine, to: &Machine| {
        let peer = from.net.peer(to.net.me().id()).ok_or(Failed::Removed)?;
        peer.ask(from.net.me(), &Question { words: b"hello", most: 10, wait: LONG, may_repeat: true }).map(|answer| answer.first)
    };
    assert_eq!(a.net.peers().len(), 2);
    for (from, to) in [(&a, &b), (&b, &c), (&c, &a), (&c, &b)] {
        assert_eq!(ask(from, to).unwrap(), b"app");
    }
    assert!(Arc::ptr_eq(&a.net.peers()[0], &a.net.peers()[0]), "the servers stay, with their links");

    a.change(&secret, &|list| assert!(matches!(list.take_out("c"), TakenOut::Server(_))));
    assert_eq!(a.net.peers().len(), 1);
    assert!(ask(&c, &a).is_err(), "c has a link open and an old list");
    assert_eq!(ask(&c, &b).unwrap(), b"app", "b has not heard of it");
    assert!(matches!(ask(&a, &c), Err(Failed::Removed)));
    let peer = b.net.peer(a.net.me().id()).unwrap();
    assert_eq!(b.net.agreement(), Agreement::NotCompared);
    assert_eq!(b.net.compare(&peer).unwrap(), News::Newer);
    assert_eq!(b.net.compare(&peer).unwrap(), News::Same);
    assert_eq!(b.net.agreement(), Agreement::Agree);
    assert!(ask(&c, &b).is_err());
    assert_eq!(b.net.peers().len(), 1);
}

#[test]
fn two_changes_at_once_are_said_to_the_owner() {
    let folder = Folder::new("twice");
    let (secret, [a, b, _c]) = three(&folder);
    a.change(&secret, &|list| list.servers[0].note = "one".to_string());
    b.change(&secret, &|list| list.servers[0].note = "two".to_string());
    let from_a = |to: &Machine| a.net.compare(&a.net.peer(to.net.me().id()).unwrap());
    assert!(matches!(from_a(&b), Err(NotCompared::Trouble(Trouble::Refused(Refused::Conflict { serial: 2 })))));
    assert_eq!(a.net.agreement(), Agreement::Conflict { serial: 2 });
    b.change(&secret, &|_| {});
    assert_eq!(from_a(&b).unwrap(), News::LostChange);
    assert_eq!(from_a(&b).unwrap(), News::Same);
    assert_eq!(a.net.agreement(), Agreement::LostChange, "it stays until the next change");
    b.change(&secret, &|_| {});
    assert_eq!(from_a(&b).unwrap(), News::Newer);
    assert_eq!(a.net.agreement(), Agreement::Agree);
}

#[test]
fn a_large_file_comes_from_all_that_have_it_and_can_be_given_on() {
    let folder = Folder::new("large");
    let (_secret, [a, b, c]) = three(&folder);
    let (from, to_b, to_c) = (folder.path().join("from"), folder.path().join("to_b"), folder.path().join("to_c"));
    let content: Vec<u8> = (0..5 * files::PIECE + 3).map(|at| (at % 253) as u8).collect();
    fs::write(&from, &content).unwrap();
    let id = a.net.shelf.put("main", &from).unwrap();
    let end = || Instant::now() + 2 * LONG;
    let nobody = b.net.fetch(&[7; 48], &to_b, &b.net.peers(), end());
    assert!(matches!(&nobody, Err(NotFetched::From(why)) if why.len() == 2 && why.iter().all(|(_, why)| matches!(why, NoSource::HasNot))), "{nobody:?}");
    assert!(matches!(b.net.fetch(&id, &to_b, &[], end()), Err(NotFetched::From(why)) if why.is_empty()));
    b.net.fetch(&id, &to_b, &b.net.peers(), end()).unwrap();
    assert!(fs::read(&to_b).unwrap() == content);
    // Now without the first one.
    a.net.shelf.take_off("main", &id);
    c.net.fetch(&id, &to_c, &c.net.peers(), end()).unwrap();
    assert!(fs::read(&to_c).unwrap() == content);
    assert!(c.net.shelf.ids("main").contains(&id));
}
