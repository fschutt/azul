//! A server whose programs are functions that keep what they were told. Its files are real ones in the folder of the test.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    rc::Rc,
};

use azlin_orders::Ended;
use serde_json::{json, Value};

use super::*;
use crate::{
    server::{bed::Bed, mail::Posted, system::text_of},
    No as RootNo, Order as RootOrder,
};

const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----";
const PAGE: &str = "AZ-MONITOR=1\nAZ-NOW=5\nAZ-COUNT=0\nAZ-TRUNCATED=0\n";

struct Computer {
    place: Place,
    /// How `azdrive monitor` ends, by its word.
    says: RefCell<BTreeMap<&'static str, (i32, String)>>,
    running: RefCell<BTreeSet<String>>,
    /// Whether there is the group of `azdrive`.
    group: Cell<bool>,
    /// Commands that end with an error, by their beginning. What `systemd-run` starts counts as a command of its own.
    fails: RefCell<BTreeSet<&'static str>>,
    calls: RefCell<Vec<String>>,
}

impl Computer {
    fn say(&self, word: &'static str, code: i32, printed: &str) {
        self.says.borrow_mut().insert(word, (code, printed.to_string()));
    }

    fn called(&self, begin: &str) -> usize {
        self.calls.borrow().iter().filter(|call| call.starts_with(begin)).count()
    }

    fn service(&self, properties: &[&str], words: &[&str], input: &Input) -> Said {
        let well = |printed: &str| Said::Code { code: 0, printed: printed.to_string() };
        match words {
            [PROGRAM, "monitor", word, ..] => {
                let account = if *word == "print-timer" { "--property=DynamicUser=yes" } else { "--property=User=azlin-monitor" };
                assert!(properties.contains(&account), "never as root: {properties:?}");
                let (code, printed) = self.says.borrow().get(word).cloned().unwrap_or_else(|| (0, String::new()));
                Said::Code { code, printed }
            }
            ["openssl", "s_client", "-connect", "127.0.0.1:443", "-servername", _] => {
                assert!(properties.contains(&"--property=DynamicUser=yes") && matches!(input, Input::Closed));
                // the certificate of a test is valid for nobody, and `openssl` says so with its code
                Said::Code { code: 1, printed: format!("CONNECTED(00000003)\n---\n{CERTIFICATE}\nsubject=CN = mail\n") }
            }
            ["openssl", "x509", "-noout", "-enddate"] => {
                assert_eq!(text_of(input), format!("{CERTIFICATE}\n"));
                well("notAfter=Mar  9 10:00:00 2027 GMT\n")
            }
            ["useradd", .., name] => {
                let accounts = self.place.at(Path::new("/etc/passwd"));
                fs::write(&accounts, format!("{}{name}:x:990:990::/:/usr/sbin/nologin\n", fs::read_to_string(&accounts).unwrap())).unwrap();
                well("")
            }
            ["groupadd", "--system", "azlin"] => {
                self.group.set(true);
                well("")
            }
            ["install", ..] => well(""),
            ["/usr/local/bin/azlin-root", "outside"] => {
                assert!(properties.contains(&"--property=DynamicUser=yes"));
                let question = if text_of(input).starts_with(r#"{"knock""#) { "knock" } else { "addresses" };
                let (code, printed) = self.says.borrow().get(question).cloned().unwrap_or((1, String::new()));
                Said::Code { code, printed }
            }
            other => panic!("{other:?}"),
        }
    }
}

impl System for Rc<Computer> {
    fn path(&self, program: &str) -> Read<PathBuf> {
        panic!("{program}")
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        let at = words.iter().position(|word| *word == "--").filter(|_| program == "systemd-run");
        let command = at.map_or_else(|| [&[program][..], words].concat(), |at| words[at + 1..].to_vec());
        let call = command.join(" ");
        self.calls.borrow_mut().push(call.clone());
        if self.fails.borrow().iter().any(|begin| call.starts_with(begin)) {
            return Answered::Badly.into();
        }
        let well = |printed: &str| Said::Code { code: 0, printed: printed.to_string() };
        match (&command[..], at) {
            (command, Some(at)) => self.service(&words[..at], command, &input),
            (["df", "-P", "-k", ..], _) => Said::Code { code: 1, printed: "head\n/dev/vda1 1000 250 750 25% /\n".to_string() },
            (["ss", ..], _) => well("LISTEN 0 4096 0.0.0.0:25 0.0.0.0:*\n"),
            (["systemctl", "show", .., unit], _) => well(if *unit == "stalwart.service" { "LoadState=loaded\nActiveState=active\n" } else { "LoadState=not-found\nActiveState=inactive\n" }),
            (["systemctl", "enable", "--now", "--quiet", name], _) => {
                self.running.borrow_mut().insert((*name).to_string());
                well("")
            }
            (["systemctl", "is-active", "--quiet", name], _) => if self.running.borrow().contains(*name) { well("") } else { Answered::Badly.into() },
            (["getent", "group", "azlin"], _) => if self.group.get() { well("azlin:x:991:\n") } else { Answered::Badly.into() },
            (["df" | "journalctl" | "systemctl", ..], _) => well(""),
            (other, None) => panic!("{other:?}"),
        }
    }

