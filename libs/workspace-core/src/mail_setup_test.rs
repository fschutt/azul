use std::{collections::BTreeSet, sync::Mutex};

use azul_crypto::hash::{hash, HashAlg};
use azul_storage::transport::{ExpectedBody, HttpCall, HttpReply};

use super::*;
use crate::{
    limits::Limits,
    mail_setup_fake::{Newer, SampleMail, OLD},
    server_orders::{program::Trouble, Listener as Listens, Tried},
    stalwart_approved::Approved,
    stalwart_files::ReleaseFile,
    stalwart_plan::Release,
};

const NOW: i64 = 1_798_700_000;
pub(crate) const FILE: &[u8] = b"the archive";

/// A server with the firewall of a lock down.
pub(crate) struct Server {
    pub(crate) mail: SampleMail,
    open: Mutex<BTreeSet<Port>>,
    /// Ports at which nothing listens, whatever is told.
    silent: BTreeSet<Port>,
}

impl Server {
    pub(crate) fn new(mail: SampleMail) -> Server {
        Server { mail, open: Mutex::new(BTreeSet::new()), silent: BTreeSet::new() }
    }
}

impl MailOrders for Server {
    fn mail(&self, order: Order, file: &[u8]) -> Outcome<Done> {
        match &order {
            Order::Bring { sha384, bytes, .. } => assert_eq!((*sha384, *bytes, file), (Digest::of(FILE), FILE.len() as u64, FILE)),
            _ => assert_eq!(file, b"", "{order:?}"),
        }
        self.mail.give(&order)
    }

    fn around(&self) -> Outcome<Around> {
        Ok(Around {
            listens: Seen::Known(vec![Listens { port: Port { protocol: Protocol::Tcp, number: 22 }, program: Seen::Known("sshd".to_string()) }]),
            sign_in: Seen::NotKnown,
            firewall: Firewall::On { open: self.open.lock().unwrap().clone() },
            others: Seen::NotKnown,
            updates: Seen::NotKnown,
            restart: Seen::NotKnown,
        })
    }

    fn open(&self, ports: &BTreeSet<Port>) -> Outcome<Opened> {
        let open: BTreeSet<Port> = ports.difference(&self.silent).copied().collect();
        self.open.lock().unwrap().extend(&open);
        Ok(Opened::Tried(Tried { open, silent: ports & &self.silent, others: Seen::NotKnown, rest: Ok(()) }))
    }
}

/// The addresses that were asked, and what each gives.
pub(crate) struct Files {
    asked: Mutex<Vec<String>>,
    has: fn(&str) -> Option<&'static [u8]>,
}

pub(crate) fn files(has: fn(&str) -> Option<&'static [u8]>) -> Files {
    Files { asked: Mutex::new(Vec::new()), has }
}

impl Transport for Files {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        assert_eq!(call.limits.answer, ExpectedBody::Stream { max: FILE.len() as u64 });
        match (self.has)(&call.url) {
            Some(body) => Ok(HttpReply { status: 200, headers: Vec::new(), body: body.to_vec() }),
            None => Err("no connection".to_string()),
        }
    }
}

/// The version of this app, whose file has two addresses.
pub(crate) fn spec() -> Spec {
    let sha256 = hash(HashAlg::Sha256, FILE).bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let mut file = ReleaseFile::published("v1.4.0", "x86_64-unknown-linux-musl", &sha256, FILE.len() as u64);
    file.addresses = vec!["https://one.example/file".to_string(), "https://two.example/file".to_string()];
    let approved = Approved { release: Release { stalwart: "v1.4.0".to_string() }, files: vec![file], ..Approved::default() };
    Spec::approved("example.org", &approved, &Limits::default()).unwrap()
}

type Ran = (Outcome<SetUp>, Vec<(StepId, Event)>, Install);

fn set_up(server: &Server, files: &Files, mut install: Install) -> Ran {
    let host = look_at_host(server).unwrap();
    let mut events = Vec::new();
    let mail = MailServer { orders: server, http: files, spec: &spec() };
    let result = mail.set_up(&host, NOW, &mut install, &mut |step, event| events.push((step, event.clone())));
    (result, events, install)
}

