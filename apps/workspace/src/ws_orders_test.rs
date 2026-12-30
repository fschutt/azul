//! The lock down on the sample servers, and the real way to a server as far as it goes without one.

use std::{path::PathBuf, sync::Mutex};

use azworkspace_core::{
    admin_model,
    key_store::MemoryKeyStore,
    limits::Limits,
    secret_stores::Zeroizing,
    server_orders::{
        ports::Stays,
        signers::{Entry, Keys, LastOrder, PublicKey, Role},
        Number, Protocol, ServerId, Tried,
    },
    signed_doc::SIGNING_KEY_NAME,
    ssh::{Command, HostKey, Output, Reached},
    ssh_keys::generate_in_store,
};
use azul_crypto::sig::{default_suite, sig_keygen};

use super::*;
use crate::{
    ws::Services,
    ws_fakes::{SampleDoor, SampleKeyring},
};

/// The window of the sample, with a key for its first server.
fn window(services: Services) -> (Ws, Id) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), services, None);
    ws.workspace.servers[0].key = Some(generate_in_store(&MemoryKeyStore::new(), "k").unwrap());
    let id = ws.workspace.servers[0].id.clone();
    (ws, id)
}

fn job(out: &mut Vec<Effect>) -> Option<LockJob> {
    out.drain(..).find_map(|effect| match effect {
        Effect::Job(job) => match *job {
            WsJob::Ssh(job) => match *job {
                SshJob::Key(job) => match *job {
                    KeyJob::Lock(job) => Some(*job),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        _ => None,
    })
}

/// A press, and the work that it starts, to its end.
fn press(ws: &mut Ws, act: LockAct) {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    let job = job(&mut out).expect("work starts");
    let next = apply(ws, run(job));
    assert!(next.save, "what the server is known by now is written down");
}

/// What a server says when these two computers may give orders to it and the window runs on the first.
pub(crate) fn signers(own: Role, other: Role) -> Signers {
    let entry = |name: &str, role| Entry { name: name.into(), role, key: PublicKey::of(&sig_keygen(default_suite(false), &mut OsRng).unwrap().0) };
    let entries = vec![entry("Anna, laptop", own), entry("Clara, tower", other)];
    let own = entries[0].key.print();
    Signers::new(Keys::try_from(entries).unwrap(), own, LastOrder::None)
}

pub(crate) fn says(signers: Signers, program: Has) -> Says {
    Says { signers, program, disk: Disk::AsBefore }
}

/// Locks a sample server down. Mail, HTTPS and SSH stay open.
pub(crate) fn locked(ws: &mut Ws, id: &str) {
    press(ws, LockAct::Bring(id.to_string()));
    press(ws, LockAct::Down(id.to_string()));
    ws.notice = None;
}

/// Opens these ports, as after an install.
fn open(ws: &mut Ws, id: &str, ports: &BTreeSet<Port>) -> Next {
    let mut out = vec![Effect::Job(Box::new(open_for(ws, id, ports.clone()).expect("the server takes orders")))];
    apply(ws, run(job(&mut out).expect("work for the lock")))
}

fn step(ws: &Ws) -> &Step {
    &ws.ssh_ui.lock.as_ref().expect("a sheet").step
}

const fn tcp(number: u16) -> Port {
    Port { protocol: Protocol::Tcp, number }
}

#[test]
fn a_server_is_locked_down_with_the_ports_that_were_ticked() {
    let (mut ws, id) = window(Services::sample());
    let mut out = Vec::new();
    reduce(&mut ws, LockAct::Ask(id.clone()), &mut out);
    assert!(job(&mut out).is_none() && *step(&ws) == Step::MayBring, "nothing goes to the server before a person said yes");
    assert_eq!(ws.workspace.servers[0].orders, TakesOrders::NotYet);

    press(&mut ws, LockAct::Bring(id.clone()));
    let Step::Choose { rows, .. } = step(&ws) else { panic!("{:?}", step(&ws)) };
    assert_eq!(ticked(rows), BTreeSet::from([tcp(25), tcp(443), tcp(465), tcp(993)]), "the database is not among them");
    assert!(matches!(ws.workspace.servers[0].orders, TakesOrders::Yes { lock: Lock::Open, .. }));

    for port in [tcp(25), tcp(5432)] {
        reduce(&mut ws, LockAct::Turn(port), &mut out);
    }
    // another server's button does nothing with these ticks
    reduce(&mut ws, LockAct::Down("srv-other".to_string()), &mut out);
    assert!(job(&mut out).is_none());
    press(&mut ws, LockAct::Down(id.clone()));
    assert!(ws.sheet == Sheet::None && ws.ssh_ui.lock.is_none());
    let said = ws.notice.as_ref().expect("a sentence");
    assert_eq!((said.key.as_str(), said.get("ports")), ("azworkspace-lock-done", Some("22, 443, 465, 993, 5432")));
    let server = &ws.workspace.servers[0];
    assert!(matches!(server.orders, TakesOrders::Yes { lock: Lock::Down { .. }, .. }));
    assert_eq!(server.history[0].went, Went::Well);

    // the next time the program is there, and the ticks are what is open
    press(&mut ws, LockAct::Ask(id));
    let Step::Choose { rows, .. } = step(&ws) else { panic!("{:?}", step(&ws)) };
    assert_eq!(ticked(rows), BTreeSet::from([tcp(443), tcp(465), tcp(993), tcp(5432)]));
    assert!(rows.iter().any(|row| row.port == tcp(25) && row.stays == Stays::Shut));
}

#[test]
fn a_server_that_refuses_says_why_on_the_sheet_or_at_the_foot() {
    let words = Words::new("azworkspace-orders-busy").arg("host", "h");
    let (mut ws, id) = window(Services { door: Arc::new(SampleDoor::refusing(words.clone())), ..Services::sample() });
    press(&mut ws, LockAct::Bring(id.clone()));
    assert_eq!(*step(&ws), Step::Not(words.clone()));
    assert_eq!(ws.workspace.servers[0].orders, TakesOrders::NotYet);

    // the sheet was closed while the work went on: it does not come back
    let mut out = Vec::new();
    reduce(&mut ws, LockAct::Bring(id), &mut out);
    let answer = run(job(&mut out).expect("work starts"));
    ws.sheet = Sheet::None;
    ws.notice = None;
    let _next = apply(&mut ws, answer);
    assert!(ws.sheet == Sheet::None && ws.ssh_ui.lock.is_none());
    assert_eq!(ws.notice, Some(words));
}

#[test]
fn the_install_that_was_pressed_first_follows_the_lock_down() {
    let names = |next: &Next| next.jobs.iter().map(WsJob::name).collect::<Vec<_>>();
    // the last press, and what follows it. `leave`: the person closes the sheet while the server is locked down
    let down = |ws: &mut Ws, id: &str, leave: bool| {
        let mut out = Vec::new();
        reduce(ws, LockAct::Down(id.to_string()), &mut out);
        let job = job(&mut out).expect("work starts");
        if leave {
            ws.sheet = Sheet::None;
        }
        names(&apply(ws, run(job)))
    };
    for leave in [false, true] {
        let (mut ws, id) = window(Services::sample());
        before_mail(&mut ws, id.clone(), &mut Vec::new());
        assert_eq!(*step(&ws), Step::MayBring);
        press(&mut ws, LockAct::Bring(id.clone()));
        assert_eq!(down(&mut ws, &id, leave), ["install"]);
    }

    // a sheet that was left at the question is forgotten, and "Lock down" later installs nothing
    let (mut ws, id) = window(Services::sample());
    before_mail(&mut ws, id.clone(), &mut Vec::new());
    ws.sheet = Sheet::None;
    reduce(&mut ws, LockAct::Ask(id.clone()), &mut Vec::new());
    press(&mut ws, LockAct::Bring(id.clone()));
    assert_eq!(down(&mut ws, &id, false), Vec::<&str>::new());
}

/// "Try again" on the sheet goes on with what it was opened for.
#[test]
fn an_install_waits_until_the_server_is_locked_down() {
    let words = Words::new("azworkspace-orders-busy").arg("host", "h");
    let (mut ws, id) = window(Services { door: Arc::new(SampleDoor::refusing(words)), ..Services::sample() });
    before_mail(&mut ws, id.clone(), &mut Vec::new());
    press(&mut ws, LockAct::Bring(id.clone()));
    assert!(matches!(step(&ws), Step::Not(_)));
    reduce(&mut ws, LockAct::Ask(id.clone()), &mut Vec::new());
    assert_eq!(ws.ssh_ui.lock, Some(LockUi { server: id, step: Step::MayBring, then: Then::Mail }));
}

#[test]
fn a_program_that_comes_after_the_lock_down_gets_its_ports() {
    let web = BTreeSet::from([tcp(80), tcp(443)]);
    let (mut ws, id) = window(Services::sample());
    assert!(open_for(&ws, &id, web.clone()).is_none(), "a server without the program has no firewall of ours");
    locked(&mut ws, &id);
    // the lines of the next lock down were on the screen before the port opened
    press(&mut ws, LockAct::Ask(id.clone()));
    let next = open(&mut ws, &id, &web);
    assert!(next.save);
    assert_eq!(next.jobs.iter().map(WsJob::name).collect::<Vec<_>>(), ["health"], "the lines of the mail server say which ports are closed");
    let said = ws.notice.clone().expect("a sentence");
    assert_eq!((said.key.as_str(), said.get("ports")), ("azworkspace-lock-opened", Some("80, 443")));
    let line = &ws.workspace.servers[0].history[0];
    assert_eq!((line.went, &line.words), (Went::Well, &said));
    let Step::Choose { rows, .. } = step(&ws) else { panic!("{:?}", step(&ws)) };
    assert_eq!(ticked(rows), BTreeSet::from([tcp(25), tcp(80), tcp(443), tcp(465), tcp(993)]));
}

#[test]
fn a_lock_down_that_somebody_took_back_is_told() {
    let (mut ws, id) = window(Services::sample());
    let known = Known { server: ServerId([7; 32]), last: Number::new(3), changed: Number::NONE };
    ws.workspace.servers[0].orders = TakesOrders::Yes { known, lock: Lock::Down { at: 1 }, opens: KeyOpens::Shell };
    let ports = BTreeSet::from([tcp(443)]);
    let _next = open(&mut ws, &id, &ports);
    assert!(matches!(ws.workspace.servers[0].orders, TakesOrders::Yes { lock: Lock::Open, .. }));
    assert_eq!(ws.notice.take().map(|words| words.key), Some("azworkspace-lock-gone".to_string()));
    // now it is known, and the next install says nothing about it
    let _next = open(&mut ws, &id, &ports);
    assert_eq!(ws.notice, None);
}

#[test]
fn what_is_said_about_ports_begins_with_the_worst() {
    let wanted = BTreeSet::from([tcp(25), tcp(80), tcp(443)]);
    let said = |was, result| -> Vec<String> {
        let lines = opened_lines("mx", &wanted, was, result);
        lines.iter().map(|(went, words)| format!("{went:?} {} {}", words.key.trim_start_matches("azworkspace-"), words.get("ports").unwrap_or("-"))).collect()
    };
    let down = Lock::Down { at: 1 };
    let busy = || Words::new("azworkspace-orders-busy");
    let none = || Seen::Known(BTreeSet::new());
    let tried = |open: &[u16], silent: &[u16], others, rest| {
        let ports = |numbers: &[u16]| numbers.iter().copied().map(tcp).collect();
        Ok(Opened::Tried(Tried { open: ports(open), silent: ports(silent), others, rest }))
    };
    let all = [25, 80, 443];
    assert_eq!(said(down, tried(&all, &[], none(), Ok(()))), ["Well lock-opened 25, 80, 443"]);
    assert_eq!(said(down, tried(&all, &[], Seen::Known(BTreeSet::from([OtherFirewall::Ufw])), Ok(()))), ["Well lock-opened-other 25, 80, 443"]);
    assert_eq!(said(down, tried(&all, &[], Seen::NotKnown, Ok(()))), ["Well lock-opened-not-known 25, 80, 443"]);
    assert_eq!(said(down, tried(&[25], &[80], none(), Err(busy()))), ["Wrong lock-still-shut 443", "Wrong orders-busy -", "Wrong lock-silent 80", "Well lock-opened 25"]);
    assert_eq!(said(down, Err(busy())), ["Wrong lock-still-shut 25, 80, 443", "Wrong orders-busy -"]);
    // nobody knows of anything that keeps the ports closed
    assert_eq!(said(Lock::Open, Err(busy())), ["Wrong orders-busy -"]);
}

/// Without this the new machine at the new address would count as locked down.
#[test]
fn an_answer_about_an_address_of_before_is_not_kept() {
    let (mut ws, id) = window(Services::sample());
    let mut out = Vec::new();
    reduce(&mut ws, LockAct::Bring(id), &mut out);
    let answer = run(job(&mut out).expect("work starts"));
    ws.workspace.servers[0].host = "203.0.113.99".to_string();
    let _next = apply(&mut ws, answer);
    assert_eq!(ws.workspace.servers[0].orders, TakesOrders::NotYet);
    assert!(matches!(step(&ws), Step::Not(words) if words.key == "azworkspace-lock-other-server"));
}

#[test]
fn the_highest_number_of_a_server_stays() {
    let record = |server: u8, last: u64, lock, opens| TakesOrders::Yes { known: Known { server: ServerId([server; 32]), last: Number::new(last), changed: Number::NONE }, lock, opens };
    let yes = |server, last, lock| record(server, last, lock, KeyOpens::Shell);
    let (down, before) = (Lock::Down { at: 1 }, yes(1, 6, Lock::Open));
    assert_eq!(newer(before, yes(1, 9, Lock::Open), yes(1, 7, down)), yes(1, 9, down));
    assert_eq!(newer(before, yes(1, 7, Lock::Open), yes(1, 9, down)), yes(1, 9, down));
    // a look that began before the lock down ends after it, with the record from before
    let locked = record(1, 8, down, KeyOpens::OnlyOrders);
    assert_eq!(newer(before, locked, yes(1, 9, Lock::Open)), record(1, 9, down, KeyOpens::OnlyOrders));
    // a look that saw the lock and then saw it gone says something new
    assert_eq!(newer(locked, locked, record(1, 9, Lock::Open, KeyOpens::OnlyOrders)), record(1, 9, Lock::Open, KeyOpens::OnlyOrders));
    // the server was set up anew, and counts from the start
    assert_eq!(newer(before, locked, yes(2, 1, Lock::Open)), yes(2, 1, Lock::Open));
    assert_eq!(newer(before, yes(1, 9, down), TakesOrders::NotYet), yes(1, 9, down));
    assert_eq!(newer(TakesOrders::NotYet, TakesOrders::NotYet, yes(1, 1, Lock::Open)), yes(1, 1, Lock::Open));
}

/// The sample window as an owner, whose first server has no program that a script installs.
fn owner(door: Arc<SampleDoor>) -> (Ws, Id) {
    let (mut ws, id) = window(Services { door, ..Services::sample() });
    ws.workspace.server_mut(&id).unwrap().user = "root".to_string();
    ws.ssh_ui.signers.insert(id.clone(), signers(Role::Owner, Role::Admin));
    (ws, id)
}

fn told_about_the_key(door: &SampleDoor) -> Vec<&'static str> {
    door.ssh_keys().iter().map(|(what, ..)| *what).collect()
}

#[test]
fn after_a_lock_down_the_key_opens_only_orders() {
    let door = Arc::new(SampleDoor::default());
    let (mut ws, id) = owner(door.clone());
    press(&mut ws, LockAct::Bring(id.clone()));
    let mut out = Vec::new();
    reduce(&mut ws, LockAct::Down(id.clone()), &mut out);
    let next = apply(&mut ws, run(job(&mut out).expect("work starts")));
    assert_eq!(opens_noted(&ws, &id), KeyOpens::Shell);
    let mut follows: Vec<Effect> = next.jobs.into_iter().map(|job| Effect::Job(Box::new(job))).collect();
    let _next = apply(&mut ws, run(job(&mut follows).expect("the key is next")));
    assert_eq!((opens_noted(&ws, &id), told_about_the_key(&door)), (KeyOpens::OnlyOrders, vec!["opens only orders"]));
    assert_eq!(ws.notice.as_ref().unwrap().key, "azworkspace-lock-done", "the ports are what the person asked about");
    assert_eq!(ws.workspace.servers[0].history[0].words.key, "azworkspace-lock-scripts-off");

    // the person takes it back, and the next lock down does it again
    press(&mut ws, LockAct::KeyOpens { server: id.clone(), opens: Opens::Shell });
    assert_eq!((opens_noted(&ws, &id), ws.notice.take().unwrap().key.as_str()), (KeyOpens::Shell, "azworkspace-lock-scripts-on"));
}

#[test]
fn a_key_that_something_still_needs_keeps_its_shell() {
    let door = || Arc::new(SampleDoor::default());
    let without = |change: &dyn Fn(&mut Ws, &str)| {
        let (mut ws, id) = owner(door());
        locked(&mut ws, &id);
        assert!(runs_without_scripts(&ws, &id));
        change(&mut ws, &id);
        runs_without_scripts(&ws, &id)
    };
    assert!(!without(&|ws, id| ws.workspace.note_program(id, Program::Azci, "ci", "1.0.0", 1)), "the CI is updated by scripts");
    assert!(!without(&|ws, id| ws.workspace.server_mut(id).unwrap().key.as_mut().unwrap().generated = false), "a person uses this key elsewhere");
    assert!(!without(&|ws, id| ws.workspace.server_mut(id).unwrap().user = "deploy".to_string()));
    assert!(!without(&|ws, id| _ = ws.ssh_ui.signers.insert(id.to_string(), signers(Role::Admin, Role::Owner))), "only an owner gets the shell back");
    assert!(!without(&|ws, id| {
        let orders = ws.workspace.server(id).unwrap().orders;
        ws.workspace.server_mut(id).unwrap().orders = with_lock(orders, |_| Lock::Open);
    }));
}

/// The app ended while a script was at work. The key of this computer goes on opening a shell on the server, and nobody asked for that.
#[test]
fn a_shell_that_a_script_left_open_is_closed_at_the_next_look() {
    let door = Arc::new(SampleDoor::default());
    let (mut ws, id) = owner(door.clone());
    locked(&mut ws, &id);
    press(&mut ws, LockAct::KeyOpens { server: id.clone(), opens: Opens::OnlyOrders });
    ws.notice = None;
    let way = Way::to(&ws, &id).unwrap();
    let mut out = Vec::new();
    way.note_script(&mut ws, &mut out);
    assert_eq!((opens_noted(&ws, &id), out), (KeyOpens::ShellForAScript, vec![Effect::Save]), "it is written down with the start of the script");
    for looks in [Looks::Person, Looks::App] {
        assert!(close_left_shell(&mut ws, &id, looks).is_none(), "nobody closes the shell under a script");
    }

    // the app starts again with what it saved
    ws.ssh_ui.shells.clear();
    let close = |ws: &mut Ws, looks| close_left_shell(ws, &id, looks).and_then(|work| job(&mut vec![Effect::Job(Box::new(work))]));
    // a person pressed "Install" in the first minute, and the install has asked for a shell
    ws.running = 1;
    assert!(close(&mut ws, Looks::App).is_none(), "the app closes no shell under an install");
    ws.running = 0;
    // the person signs out before the work begins: it counts as not tried
    let dropped = close(&mut ws, Looks::App).expect("the look closes it");
    ws.ssh_ui.never_began(&KeyJob::Lock(Box::new(dropped)));
    let work = close(&mut ws, Looks::App).expect("the look closes it");
    let _next = apply(&mut ws, run(work));
    assert_eq!((opens_noted(&ws, &id), told_about_the_key(&door).last()), (KeyOpens::OnlyOrders, Some(&"opens only orders")));
    assert_eq!(ws.notice, None, "the person asked for nothing");
    assert!(close(&mut ws, Looks::Person).is_none());

    // a server that refuses is asked once by the app, and again when a person looks
    ws.workspace.server_mut(&id).unwrap().orders = with_opens(ws.workspace.server(&id).unwrap().orders, KeyOpens::ShellForAScript);
    ws.ssh_ui.shells.clear();
    ws.services.door = Arc::new(SampleDoor::refusing(Words::new("azworkspace-orders-no-answer")));
    let work = close(&mut ws, Looks::App).expect("the first try");
    let _next = apply(&mut ws, run(work));
    assert_eq!(opens_noted(&ws, &id), KeyOpens::ShellForAScript);
    assert!(close(&mut ws, Looks::App).is_none() && close(&mut ws, Looks::Person).is_some());
}

/// Neither a sheet of an install nor "Adopt" takes the shell of a script for one that stays.
#[test]
fn what_needs_a_shell_for_longer_opens_it_again() {
    let door = Arc::new(SampleDoor::default());
    let (mut ws, id) = owner(door.clone());
    locked(&mut ws, &id);
    let orders = ws.workspace.server(&id).unwrap().orders;
    ws.workspace.server_mut(&id).unwrap().orders = with_opens(orders, KeyOpens::ShellForAScript);
    let mut out = Vec::new();
    with_scripts(&mut ws, &id, Then::Nothing, &mut out);
    let _next = apply(&mut ws, run(job(&mut out).expect("the key is first")));
    assert_eq!((opens_noted(&ws, &id), told_about_the_key(&door)), (KeyOpens::Shell, vec!["opens a shell"]));
}

#[test]
fn a_script_gets_its_shell_only_while_it_runs() {
    let door = Arc::new(SampleDoor::default());
    let (mut ws, id) = owner(door.clone());
    locked(&mut ws, &id);
    press(&mut ws, LockAct::KeyOpens { server: id.clone(), opens: Opens::OnlyOrders });
    let way = Way::to(&ws, &id).unwrap();
    let during = way.script(|_, _| Ok(told_about_the_key(&door))).unwrap();
    assert_eq!(during, ["opens only orders", "opens a shell"]);
    assert_eq!(way.script(|_, _| Err::<(), _>(Words::new("x"))).unwrap_err().key, "x");
    assert_eq!(told_about_the_key(&door).last(), Some(&"opens only orders"), "also after a script that failed");
    keep_all(&mut ws, way.heard());
    assert_eq!(opens_noted(&ws, &id), KeyOpens::OnlyOrders);

    // a server that does not open the shell gets no script
    ws.services.door = Arc::new(SampleDoor::refusing(Words::new("azworkspace-orders-only-owner")));
    let refused: Outcome<()> = Way::to(&ws, &id).unwrap().script(|_, _| panic!("a script was sent"));
    assert_eq!(refused.unwrap_err().key, "azworkspace-orders-only-owner");
}

#[test]
fn a_server_counts_as_locked_down_only_while_all_of_it_holds() {
    let around = |firewall, sign_in| Around { listens: Seen::NotKnown, sign_in, firewall, others: Seen::NotKnown, updates: Seen::NotKnown, restart: Seen::NotKnown };
    let open = BTreeSet::from([tcp(22)]);
    let on = Firewall::On { open: open.clone() };
    let key_only = Seen::Known(SignIn::KeyOnly);
    assert_eq!(lock_of(&around(on.clone(), key_only.clone()), Lock::Open, 7), Lock::Down { at: 7 });
    assert_eq!(lock_of(&around(on.clone(), key_only.clone()), Lock::Down { at: 3 }, 7), Lock::Down { at: 3 });
    let was = Lock::Down { at: 3 };
    for sign_in in [Seen::Known(SignIn::Password), Seen::NotKnown] {
        assert_eq!(lock_of(&around(on.clone(), sign_in), was, 7), Lock::Open);
    }
    for firewall in [Firewall::None, Firewall::Off { open: open.clone() }, Firewall::Differs { open }, Firewall::NotKnown] {
        assert_eq!(lock_of(&around(firewall, key_only.clone()), was, 7), Lock::Open);
    }
}

/// A server that says what it is, and takes nothing.
#[derive(Default)]
struct Linux(Mutex<Vec<Command>>);

impl SshTransport for Linux {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        panic!("a script was sent")
    }

    fn start(&self, _target: &Target, command: Command, _input: Zeroizing<Vec<u8>>, _timeout: Duration) -> Reached<Words> {
        self.0.lock().unwrap().push(command);
        Reached::Ran { code: 0, printed: b"Linux x86_64\n".to_vec() }
    }
}

#[test]
fn a_key_that_a_server_takes_is_kept_and_goes_with_a_press_of_an_owner() {
    let (mut ws, id) = window(Services::sample());
    let (of, at) = place_of(&ws, &id).unwrap();
    let seen = signers(Role::Owner, Role::Admin);
    let clara = seen.unknown().next().unwrap().key.print();
    // what one piece of work heard stays when the next one heard nothing
    let told = |met| Told { of: of.clone(), orders: at.orders, met };
    keep_all(&mut ws, vec![told(Met::Said(says(seen.clone(), Has::Newest))), told(Met::Not)]);
    assert_eq!(ws.ssh_ui.signers.get(&id), Some(&seen));
    press(&mut ws, LockAct::TakeOut { server: id.clone(), key: clara });
    assert_eq!(ws.ssh_ui.signers[&id].unknown().count(), 0);
    assert_eq!(ws.notice.take().unwrap(), Words::new("azworkspace-signers-out").arg("name", "Clara, tower").arg("server", &ws.workspace.servers[0].name));

    // a refusal leaves the warning where it is
    let refusing = SampleDoor::refusing(Words::new("azworkspace-orders-only-owner"));
    let (mut ws, id) = window(Services { door: Arc::new(refusing), ..Services::sample() });
    ws.ssh_ui.signers.insert(id.clone(), seen);
    press(&mut ws, LockAct::TakeOut { server: id.clone(), key: clara });
    assert_eq!(ws.ssh_ui.signers[&id].unknown().count(), 1);
    assert_eq!(ws.notice.take().unwrap(), Words::new("azworkspace-orders-only-owner"));
}

/// Work that brings a program knows why the server kept the old one, and the look of the minute after it does not.
#[test]
fn the_reason_for_an_old_program_stays_until_there_is_another_version() {
    let (mut ws, id) = window(Services::sample());
    let (of, at) = place_of(&ws, &id).unwrap();
    let old = |version: &str| Words::new("azworkspace-orders-old-program").arg("host", "web").arg("version", version);
    let why = || Words::new("azworkspace-orders-file-older").arg("host", "web");
    let mut kept = |program| {
        keep_all(&mut ws, vec![Told { of: of.clone(), orders: at.orders, met: Met::Said(says(signers(Role::Owner, Role::Admin), program)) }]);
        ws.ssh_ui.old_programs.get(&id).cloned()
    };
    assert_eq!(kept(Has::StillOld { says: old("0.1.0") }), Some(vec![old("0.1.0")]));
    assert_eq!(kept(Has::Old { says: old("0.1.0"), why: why() }), Some(vec![old("0.1.0"), why()]));
    assert_eq!(kept(Has::StillOld { says: old("0.1.0") }), Some(vec![old("0.1.0"), why()]));
    assert_eq!(kept(Has::StillOld { says: old("0.1.1") }), Some(vec![old("0.1.1")]));
    assert_eq!(kept(Has::Newest), None);
}

/// The server says it only once, so the line about it is saved also after a look that learned nothing else.
#[test]
fn an_old_copy_of_the_disk_is_a_line_of_the_server() {
    let (mut ws, id) = window(Services::sample());
    let (of, at) = place_of(&ws, &id).unwrap();
    let there = signers(Role::Owner, Role::Admin);
    let told = |disk| vec![Told { of: of.clone(), orders: at.orders, met: Met::Said(Says { disk, ..says(there.clone(), Has::Newest) }) }];
    let _first = keep_looked(&mut ws, told(Disk::AsBefore));
    assert_eq!(keep_looked(&mut ws, told(Disk::AsBefore)), Learned::Numbers);
    assert_eq!(keep_looked(&mut ws, told(Disk::OlderCopy)), Learned::More);
    let server = ws.workspace.server(&id).unwrap();
    assert_eq!((server.history[0].words.key.as_str(), server.history[0].words.get("server")), ("azworkspace-orders-set-back", Some(server.name.as_str())));
    assert_eq!(ws.notice.as_ref().unwrap().key, "azworkspace-orders-set-back");
}

/// When Anna leaves, the app of another administrator reads in the book that the key is hers, and takes it out of the list of the server.
#[test]
fn a_look_notes_whose_the_key_of_this_computer_is() {
    let (mut ws, id) = window(Services::sample());
    let (of, at) = place_of(&ws, &id).unwrap();
    let told = |signers: &Signers| vec![Told { of: of.clone(), orders: at.orders, met: Met::Said(says(signers.clone(), Has::Newest)) }];
    let held = |ws: &Ws| ws.workspace.access.holdings.iter().map(|held| (held.person.clone(), held.item.clone())).collect::<Vec<_>>();
    let (me, there) = (ws.actor(), signers(Role::Owner, Role::Admin));
    let _first = keep_looked(&mut ws, told(&there));
    assert_eq!(held(&ws), [(me.clone(), ways_in::item_of(there.own().unwrap()))], "the key of Clara stays with nobody until a person says whose it is");
    assert_eq!(keep_looked(&mut ws, told(&there)), Learned::Numbers);
    // a new key of this computer took the place of the old one, and the file of the workspace is written
    let new = signers(Role::Owner, Role::Admin);
    assert_eq!(keep_looked(&mut ws, told(&new)), Learned::More);
    assert_eq!(held(&ws), [(me, ways_in::item_of(new.own().unwrap()))]);
}

#[test]
fn a_server_that_knows_a_key_gets_no_order_with_a_new_one() {
    let (server, keyring) = (Arc::new(Linux::default()), Arc::new(SampleKeyring::default()));
    let door = RealDoor { keyring: keyring.clone(), home: None };
    let target = Target { host: "203.0.113.8".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: PathBuf::new() };
    let known = Known { server: ServerId([5; 32]), last: Number::new(7), changed: Number::NONE };
    let orders = TakesOrders::Yes { known, lock: Lock::Open, opens: KeyOpens::Shell };
    let mut at = Place { ssh: server.clone(), target, orders, own: String::new(), person: "Anna".to_string(), new_key: NewKey::TakesOver };
    let came = door.look(&at);
    assert_eq!((came.orders, came.result.unwrap_err().key.as_str()), (orders, "azworkspace-orders-no-key"));
    assert!(server.0.lock().unwrap().is_empty() && keyring.get(SIGNING_KEY_NAME).unwrap().is_none(), "nothing was sent, and no key was made");

    // the first server of a workspace: the key is made, and without a program nothing is copied
    at.orders = TakesOrders::NotYet;
    let came = door.look(&at);
    assert_eq!((came.orders, came.result.unwrap_err().key.as_str()), (TakesOrders::NotYet, "azworkspace-orders-no-program"));
    assert!(keyring.get(SIGNING_KEY_NAME).unwrap().is_some());
    assert_eq!(server.0.lock().unwrap().len(), 1, "it was asked what it is, and no more");
}