    fn wait(&self, _time: Duration) {}
}

/// A mail server that answers the question about its queue with this.
struct Queue(Value);

impl MailServer for Queue {
    fn post(&self, _user: u32, _login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(request["methodCalls"], json!([["x:QueuedMessage/query", { "calculateTotal": true, "limit": 1 }, "q"]]));
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": [self.0] }).to_string().into_bytes()))
    }
}

/// A server with `azdrive`, and without the timer.
fn bed(name: &str) -> (Bed, Rc<Computer>) {
    let bed = Bed::new(name);
    bed.owned.bed.put("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\nstalwart:x:998:998::/:/usr/sbin/nologin\n");
    bed.owned.bed.put(PROGRAM, "azdrive");
    let computer = Rc::new(Computer {
        place: bed.owned.bed.home.place().clone(),
        says: RefCell::default(),
        running: RefCell::default(),
        group: Cell::new(false),
        fails: RefCell::default(),
        calls: RefCell::default(),
    });
    bed.owned.work.borrow_mut().system = Box::new(computer.clone());
    (bed, computer)
}

fn own(bed: &Bed, order: Order) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Watch(order))
}

fn done(done: Done) -> Ended<crate::Done, RootNo> {
    Ended::Done(crate::Done::Watch(done))
}

fn no(no: No) -> Ended<crate::Done, RootNo> {
    Ended::No(RootNo::Watch(no))
}

fn stopped(why: No) -> Ended<crate::Done, RootNo> {
    Ended::Stopped { why: RootNo::Watch(why), left: Left::Changed }
}

fn mail_host() -> DnsName {
    DnsName::try_from("mail.example.org".to_string()).unwrap()
}

#[test]
fn a_look_says_what_the_server_says() {
    let (bed, _) = bed("watch-look");
    bed.owned.bed.put("/proc/loadavg", "0.50 0.25 0.10 1/200 4000\n");
    let numbers = |server: Server| match own(&bed, Order::Look { server }) {
        Ended::Done(crate::Done::Watch(Done::Looked(numbers))) => numbers,
        other => panic!("{other:?}"),
    };
    let value = |numbers: &[crate::watch::Measured], name: &str, label: &str| {
        numbers.iter().find(|number| number.name == name && (label.is_empty() || number.labels.values().any(|found| found == label))).map(|number| number.value)
    };
    let mail = numbers(Server::Mail);
    assert_eq!(value(&mail, "server.load.1m", ""), Some(0.5));
    // `df` ended with an error and still printed this disk
    assert_eq!(value(&mail, "server.disk.used.pct", "/"), Some(25.0));
    assert_eq!((value(&mail, "mail.port.closed", "25"), value(&mail, "mail.port.closed", "443")), (Some(0.0), Some(1.0)));
    assert_eq!((value(&mail, "server.unit.failed", "stalwart.service"), value(&mail, "server.unit.failed", "azlin-sync.service")), (Some(0.0), None));
    // this server has no /proc/meminfo: the number is missing, and not 0
    assert_eq!(value(&mail, "server.mem.used.pct", ""), None);

    let other = numbers(Server::Other);
    assert!(value(&other, "server.disk.used.pct", "/").is_some() && value(&other, "mail.port.closed", "").is_none() && value(&other, "server.unit.failed", "").is_none());
}