fn done(events: &[(StepId, Event)]) -> Vec<(StepId, StepState)> {
    events.iter().filter_map(|(step, event)| if let Event::Done(state) = event { Some((*step, *state)) } else { None }).collect()
}

/// The orders that change something.
fn changes(server: &Server) -> Vec<&'static str> {
    server.mail.orders().iter().filter(|order| !matches!(order, Order::Look { .. } | Order::LookAtMachine)).map(Order::word).collect()
}

#[test]
fn a_new_server_gets_its_mail_server_and_a_second_run_changes_nothing() {
    use StepState::{Changed, Unchanged};
    let server = Server::new(SampleMail::missing());
    let from_the_second = files(|address| (address == "https://two.example/file").then_some(FILE));
    let (result, events, install) = set_up(&server, &from_the_second, Install::default());
    let made = result.unwrap();
    assert_eq!((made.installed.version.to_string().as_str(), made.installed.keys.len(), made.drift), ("1.4.0", 2, Vec::new()));
    let steps = [(StepId::Download, Changed), (StepId::Service, Changed), (StepId::Configure, Changed), (StepId::Firewall, Changed), (StepId::Verify, Unchanged)];
    assert_eq!(done(&events), steps);
    assert_eq!(changes(&server), ["mail-bring", "mail-set-up"]);
    assert_eq!(*from_the_second.asked.lock().unwrap(), ["https://one.example/file", "https://two.example/file"]);
    assert_eq!(install.version.as_deref(), Some("1.4.0"));

    let nothing = files(|_| None);
    let (result, events, _) = set_up(&server, &nothing, install);
    assert!(result.is_ok() && done(&events).iter().all(|(_, state)| *state == Unchanged), "{events:?}");
    assert_eq!(changes(&server).len(), 2);
}

/// The copy takes hours with much mail. The set-up ends and says so, and a later one goes on.
#[test]
fn older_mail_is_copied_before_the_mail_server_is_set_up() {
    let server = Server::new(SampleMail::with_older_mail(OLD));
    server.mail.turns_out(Newer::Worse(BTreeSet::new()));
    let run = |install: Install| {
        let (result, events, install) = set_up(&server, &files(|_| Some(FILE)), install);
        (result.map_err(|words| words.key), events, install)
    };
    let (result, events, install) = run(Install::default());
    let copies = Words::new("azworkspace-mail-setup-copies");
    assert_eq!((result, install.status(StepId::Service)), (Err(copies.key.clone()), &StepStatus::Failed(copies.clone())));
    assert_eq!(events.last(), Some(&(StepId::Service, Event::Failed(copies.clone()))));
    assert_eq!(changes(&server), ["mail-bring", "mail-set-up"]);

    // it copies still: no order goes to the server
    let (result, _, install) = run(install);
    assert_eq!((result, changes(&server).len()), (Err(copies.key.clone()), 2));
    // it did not work. That is said, and the server tries again
    let (result, _, install) = run(install);
    assert_eq!((result, changes(&server).len()), (Err("azworkspace-mail-setup-copies-again".to_string()), 3));
    server.mail.turns_out(Newer::Good);
    let (result, _, install) = run(install);
    assert_eq!(result, Err(copies.key));
    let (result, ..) = run(install);
    assert_eq!(result.unwrap().installed.version.to_string(), "1.4.0");
    assert_eq!(changes(&server), ["mail-bring", "mail-set-up", "mail-set-up", "mail-set-up"]);
}

