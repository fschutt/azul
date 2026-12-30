//! The answers of a server as the app gets them, one after the other. A script that is sent ends the test.

use std::{path::PathBuf, sync::Mutex};

use azlin_orders::{
    answer_line,
    frame::{BuiltFor, CameTo, Facts, Last, LastOrder, Looked, Undo},
    send::{Command, Door, Reached},
    Claimed, Digest, Entry, Keys, Number, OrderSet, OsRng, PublicKey, Release, ServerId, Signer, StatePart, Unsure, Zeroizing,
};
use azlin_root::{Firewall, Protocol, Seen, SignIn, Updates, UpdatesNo};
use azul_crypto::sig::{default_suite, sig_keygen};

use super::*;
use crate::ssh::{HostKey, Output};

pub(super) type Answer = Ended<Done, No>;
type Framed = Ended<frame::Done, frame::No>;

struct Server(Mutex<Vec<(Door, Reached<Words>)>>);

impl SshTransport for Server {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        panic!("a script was sent")
    }

    fn start(&self, _target: &Target, command: Command, _input: Zeroizing<Vec<u8>>, _timeout: Duration) -> Reached<Words> {
        let (door, answer) = self.0.lock().unwrap().remove(0);
        assert_eq!(command.door(), door);
        answer
    }
}

fn prints(text: &str) -> Reached<Words> {
    Reached::Ran { code: 0, printed: text.as_bytes().to_vec() }
}

pub(super) fn own(answer: Answer) -> (Door, Reached<Words>) {
    (Door::Order, prints(&answer_line(&answer).unwrap()))
}

pub(super) fn framed(answer: Framed) -> (Door, Reached<Words>) {
    (Door::Order, prints(&answer_line(&answer).unwrap()))
}

fn looked(orders: u32) -> (Door, Reached<Words>) {
    looked_with(orders, Order::RELEASE, Processor::X86_64)
}

fn looked_with(orders: u32, version: Release, processor: Processor) -> (Door, Reached<Words>) {
    let program = Facts { name: Order::NAME.to_string(), orders, version, sha384: Digest::of(b"program"), built_for: BuiltFor::Linux(processor) };
    framed(Ended::Done(frame::Done::Looked(Looked { program, keys: list(&[]), last: LastOrder::None, undo: Undo::Quiet })))
}

/// The list of the server: Anna, an owner, and an admin for each name. The app of these tests has a key that is none of them.
pub(super) fn list(admins: &[&str]) -> Keys {
    let entry = |name: &str, role| Entry { name: name.into(), role, key: PublicKey::of(&sig_keygen(default_suite(false), &mut OsRng).unwrap().0) };
    let admins = admins.iter().map(|name| entry(name, Role::Admin));
    Keys::try_from(std::iter::once(entry("Anna", Role::Owner)).chain(admins).collect::<Vec<Entry>>()).unwrap()
}