#[test]
fn a_look_at_the_mail_server_reads_the_queue_and_the_certificate() {
    let (bed, computer) = bed("watch-mail");
    bed.owned.bed.home.place().make_folder(Path::new("/etc/stalwart"), 0o750).unwrap();
    bed.owned.bed.put("/etc/stalwart/cli.env", "STALWART_USER=admin\nSTALWART_PASSWORD=0123\n");
    let look = |queue: Value| {
        bed.owned.work.borrow_mut().mail = Box::new(Queue(queue));
        match own(&bed, Order::LookMail { host: mail_host() }) {
            Ended::Done(crate::Done::Watch(Done::Mail(mail))) => (mail.waiting, mail.certificate_ends),
            other => panic!("{other:?}"),
        }
    };
    let ends = Seen::Known("Mar  9 10:00:00 2027 GMT".into());
    assert_eq!(look(json!(["x:QueuedMessage/query", { "ids": ["a"], "total": 3 }, "q"])), (Seen::Known(3), ends.clone()));
    // a mail server that does not know the question, or does not count: that is no empty queue
    assert_eq!(look(json!(["error", { "type": "unknownMethod" }, "q"])), (Seen::NotKnown, ends.clone()));
    assert_eq!(look(json!(["x:QueuedMessage/query", { "ids": [] }, "q"])), (Seen::NotKnown, ends));
    computer.fails.borrow_mut().insert("openssl s_client");
    assert_eq!(look(json!(["x:QueuedMessage/query", { "ids": [], "total": 0 }, "q"])), (Seen::Known(0), Seen::NotKnown));
}

/// A mail server that keeps one report.
struct Reported;

impl MailServer for Reported {
    fn post(&self, _user: u32, _login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(request["methodCalls"][1][1]["#ids"]["resultOf"], request["methodCalls"][0][2]);
        let records = json!({ "0": { "sourceIp": "192.0.2.9", "count": 3, "evaluatedDkim": "pass", "evaluatedSpf": "fail" } });
        let report = json!({ "report": { "orgName": "r.example", "reportId": "1", "policyDomain": "example.org", "records": records } });
        let answers = json!([["x:DmarcExternalReport/query", { "ids": ["a"] }, "q"], ["x:DmarcExternalReport/get", { "list": [report] }, "r"]]);
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": answers }).to_string().into_bytes()))
    }
}