#[test]
fn a_file_with_another_hash_never_goes_to_the_server() {
    let cases: [(fn(&str) -> Option<&'static [u8]>, &str); 2] = [(|_| Some(b"another one"), "azworkspace-install-checksum"), (|_| None, "azworkspace-install-download")];
    for (has, key) in cases {
        let server = Server::new(SampleMail::missing());
        let (result, events, install) = set_up(&server, &files(has), Install::default());
        let words = result.unwrap_err();
        assert_eq!(words.key, key);
        assert_eq!(install.status(StepId::Download), &StepStatus::Failed(words.clone()));
        assert_eq!(events.last(), Some(&(StepId::Download, Event::Failed(words))));
        assert!(changes(&server).is_empty());
    }
    // no hash is known for this processor
    let server = Server::new(SampleMail::missing());
    let mut without = spec();
    without.files.clear();
    let mail = MailServer { orders: &server, http: &files(|_| Some(FILE)), spec: &without };
    let words = mail.apply_step(StepId::Download).unwrap_err();
    assert_eq!(words.key, "azworkspace-install-not-checked");
}

#[test]
fn a_server_with_another_version_keeps_it() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    server.mail.change(|stand| stand.answers = Answers::No);
    let (result, ..) = set_up(&server, &files(|_| None), Install::default());
    assert_eq!(result.unwrap().installed.version, OLD);
    assert!(matches!(server.mail.orders().iter().find(|order| matches!(order, Order::SetUp { .. })), Some(Order::SetUp { version: OLD, .. })));
}

#[test]
fn what_somebody_changed_stays_until_a_person_restores_it() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    let changed = Difference { part: Part::Service, is: Is::Different };
    server.mail.change(|stand| stand.differs = vec![changed, Difference { part: Part::Listener(Listener::Smtp), is: Is::Missing }]);
    let (result, _, mut install) = set_up(&server, &files(|_| None), Install::default());
    let drift = result.unwrap().drift;
    let codes: Vec<&str> = drift.iter().flat_map(|(_, report)| &report.drift).map(String::as_str).collect();
    assert_eq!(codes, ["unit:/etc/systemd/system/stalwart.service", "listener:smtp"]);
    assert!(changes(&server).is_empty());
    assert_eq!(install.status(StepId::Service), &StepStatus::Pending);

    // "Keep"
    for (step, report) in &drift {
        install.accept_drift(*step, &report.drift);
    }
    let (result, _, install) = set_up(&server, &files(|_| None), install);
    assert!(result.unwrap().drift.is_empty() && changes(&server).is_empty());

    // the order that brings the settings back would write that file as well
    server.mail.change(|stand| stand.answers = Answers::No);
    let (result, ..) = set_up(&server, &files(|_| None), install);
    assert_eq!(result.unwrap_err().key, "azworkspace-mail-setup-differs");
    assert!(changes(&server).is_empty());

    // "Restore"
    let mail = MailServer { orders: &server, http: &files(|_| None), spec: &spec() };
    assert_eq!(mail.apply_step(StepId::Service), Ok(StepState::Changed));
    assert!(mail.check_all().unwrap().iter().all(|(_, report)| report.as_ref().unwrap().is_unchanged()));
}

#[test]
fn what_the_server_does_not_know_is_never_as_it_should_be() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    server.mail.change(|stand| {
        stand.brought = Seen::NotKnown;
        stand.differs = vec![Difference { part: Part::Environment, is: Is::NotKnown }];
    });
    let mail = MailServer { orders: &server, http: &files(|_| None), spec: &spec() };
    let looked = mail.check_all().unwrap();
    let keys: Vec<Result<&CheckReport, &str>> = looked.iter().map(|(_, report)| report.as_ref().map_err(|words| words.key.as_str())).collect();
    assert_eq!(keys[..2], [Err("azworkspace-check-no-answer"), Err("azworkspace-check-no-answer")]);
    assert!(keys[2].unwrap().is_unchanged());
    assert_eq!(keys[3].unwrap().missing.len(), MAIL_PORTS.len());
    let (result, ..) = set_up(&server, &files(|_| Some(FILE)), Install::default());
    assert_eq!(result.unwrap_err().key, "azworkspace-check-no-answer");
    assert!(changes(&server).is_empty());
}

#[test]
fn a_port_without_a_listener_is_said() {
    let smtp = Port { protocol: Protocol::Tcp, number: 25 };
    let server = Server { silent: BTreeSet::from([smtp]), ..Server::new(SampleMail::running(OLD, "example.org")) };
    let (result, ..) = set_up(&server, &files(|_| None), Install::default());
    let words = result.unwrap_err();
    assert_eq!((words.key.as_str(), words.get("ports")), ("azworkspace-mail-setup-port", Some("25")));
}

