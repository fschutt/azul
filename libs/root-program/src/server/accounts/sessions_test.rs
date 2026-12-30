use super::super::bed::{claras_number, login, print, Bed, APP, BEN, BENS_NUMBER, CLARA, OURS};
use super::*;
use crate::accounts::{Accounts, Done, Order, SessionsOf, TookKeys, Which};
use crate::Seen;

const FILE: &str = "/home/clara/.ssh/authorized_keys";
/// Where a server without names for its sign-ins keeps all of them.
const SSH: &str = "/system.slice/ssh.service";

/// Clara leaves.
fn leaves(bed: &Bed) -> TookKeys {
    match bed.done(Order::TakeKeys { keys: BTreeSet::from([print(CLARA)]), keep: print(APP), ends: SessionsOf::TheirAccounts }) {
        Done::TookKeys(took) => took,
        other => panic!("{other:?}"),
    }
}

fn looked(bed: &Bed) -> Accounts {
    match bed.done(Order::Look) {
        Done::Accounts(accounts) => accounts,
        other => panic!("{other:?}"),
    }
}

fn old(bed: &Bed) -> Vec<OldSession> {
    match looked(bed).old {
        Seen::Known(old) => old,
        Seen::NotKnown => panic!("not known"),
    }
}

fn ends(bed: &Bed, which: Which) -> Vec<OldSession> {
    match bed.done(Order::EndSessions { account: login("clara"), which }) {
        Done::EndedSessions { left: Seen::Known(left) } => left,
        other => panic!("{other:?}"),
    }
}

fn are_there<const N: usize>(bed: &Bed, processes: [u32; N]) -> [bool; N] {
    processes.map(|process| bed.has(&format!("/proc/{process}")))
}

fn one(name: &str, id: &str, programs: &[&str]) -> OldSession {
    OldSession {
        login: login("clara"),
        id: id.into(),
        name: name.into(),
        programs: programs.iter().map(|program| Shown::from(*program)).collect(),
        keys: BTreeSet::from([print(CLARA)]),
    }
}

const ALL_CLOSED: TookKeys = TookKeys { still: Vec::new(), open: Seen::Known(Vec::new()) };

#[test]
fn a_group_says_which_sign_in_a_process_is_from() {
    let session = |user: u32, name: &str| Within::Session { user, name: name.to_string() };
    for (groups, within) in [
        ("0::/user.slice/user-1001.slice/session-12.scope\n", session(1001, "session-12.scope")),
        // what somebody made below his own sign-in
        ("0::/user.slice/user-1001.slice/session-12.scope/user.slice/user-0.slice/session-1.scope\n", session(1001, "session-12.scope")),
        // and below his own services
        ("0::/user.slice/user-1001.slice/user@1001.service/app.slice/session-12.scope\n", Within::Services { user: 1001 }),
        ("0::/user.slice/user-1001.slice\n", Within::Services { user: 1001 }),
        ("0::/system.slice/ssh.service\n", Within::Sshd),
        ("0::/system.slice/system-sshd.slice/sshd@3-192.0.2.1:22-192.0.2.7:50412.service\n", Within::Sshd),
        ("0::/system.slice/site.service\n", Within::Elsewhere),
        ("0::/user.slice/user-x.slice/session-12.scope\n", Within::Elsewhere),
        ("0::/\n", Within::Elsewhere),
        ("", Within::Elsewhere),
        // an older kernel: the first line has no user
        ("2:cpu:/\n1:name=systemd:/user.slice/user-1001.slice/session-12.scope\n", session(1001, "session-12.scope")),
    ] {
        assert_eq!(read(groups), within, "{groups}");
    }
}