#[test]
fn what_others_make_of_the_mail_is_known_part_by_part() {
    let (bed, computer) = bed("watch-reputation");
    bed.owned.bed.home.place().make_folder(Path::new("/etc/stalwart"), 0o750).unwrap();
    bed.owned.bed.put("/etc/stalwart/cli.env", "STALWART_USER=admin\nSTALWART_PASSWORD=0123\n");
    bed.owned.work.borrow_mut().mail = Box::new(Reported);
    let domain = DnsName::try_from("example.org".to_string()).unwrap();
    let look = |names: Vec<DnsName>| match own(&bed, Order::LookReputation { names, domain: domain.clone() }) {
        Ended::Done(crate::Done::Watch(Done::Reputation(found))) => found,
        other => panic!("{other:?}"),
    };
    computer.say("addresses", 0, r#"{"addresses":[{"known":["127.0.0.4"]},{"known":[]}]}"#);
    let found = look(vec![mail_host(), mail_host()]);
    assert_eq!(found.names, [Seen::Known(vec![std::net::Ipv4Addr::new(127, 0, 0, 4)]), Seen::Known(Vec::new())]);
    let Seen::Known(reports) = &found.reports else { panic!("{found:?}") };
    assert_eq!((reports.reports, reports.messages, reports.passed), (1, 3, 3));
    // this server has no log of a mail server, which is not the same as no mail
    assert_eq!(found.deliveries, Seen::NotKnown);

    // the other process fails, and the rest is there
    computer.say("addresses", 1, "");
    let found = look(vec![mail_host()]);
    assert!(found.names == [Seen::NotKnown] && found.reports != Seen::NotKnown);
    // without a name nobody is asked
    let before = computer.called("/usr/local/bin/azlin-root");
    assert!(look(Vec::new()).names.is_empty());
    assert_eq!(computer.called("/usr/local/bin/azlin-root"), before);
}

#[test]
fn one_order_calls_a_few_and_not_the_whole_internet() {
    let (bed, computer) = bed("watch-knock");
    computer.say("knock", 0, r#"{"knocked":[{"greeted":{"code":220}}]}"#);
    assert_eq!(own(&bed, Order::Knock { hosts: vec![mail_host()] }), done(Done::Knocked(vec![crate::watch::reputation::Knock::Greeted { code: 220 }])));
    // an answer for one host is none for two
    assert_eq!(own(&bed, Order::Knock { hosts: vec![mail_host(); 2] }), no(No::NoAnswer));
    let before = computer.calls.borrow().len();
    assert_eq!(own(&bed, Order::Knock { hosts: vec![mail_host(); HOSTS_MOST + 1] }), no(No::TooMany));
    assert_eq!(own(&bed, Order::LookReputation { names: vec![mail_host(); NAMES_MOST + 1], domain: mail_host() }), no(No::TooMany));
    assert_eq!(computer.calls.borrow().len(), before);
}

#[test]
fn the_timer_gets_an_account_a_folder_and_its_units() {
    let (bed, computer) = bed("watch-set");
    assert_eq!(own(&bed, Order::Timer), done(Done::Timer(Timer::NoTimer)));
    assert_eq!(own(&bed, Order::History { since: 0 }), done(Done::History(History::NoTimer)));

    assert_eq!(own(&bed, Order::SetTimer), done(Done::TimerSet));
    assert_eq!((bed.owned.bed.text(SERVICE_FILE), bed.owned.bed.text(TIMER_FILE)), (units::SERVICE.to_string(), units::TIMER.to_string()));
    for call in [
        "groupadd --system azlin",
        "useradd --system --user-group --no-create-home --home-dir /var/lib/azlin --shell /usr/sbin/nologin --groups azlin azlin-monitor",
        "install -d -m 0750 -o azlin-monitor -g azlin-monitor /var/lib/azlin/monitor",
        "systemctl daemon-reload",
        "systemctl enable --now --quiet azlin-monitor.timer",
    ] {
        assert_eq!(computer.called(call), 1, "{call}");
    }
    // once more makes no second account
    assert_eq!(own(&bed, Order::SetTimer), done(Done::TimerSet));
    assert_eq!((computer.called("groupadd"), computer.called("useradd")), (1, 1));
}

#[test]
fn a_program_that_cannot_write_the_numbers_changes_nothing_on_the_server() {
    let (bed, computer) = bed("watch-old");
    computer.say("print-timer", WRONG_WORDS, "");
    assert_eq!(own(&bed, Order::SetTimer), no(No::OldProgram));
    fs::remove_file(bed.owned.bed.at(PROGRAM)).unwrap();
    assert_eq!(own(&bed, Order::SetTimer), no(No::NoProgram));
    assert_eq!(own(&bed, Order::Timer), done(Done::Timer(Timer::NoProgram)));
    assert_eq!(own(&bed, Order::History { since: 0 }), done(Done::History(History::NoProgram)));
    assert!(!bed.has(TIMER_FILE) && computer.called("useradd") == 0 && computer.called("systemctl") == 0);
}

#[test]
fn a_timer_that_does_not_start_is_not_set() {
    let (bed, computer) = bed("watch-not-started");
    for (fails, why) in [("groupadd", No::NoAccount), ("getent", No::NoAccount), ("useradd", No::NoAccount), ("systemctl enable", No::NotStarted), ("systemctl is-active", No::NotStarted)] {
        computer.fails.borrow_mut().insert(fails);
        assert_eq!(own(&bed, Order::SetTimer), stopped(why), "{fails}");
        computer.fails.borrow_mut().clear();
    }
}

#[test]
fn the_history_comes_from_azdrive_as_the_user_of_the_timer() {
    let (bed, computer) = bed("watch-history");
    assert_eq!(own(&bed, Order::SetTimer), done(Done::TimerSet));
    computer.say("dump", 0, PAGE);
    assert_eq!(own(&bed, Order::History { since: 7 }), done(Done::History(History::Page(PAGE.to_string()))));
    assert_eq!(computer.called(&format!("{PROGRAM} monitor dump --since 7 --bytes 700000")), 1);
    for (code, answer) in [(WRONG_WORDS, done(Done::History(History::OldProgram))), (NOT_WELL, done(Done::History(History::OldProgram))), (1, no(No::NotRead)), (203, no(No::NotRead))] {
        computer.say("dump", code, "");
        assert_eq!(own(&bed, Order::History { since: 7 }), answer, "{code}");
    }

    for (code, printed, timer) in [
        (0, "STATE=ok\nSERIES=3\nNEWEST=900\nAGE=5\n", Timer::Alive { newest: 900 }),
        (2, "STATE=stale\nNEWEST=100\n", Timer::Stale { newest: 100 }),
        (2, "STATE=none\nSERIES=0\n", Timer::Empty),
        (2, "AZ-ERROR=file-newer\n", Timer::OldProgram),
        (64, "", Timer::OldProgram),
    ] {
        computer.say("check", code, printed);
        assert_eq!(own(&bed, Order::Timer), done(Done::Timer(timer)), "{printed}");
    }
    for (code, printed) in [(0, "STATE=ok\n"), (0, "STATE=ok\nNEWEST=$(id)\n"), (0, ""), (1, "STATE=ok\nNEWEST=9\n")] {
        computer.say("check", code, printed);
        assert_eq!(own(&bed, Order::Timer), no(No::NotRead), "{printed}");
    }
}
