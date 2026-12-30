use std::{
    convert::Infallible,
    fs,
    net::{SocketAddr, TcpListener},
};

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use super::*;
use crate::{
    help::{keys, Folder, KIND, NOW},
    door::Door,
    files::May,
    kept::{Agreement, Held, Made, Stored},
    link::answer,
    list::{List, Server, TakenOut},
    me::Member,
    peer::{Failed, ANSWERER_WAITS},
    SUITE,
};

/// A server of the network "main" on this machine: it answers what the crate answers, and says "app" to every other question.
struct Machine {
    net: Arc<Net>,
    address: SocketAddr,
    begun: Begun,
    keys: Vec<u8>,
}

impl Machine {
    fn new(folder: &Folder, name: &str, owner: &azul_crypto::sig::VerifyKeys) -> Machine {
        let kept = Arc::new(Kept::new(&folder.path().join(name), KIND, "main", owner.clone()));
        Machine::start(keys().1.to_bytes().to_vec(), kept)
    }

    fn start(keys: Vec<u8>, kept: Arc<Kept>) -> Machine {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let signing = SigningKeys::from_bytes(SUITE, &keys).unwrap();
        let net = Net::new(signing, Arc::new(azlin_tls::strict_provider()), kept, Box::new(|_, _, _| May::Have)).unwrap();
        let begun = net.begin();
        let door = Door::new(vec![begun.clone()]);
        let machine = Machine { net: Arc::new(net), address: listener.local_addr().unwrap(), begun, keys };
        let net = Arc::clone(&machine.net);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (net, stream) = (Arc::clone(&net), stream.unwrap());
                let place = door.enter(stream.peer_addr().unwrap()).unwrap();
                thread::spawn(move || {
                    if let Ok(mut link) = answer(net.me(), place, stream, Vec::new()) {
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
        let change = |list: &mut List| {
            change(list);
            Ok::<(), Infallible>(())
        };
        let kept = self.net.kept();
        let changed = match kept.held() {
            Held::NoFile => kept.found(owner, NOW, &mut OsRng, change),
            _ => kept.change(owner, NOW, &mut OsRng, change),
        };
        assert!(matches!(changed.unwrap().stored, Stored::Safe));
    }

    fn compare(&self, with: &Machine) -> Result<News, Arc<NotCompared>> {
        self.net.compare(&self.net.peer(with.net.me().id()).unwrap())
    }

    fn agreement(&self) -> Agreement {
        self.net.kept().agreement(self.net.me().id())
    }

    fn theirs(&self, with: &Machine) -> Theirs {
        self.net.kept().rows(self.net.me().id()).into_iter().find(|row| row.id == *with.net.me().id()).unwrap().theirs
    }
}

fn three(folder: &Folder) -> (SigningKeys, [Machine; 3]) {
    let (public, secret) = keys();
    let machines = ["a", "b", "c"].map(|name| Machine::new(folder, name, &public));
    let [a, b, c] = &machines;
    a.change(&secret, &|list| [(a, "a"), (b, "b"), (c, "c")].into_iter().for_each(|(machine, name)| list.put(machine.server(name))));
    let text = a.net.kept().held().known().unwrap().text();
    for machine in [b, c] {
        assert_eq!(machine.net.kept().offer(&text).unwrap().taken.news, News::Newer);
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
    assert_eq!(b.agreement(), Agreement::NotConfirmed);
    assert_eq!(b.compare(&a).unwrap(), News::Newer);
    assert_eq!(b.compare(&a).unwrap(), News::Same);
    assert_eq!((a.agreement(), b.agreement()), (Agreement::Agree, Agreement::Agree));
    assert!(ask(&c, &b).is_err());
    assert_eq!(b.net.peers().len(), 1);
}

#[test]
fn two_changes_at_once_are_said_to_the_owner_and_both_removals_count() {
    let folder = Folder::new("twice");
    let (secret, [a, b, c]) = three(&folder);
    let note = |note: &'static str| move |list: &mut List| list.servers[0].note = note.to_string();
    // One of the two takes c out.
    a.change(&secret, &|list| assert!(matches!(list.take_out("c"), TakenOut::Server(_))));
    b.change(&secret, &note("two"));
    assert_eq!(b.net.peers().len(), 2);
    assert_eq!(a.compare(&b).unwrap(), News::Conflict { serial: 2 });
    assert_eq!(b.net.peers().len(), 1, "b has not asked anybody, and c is out there as well");
    assert!(matches!((a.agreement(), a.theirs(&b), b.agreement(), b.theirs(&a)), (Agreement::Differ, Theirs::Other { serial: 2 }, Agreement::Differ, Theirs::Other { serial: 2 })));
    // The next list of b was not made from the one of a.
    b.change(&secret, &note("three"));
    b.change(&secret, &note("four"));
    assert_eq!(a.compare(&b).unwrap(), News::LostChange);
    assert!(matches!(a.net.kept().made(), Made::LostChange { serial: 4 }));
    for machine in [&a, &b] {
        let known = machine.net.kept().held().known().cloned().unwrap();
        assert_eq!((known.list().serial, known.list().servers[0].note.as_str(), known.kept_out().len()), (4, "four", 0));
        assert_eq!((machine.net.peers().len(), machine.agreement()), (1, Agreement::Agree));
    }
    b.change(&secret, &|_| {});
    assert!(matches!(b.theirs(&a), Theirs::Older { serial: 4 }));
    assert_eq!(b.compare(&a).unwrap(), News::Same, "b gives a the new list");
    assert_eq!((a.agreement(), b.agreement(), a.net.kept().made()), (Agreement::Agree, Agreement::Agree, Made::FromTheLast));
    assert!(matches!(c.compare(&a), Err(why) if matches!(*why, NotCompared::Failed(_))), "c has its old list, and nobody talks to it");
}

/// A server that was off while somebody was taken out.
#[test]
fn a_server_that_starts_asks_the_others_before_it_answers() {
    let folder = Folder::new("starts");
    let (secret, [a, b, c]) = three(&folder);
    assert_eq!((a.begun.asked, a.agreement()), (0, Agreement::NotConfirmed), "it had no list at its start");
    let old = b.net.kept().held().known().unwrap().text();
    a.change(&secret, &|list| assert!(matches!(list.take_out("c"), TakenOut::Server(_))));
    assert_eq!(b.compare(&a).unwrap(), News::Newer);
    // The machine b comes back with a backup of its disk.
    let kept = Arc::new(Kept::new(&folder.path().join("back"), KIND, "main", secret.verify_keys()));
    assert_eq!(kept.offer(&old).unwrap().taken.news, News::Newer);
    assert_eq!(kept.held().member(c.net.me().id()), Member::Yes);
    let back = Machine::start(b.keys.clone(), kept);
    // Both are asked at the same time. c says that the old list is the right one when it is the first to answer; when a is the first, c is no server any more, and
    // its answer does not count.
    assert_eq!(back.begun.asked, 2);
    assert!((1..=2).contains(&back.begun.answered), "{:?}", back.begun);
    assert_eq!((back.net.kept().held().member(c.net.me().id()), back.agreement()), (Member::No, Agreement::Agree));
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
    let size = content.len() as u64;
    let nobody = b.net.fetch(&[7; 48], &to_b, size, &b.net.peers(), end());
    assert!(matches!(&nobody, Err(NotFetched::From(why)) if why.len() == 2 && why.iter().all(|(_, why)| matches!(why, NoSource::HasNot))), "{nobody:?}");
    assert!(matches!(b.net.fetch(&id, &to_b, size, &[], end()), Err(NotFetched::From(why)) if why.is_empty()));
    let large = b.net.fetch(&id, &to_b, size - 1, &b.net.peers(), end());
    assert!(matches!(large, Err(NotFetched::TooLarge { size: has, most }) if (has, most) == (size, size - 1)));
    assert_eq!(fs::read_dir(folder.path()).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with("to_b")).count(), 0);
    assert!(matches!(b.net.fetch(&id, &to_b, size, &b.net.peers(), end()).unwrap(), Finished::Safe));
    assert!(fs::read(&to_b).unwrap() == content);
    // Now without the first one.
    a.net.shelf.take_off("main", &id);
    assert!(matches!(c.net.fetch(&id, &to_c, size, &c.net.peers(), end()).unwrap(), Finished::Safe));
    assert!(fs::read(&to_c).unwrap() == content);
    assert!(c.net.shelf.ids("main").contains(&id));
}

/// Whoever waits for a server that says nothing would keep the network until the time of his question is over.
#[test]
fn a_network_that_goes_ends_a_question_to_a_silent_server() {
    let folder = Folder::new("goes");
    let (public, secret) = keys();
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let kept = Arc::new(Kept::new(&folder.path().join("a"), KIND, "main", public.clone()));
    let machine = Machine::new(&folder, "a", &public);
    let listed = Server { name: "silent".to_string(), id: crate::help::id(7), addresses: vec![silent.local_addr().unwrap()], note: String::new() };
    let own = machine.server("a");
    machine.change(&secret, &move |list| {
        list.put(own.clone());
        list.put(listed.clone());
    });
    let keys = SigningKeys::from_bytes(SUITE, &machine.keys).unwrap();
    // The time to begin is over before the time of the question is.
    let net = Net::new(keys, Arc::new(azlin_tls::strict_provider()), kept, Box::new(|_, _, _| May::Have)).unwrap();
    let begun = net.begin();
    assert_eq!((begun.asked, begun.answered), (1, 0));
    let peer = net.peers().remove(0);
    assert!(Arc::strong_count(&peer) > 2, "the question is still on its way");
    drop(net);
    let since = Instant::now();
    while Arc::strong_count(&peer) > 1 {
        assert!(since.elapsed() < Duration::from_secs(3), "the thread with the question goes on");
        thread::sleep(Duration::from_millis(10));
    }
}