/// Clara also had a password, a second key and a certificate whose name looks like the line about somebody else's key.
#[test]
fn a_key_that_goes_takes_every_session_of_its_account_with_it() {
    let bed = Bed::new("sessions-all");
    let clara = claras_number();
    bed.connection(4900, clara, "clara", None);
    bed.wrote(4900, 6_000, "Accepted password for clara from 192.0.2.7 port 50412 ssh2");
    bed.connection(5000, clara, "clara", Some(BEN));
    bed.connection(5100, clara, "clara", None);
    let certificate = format!("ED25519-CERT {} ID x ssh2: ED25519 {} (serial 0) CA ED25519 SHA256:x", print(CLARA).as_str(), print(BEN).as_str());
    bed.wrote(5100, 6_000, &format!("Accepted publickey for clara from 192.0.2.7 port 50412 ssh2: {certificate}"));
    // `nohup ./run &`, and a shell that `sudo` started
    let hers = format!("/user.slice/user-{clara}.slice/session-4800.scope");
    bed.process(6100, "run", 1, clara, "./run", &hers);
    bed.process(6101, "bash", 1, 0, "bash", &hers);
    bed.connection(5200, BENS_NUMBER, "ben", Some(BEN));

    assert_eq!(leaves(&bed), ALL_CLOSED);
    assert_eq!(are_there(&bed, [4800, 4801, 4802, 4900, 4902, 5000, 5002, 5100, 5102, 6100, 6101]), [false; 11]);
    // the one of the order, and the one of another account
    assert_eq!(are_there(&bed, [OURS, OURS + 2, 700, 5200, 5202]), [true; 5]);
    let found = looked(&bed);
    assert_eq!(found.old, Seen::Known(Vec::new()));
    // the account stays in the list: whoever had the key could leave something there
    let account = found.accounts.iter().find(|account| account.login == login("clara")).unwrap();
    assert_eq!((account.keys.len(), &account.taken), (0, &BTreeSet::from([print(CLARA)])));
}

/// A computer has a new key and gives up its old one. Nobody leaves, so whoever else works there goes on.
#[test]
fn an_old_key_of_the_same_person_takes_only_its_own_connections() {
    let bed = Bed::new("sessions-same-person");
    bed.connection(4900, claras_number(), "clara", Some(BEN));
    let order = Order::TakeKeys { keys: BTreeSet::from([print(CLARA)]), keep: print(APP), ends: SessionsOf::TheseKeys };
    assert_eq!(bed.done(order), Done::TookKeys(ALL_CLOSED));
    assert_eq!(are_there(&bed, [4800, 4801, 4900, 4901, 4902]), [false, false, true, true, true]);
    assert!(looked(&bed).accounts.iter().all(|account| account.taken.is_empty()));
}

/// The key is gone after the first try, so the second one has only the list to go by.
#[test]
fn a_session_that_does_not_end_is_named_until_it_does() {
    let bed = Bed::new("sessions-stay");
    bed.server.stubborn.borrow_mut().insert(4802);
    assert_eq!(leaves(&bed), ALL_CLOSED);
    let stays = one("session-4800.scope", "first/session-4800.scope", &["sh"]);
    assert_eq!(old(&bed), std::slice::from_ref(&stays));
    // the successor signs in to the same account. That session began after the key was gone
    bed.connection(4900, claras_number(), "clara", Some(BEN));
    assert_eq!(old(&bed), std::slice::from_ref(&stays));
    assert_eq!(ends(&bed, Which::Old), [stays]);
    assert_eq!(bed.called("Kill 4802"), 3);

    bed.server.stubborn.borrow_mut().clear();
    assert_eq!(ends(&bed, Which::Old), []);
    assert_eq!(are_there(&bed, [4802, 4900, 4901, 4902]), [false, true, true, true]);
    // once more finds nothing, and signs nobody out
    assert_eq!(ends(&bed, Which::Old), []);
    assert_eq!((bed.called("End"), bed.called("Kill"), bed.called("systemctl stop")), (0, 0, 0));
    assert!(bed.has("/proc/4900"));

    assert_eq!(ends(&bed, Which::Every), []);
    assert_eq!(are_there(&bed, [4900, 4901, 4902, OURS]), [false, false, false, true]);
}

#[test]
fn what_systemd_runs_for_an_account_ends_with_its_last_session() {
    let clara = claras_number();
    let own = |name: &str| format!("/user.slice/user-{clara}.slice/user@{clara}.service/app.slice/{name}");
    let stop = format!("systemctl stop --quiet -- user@{clara}.service");
    let with = |name: &str| {
        let bed = Bed::new(name);
        bed.process(6200, "chat", 1, clara, "chat", &own("chat.service"));
        // she named it as systemd names a sign-in
        bed.process(6201, "chat", 1, clara, "chat", &own("session-7.scope"));
        bed
    };
    let bed = with("sessions-services");
    assert_eq!(leaves(&bed), ALL_CLOSED);
    assert_eq!(bed.called(&stop), 1);
    assert_eq!((are_there(&bed, [6200, 6201]), old(&bed)), ([false; 2], vec![]));

    // with this mark they go on without anybody, as a website does. The look names them, and a person decides
    let bed = with("sessions-lingers");
    bed.owned.bed.put("/var/lib/systemd/linger/clara", "");
    assert_eq!(leaves(&bed), ALL_CLOSED);
    assert_eq!((bed.called(&stop), are_there(&bed, [6200, 6201, 4802]), old(&bed)), (0, [true, true, false], vec![]));
}