#[test]
fn a_mail_server_without_keys_is_not_ready() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    server.mail.change(|stand| stand.domains = Seen::Known(Vec::new()));
    let (result, _, install) = set_up(&server, &files(|_| None), Install::default());
    assert_eq!(result.unwrap_err().key, "azworkspace-install-no-keys");
    assert!(matches!(install.status(StepId::Verify), StepStatus::Failed(_)));
}

#[test]
fn the_look_at_a_host_reads_like_the_one_without_orders() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    let HostCheck { report, checks } = look_at_host(&server).unwrap();
    assert_eq!((report.arch.as_str(), report.ram_mb, report.disk_free_mb, report.ipv4.as_str()), ("x86_64", 4096, 61_440, "203.0.113.7"));
    assert_eq!((report.openssh.as_str(), report.installed.as_deref(), &report.listening), ("OpenSSH_10.0p1", Some("1.2.4"), &vec![(22, "sshd".to_string())]));
    assert!(checks.iter().all(|check| check.level == Level::Ok), "{checks:?}");
    assert_eq!(openssh_of("9.6p1-3ubuntu13"), "OpenSSH_9.6p1");
}

struct Reaches;

impl Reach for Reaches {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        port != 25
    }
}

fn levels(checks: &[Check]) -> Vec<(&str, Level, &str)> {
    checks.iter().filter(|check| check.level != Level::Ok).map(|check| (check.id.as_str(), check.level, check.words.key.as_str())).collect()
}

#[test]
fn a_running_mail_server_says_what_is_wrong_with_it() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    let health = || MailServer { orders: &server, http: &files(|_| None), spec: &spec() }.health("mail.example.org", &Reaches, NOW).unwrap();
    assert_eq!(levels(&health()), [("reach-25", Level::Warn, "azworkspace-check-unreachable")]);

    server.mail.change(|stand| {
        stand.used = Seen::Known(97);
        stand.ports = Seen::Known(BTreeSet::from([25, 80, 443, 465, 587]));
        // thirteen days
        stand.certificate = Seen::Known(Certificate::Authority { ends: crate::timing::iso_from_unix(NOW + 13 * 86_400).into() });
        stand.answers = Answers::No;
    });
    let ill = [
        ("ready", Level::Warn, "azworkspace-check-not-ready"),
        ("port-993", Level::Fail, "azworkspace-check-port-closed"),
        ("certificate", Level::Warn, "azworkspace-check-certificate-expiring"),
        ("disk", Level::Fail, "azworkspace-check-disk-full"),
        ("reach-25", Level::Warn, "azworkspace-check-unreachable"),
    ];
    assert_eq!(levels(&health()), ill);

    server.mail.change(|stand| {
        (stand.runs, stand.ports, stand.certificate, stand.used) = (Seen::NotKnown, Seen::NotKnown, Seen::NotKnown, Seen::NotKnown);
    });
    let unknown = ["azworkspace-check-service-unknown", "azworkspace-check-ports-unknown", "azworkspace-upgrade-cert-unknown"];
    assert_eq!(levels(&health()).iter().map(|(_, _, key)| *key).collect::<Vec<&str>>(), unknown);

    // during an upgrade it is off for a while, and nobody has to do anything
    server.mail.change(|stand| {
        stand.runs = Seen::Known(Runs::No);
        stand.upgrade = Upgrade::Works { from: OLD, to: OLD, step: crate::server_orders::program::Step::Copies, trouble: BTreeSet::from([Trouble::NoCopy]) };
    });
    assert_eq!(levels(&health()), [("upgrade", Level::Warn, "azworkspace-upgrade-card-running")]);
    // and neither while older mail is copied before a set-up
    server.mail.change(|stand| (stand.upgrade, stand.older_mail) = (Upgrade::None, OlderMail::Copies { of: OLD, to: OLD }));
    assert_eq!(levels(&health()), [("older-mail", Level::Warn, "azworkspace-mail-setup-copies")]);
}