/// Runs `work` against a server that gives these answers, and sees that it asked for all of them.
pub(super) fn with<T>(answers: Vec<(Door, Reached<Words>)>, work: impl FnOnce(&OwnedServer<'_>, &mut Known) -> T) -> T {
    with_key(&sig_keygen(default_suite(false), &mut OsRng).unwrap().1, answers, work)
}

/// [`with`], for a computer that signs its orders with these keys.
pub(super) fn with_key<T>(keys: &SigningKeys, answers: Vec<(Door, Reached<Words>)>, work: impl FnOnce(&OwnedServer<'_>, &mut Known) -> T) -> T {
    let ssh = Server(Mutex::new(answers));
    let target = Target { host: "one.example.org".into(), port: 22, user: "root".into(), key_path: PathBuf::from("id"), known_hosts: PathBuf::from("known_hosts") };
    let program = |processor| match processor {
        Processor::X86_64 => Ok(b"program".to_vec()),
        Processor::Aarch64 => Err(Words::new("azworkspace-ssh-no-client")),
    };
    let server = OwnedServer { ssh: &ssh, target: &target, keys, name: "Anna", program: &program, limit: Duration::from_secs(1) };
    let came = work(&server, &mut Known { server: ServerId([5; 32]), last: Number::new(41), changed: Number::NONE });
    assert!(ssh.0.lock().unwrap().is_empty(), "the server was asked for less");
    came
}

pub(super) fn key<T: Debug>(outcome: Outcome<T>) -> String {
    let words = outcome.unwrap_err();
    assert!(words.key.contains("-ssh-") || words.get("host") == Some("one.example.org"), "{words}");
    words.key
}

#[test]
fn a_new_server_gets_the_program_and_then_takes_orders() {
    let server = ServerId([7; 32]);
    let claimed = answer_line(&Ended::<Claimed, ClaimNo>::Done(Claimed::New { server })).unwrap();
    let answers = vec![(Door::Machine, prints("Linux x86_64\n")), (Door::Place, prints("")), (Door::Claim, prints(&claimed)), looked(Order::VERSION)];
    let Taken { known, program, .. } = with(answers, |owned, _| owned.take_orders(None, &mut OsRng)).unwrap();
    assert_eq!((known.server, known.last, program), (server, Number::new(1), ProgramThere::Newest));
    // one that is known is only looked at
    assert!(with(vec![looked(Order::VERSION)], |owned, known| owned.take_orders(Some(*known), &mut OsRng)).is_ok());
}

#[test]
fn a_server_whose_disk_was_set_back_is_noticed_once() {
    let says = |number: Option<u64>| {
        let by = Signer { name: "Anna".into(), key: Digest::of(b"anna") };
        let last = number.map_or(LastOrder::None, |number| LastOrder::Was(Last { number: Number::new(number), order: "lock-down".to_string(), by, came_to: CameTo::Done }));
        let program = Facts { name: Order::NAME.to_string(), orders: Order::VERSION, version: Order::RELEASE, sha384: Digest::of(b"program"), built_for: BuiltFor::Linux(Processor::X86_64) };
        framed(Ended::Done(frame::Done::Looked(Looked { program, keys: list(&[]), last, undo: Undo::Quiet })))
    };
    let look = |kept: u64, number| {
        with(vec![says(number)], |owned, known| {
            let kept = Known { changed: Number::new(kept), ..*known };
            let Taken { known, disk, .. } = owned.take_orders(Some(kept), &mut OsRng).unwrap();
            (disk, known.changed)
        })
    };
    assert_eq!(look(0, Some(40)), (Disk::AsBefore, Number::new(40)));
    assert_eq!(look(40, Some(40)), (Disk::AsBefore, Number::new(40)));
    // from now on it is compared with the copy
    assert_eq!(look(40, Some(12)), (Disk::OlderCopy, Number::new(12)));
    assert_eq!(look(12, Some(12)), (Disk::AsBefore, Number::new(12)));
    assert_eq!(look(12, None), (Disk::OlderCopy, Number::NONE));
}

/// It can be used, and the person is told.
#[test]
fn a_server_that_keeps_an_old_program_says_why() {
    let old = Release::read("0.0.0").unwrap();
    let why = |processor| {
        match with(vec![looked_with(Order::VERSION, old, processor)], |owned, known| owned.take_orders(Some(*known), &mut OsRng)) {
            Ok(Taken { program: ProgramThere::Old { says, why }, .. }) => {
                assert_eq!((says.key.as_str(), says.get("version")), ("azworkspace-orders-old-program", Some("0.0.0")));
                why.key
            }
            other => panic!("{other:?}"),
        }
    };
    // the machine is not asked with `uname`: the program says what it was built for
    assert_eq!(why(Processor::X86_64), "azworkspace-orders-file-older");
    assert_eq!(why(Processor::Aarch64), "azworkspace-ssh-no-client");
}

#[test]
fn a_server_that_cannot_take_orders_is_said_in_words() {
    let first = |answers| key(with(answers, |owned, _| owned.take_orders(None, &mut OsRng)));
    let linux = || (Door::Machine, prints("Linux x86_64\n"));
    assert_eq!(first(vec![(Door::Machine, prints("FreeBSD amd64\n"))]), "azworkspace-orders-other-machine");
    assert_eq!(first(vec![(Door::Machine, prints(""))]), "azworkspace-orders-no-answer");
    assert_eq!(first(vec![(Door::Machine, prints("Linux aarch64\n"))]), "azworkspace-ssh-no-client");
    assert_eq!(first(vec![linux(), (Door::Place, Reached::Ran { code: 1, printed: Vec::new() })]), "azworkspace-orders-not-copied");
    let other = answer_line(&Ended::<Claimed, ClaimNo>::No(ClaimNo::OtherOwner)).unwrap();
    assert_eq!(first(vec![linux(), (Door::Place, prints("")), (Door::Claim, prints(&other))]), "azworkspace-orders-other-owner");

    let known = |answers| key(with(answers, |owned, known| owned.take_orders(Some(*known), &mut OsRng)));
    assert_eq!(known(vec![looked(Order::VERSION + 1)]), "azworkspace-orders-app-older");
    assert_eq!(known(vec![framed(Ended::Refused(Refusal::NotSigned))]), "azworkspace-orders-other-owner");
    assert_eq!(known(vec![framed(Ended::Refused(Refusal::State(StatePart::Lock)))]), "azworkspace-orders-refused");
    assert_eq!(known(vec![framed(Ended::Refused(Refusal::NotAllowed { needs: Role::Owner }))]), "azworkspace-orders-only-owner");
}

#[test]
fn a_lock_down_holds_only_after_the_yes_of_a_new_connection() {
    let open = BTreeSet::from([Port { protocol: Protocol::Tcp, number: 22 }]);
    let made = || own(Ended::Done(Done::LockedDown { open: open.clone(), shut_out: Vec::new() }));
    let lock = |answers| with(answers, |owned, known| owned.lock_down(known, BTreeSet::new(), &mut OsRng, &mut |_| {}));
    assert_eq!(lock(vec![made(), framed(Ended::Done(frame::Done::Kept))]), Ok(Locked { open: open.clone(), shut_out: Vec::new() }));

    let no_way_in = || (Door::Order, Reached::NotStarted(Words::new("azworkspace-ssh-refused")));
    let shut_out: Vec<_> = std::iter::once(made()).chain((0..10).map(|_| no_way_in())).collect();
    assert_eq!(key(lock(shut_out)), "azworkspace-lock-shut-out");
}

#[test]
fn every_no_of_a_lock_down_has_a_sentence() {
    let lock = |answer| key(with(vec![own(answer)], |owned, known| owned.lock_down(known, BTreeSet::new(), &mut OsRng, &mut |_| {})));
    for (no, words) in [
        (No::Sshd(SshdNo::NoKeys), "azworkspace-lock-no-keys"),
        (No::Sshd(SshdNo::StillPassword), "azworkspace-password-off-still-on"),
        (No::Firewall(FirewallNo::NoNft), "azworkspace-lock-no-nft"),
        (No::Firewall(FirewallNo::ChangedByHand), "azworkspace-lock-by-hand"),
        (No::OwnPort, "azworkspace-orders-refused"),
    ] {
        assert_eq!(lock(Ended::No(no)), words);
        // what does not hold and went back at once is told the same way
        assert_eq!(lock(Ended::Stopped { why: no, left: Left::AsBefore }), words);
        assert_eq!(lock(Ended::Stopped { why: no, left: Left::NotKnown }), "azworkspace-orders-half");
    }
    assert_eq!(lock(Ended::Refused(Refusal::Busy)), "azworkspace-orders-busy");
    assert_eq!(lock(Ended::Refused(Refusal::Waiting { of: Number::new(3) })), "azworkspace-orders-waiting");
    assert_eq!(lock(Ended::NotKnown(Unsure::NoAnswer)), "azworkspace-orders-no-answer");
}

#[test]
fn an_answer_to_another_question_is_no_answer() {
    let around = Around { listens: Seen::Known(Vec::new()), sign_in: Seen::Known(SignIn::KeyOnly), firewall: Firewall::None, others: Seen::NotKnown, updates: Seen::Known(Updates::On), restart: Seen::NotKnown };
    assert_eq!(with(vec![own(Ended::Done(Done::Around(around.clone())))], |owned, known| owned.look_around(known, &mut OsRng)), Ok(around));
    assert_eq!(key(with(vec![own(Ended::Done(Done::UpdatesOn))], |owned, known| owned.look_around(known, &mut OsRng))), "azworkspace-orders-no-answer");
    assert_eq!(with(vec![own(Ended::Done(Done::UpdatesOn))], |owned, known| owned.security_updates(known, &mut OsRng)), Ok(()));
    let off = Ended::Stopped { why: No::Updates(UpdatesNo::NotOn), left: Left::Changed };
    assert_eq!(key(with(vec![own(off)], |owned, known| owned.security_updates(known, &mut OsRng))), "azworkspace-orders-half");
}

#[test]
fn a_port_opens_for_a_program_that_listens() {
    let tcp = |number| Port { protocol: Protocol::Tcp, number };
    let wanted = BTreeSet::from([tcp(25), tcp(80), tcp(443)]);
    let open = |answers: Vec<Answer>| with(answers.into_iter().map(own).collect(), |owned, known| owned.open_ports(known, &wanted, &mut OsRng));
    let yes = |others: Seen<BTreeSet<OtherFirewall>>| Ended::Done(Done::PortOpen { others });
    let (none, ufw) = (Seen::Known(BTreeSet::new()), Seen::Known(BTreeSet::from([OtherFirewall::Ufw])));

    // nothing listens on 80, and the two others open all the same
    let tried = Tried { open: BTreeSet::from([tcp(25), tcp(443)]), silent: BTreeSet::from([tcp(80)]), others: ufw.clone(), rest: Ok(()) };
    assert_eq!(open(vec![yes(none.clone()), Ended::No(No::NobodyListens), yes(ufw)]), Opened::Tried(tried));
    assert_eq!(open(vec![Ended::No(No::NotLockedDown)]), Opened::NotLockedDown);

    // what is wrong with the server itself ends it, and the ports before stay open
    for (answer, words) in [
        (Ended::No(No::ListenersNotKnown), "azworkspace-lock-ports-not-known"),
        (Ended::No(No::Firewall(FirewallNo::ChangedByHand)), "azworkspace-lock-by-hand"),
        (Ended::Done(Done::PortClosed), "azworkspace-orders-no-answer"),
        (Ended::NotKnown(Unsure::NotSeen), "azworkspace-orders-no-answer"),
    ] {
        let Opened::Tried(tried) = open(vec![yes(none.clone()), answer]) else { panic!() };
        assert_eq!((tried.open, tried.silent), (BTreeSet::from([tcp(25)]), BTreeSet::new()));
        assert_eq!(key(tried.rest), words);
    }
}