/// Without that part of systemd every sign-in is below the program that listens, and nothing else says what belongs to whom.
#[test]
fn a_server_without_names_for_its_sign_ins_ends_them_all_the_same() {
    let bed = Bed::new("sessions-no-names");
    let clara = claras_number();
    bed.process(OURS, "sshd-session", 700, 0, "sshd-session: root [priv]", SSH);
    bed.process(OURS + 2, "sh", OURS, 0, "-sh", SSH);
    bed.process(4800, "sshd-session", 700, 0, "sshd-session: clara [priv]", SSH);
    bed.process(4801, "sshd-session", 4800, clara, "sshd-session: clara@pts/0", SSH);
    bed.process(4802, "sh", 4801, clara, "-sh", SSH);
    // its connection is gone, and it was started anew by somebody whom nobody knows
    bed.process(6100, "run", 1, clara, "./run", SSH);
    // a service of the server that runs as the account is no sign-in
    bed.process(6101, "site", 1, clara, "/srv/site", "/system.slice/site.service");
    bed.server.stubborn.borrow_mut().insert(4802);
    assert_eq!(leaves(&bed), ALL_CLOSED);
    assert_eq!(are_there(&bed, [4800, 4801, 4802, 6100, 6101, OURS, OURS + 2, 700]), [false, false, true, false, true, true, true, true]);
    assert_eq!(old(&bed), [one("4802", "first/4802@500", &["sh"])]);
    bed.server.stubborn.borrow_mut().clear();
    assert_eq!((ends(&bed, Which::Old), are_there(&bed, [4802, 6101])), (vec![], [false, true]));
}

#[test]
fn nothing_changes_when_nobody_knows_which_session_carries_the_order() {
    let bed = Bed::new("sessions-own-unknown");
    let before = bed.text(FILE);
    std::fs::remove_file(bed.at(&format!("/proc/{OURS}/cgroup"))).unwrap();
    let order = || Order::TakeKeys { keys: BTreeSet::from([print(CLARA)]), keep: print(APP), ends: SessionsOf::TheirAccounts };
    assert_eq!(bed.no(order()), No::Runs);
    assert_eq!(bed.no(Order::EndSessions { account: login("clara"), which: Which::Every }), No::Runs);
    assert_eq!((bed.text(FILE), bed.called("End"), bed.has("/proc/4802")), (before, 0, true));
}

/// It can be a program of Clara, and nobody can say so. The key goes all the same, and its account is not called empty.
#[test]
fn with_a_process_that_cannot_be_read_no_session_counts_as_ended() {
    let bed = Bed::new("sessions-unread");
    bed.connection(4900, claras_number(), "clara", None);
    bed.wrote(4900, 6_000, "Accepted password for clara from 192.0.2.7 port 50412 ssh2");
    bed.process(6300, "what", 1, 0, "what", "/");
    let groups = bed.at("/proc/6300/cgroup");
    std::fs::remove_file(&groups).unwrap();
    std::fs::create_dir(&groups).unwrap();
    assert_eq!(leaves(&bed).still, []);
    assert!(!bed.text(FILE).contains(CLARA));
    assert_eq!(looked(&bed).old, Seen::NotKnown);
    assert!(matches!(bed.done(Order::EndSessions { account: login("clara"), which: Which::Old }), Done::EndedSessions { left: Seen::NotKnown }));
    // it ended by itself. The connection with the password is the one that nobody ended
    std::fs::remove_dir_all(bed.at("/proc/6300")).unwrap();
    assert!(old(&bed).iter().any(|session| session.name.as_str() == "session-4900.scope"));
    assert_eq!((ends(&bed, Which::Old), are_there(&bed, [4802, 4900, 4902, OURS])), (vec![], [false, false, false, true]));
}

/// The app signs in as `clara` itself.
#[test]
fn the_session_of_the_order_stays_in_an_account_that_ends_all() {
    let bed = Bed::new("sessions-own-account");
    let clara = claras_number();
    bed.owned.bed.machine.came_by.set(Read::Known(CameBy { process: 4800, user: clara }));
    bed.connection(4900, clara, "clara", Some(BEN));
    assert_eq!(ends(&bed, Which::Every), []);
    assert_eq!(are_there(&bed, [4800, 4801, 4802, 4900, 4901, 4902, OURS]), [true, true, true, false, false, false, true]);
}
