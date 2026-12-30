//! A server with `azdrive`: systemd and `azdrive` are functions that keep what they were told, and the files are real ones in the folder of the test.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    io::Read as _,
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    rc::Rc,
};

use azlin_orders::{
    server::kernel,
    testing::PROGRAM as APP,
    Act, Digest, Ended, SecretText,
};
use serde_json::{json, Value};

use super::*;
use crate::{
    drive::{Cluster, Number, Root, Seconds, StorageText},
    server::{bed::Bed, system::text_of},
    No as RootNo, Order as RootOrder,
};

const TEAM: &str = "11111111111111111111111111111111";
const SPACE: &str = "22222222222222222222222222222222";
const REQUEST: &str = "33333333333333333333333333333333";
/// The numbers under which the team has this server, one after the other.
const FIRST: &str = "0000000000000000000000000000000a";
const SECOND: &str = "0000000000000000000000000000000b";
const THIRD: &str = "0000000000000000000000000000000c";
/// The digits of a key.
const SECRET: &str = "00112233445566778899aabbccddeeff";
/// What `azdrive` says about a key that the storage takes.
const FITS: &str = "STORAGE=eu1\nSPACE=22222222222222222222222222222222\nSIGNED_IN=yes\nAZ-STATE=unchanged\n";

struct Server {
    place: Place,
    /// What it runs, and what it starts by itself.
    running: RefCell<BTreeSet<String>>,
    enabled: RefCell<BTreeSet<String>>,
    /// The open key behind each locked one.
    open: RefCell<BTreeMap<String, String>>,
    /// How `azdrive` ends when a key is tried, and what it prints.
    about_key: RefCell<(i32, String)>,
    /// A service that signs in under this number ends at once.
    ends_with: RefCell<Option<&'static str>>,
    /// Whether systemd opens the key for the service.
    opens: Cell<bool>,
    /// What `azdrive` answers to everything else.
    says: RefCell<Said>,
    /// Whether there is the group of `azdrive`.
    group: Cell<bool>,
    /// The mail that it got.
    mail: RefCell<Vec<u8>>,
    /// Commands that end with an error, by their beginning.
    fails: RefCell<BTreeSet<&'static str>>,
    calls: RefCell<Vec<String>>,
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

impl Server {
    fn has(&self, path: &str) -> bool {
        self.place.at(Path::new(path)).exists()
    }

    /// The number in the key that lies there, as `azdrive` reads it.
    fn member(&self) -> Option<String> {
        let locked = fs::read_to_string(self.place.at(Path::new(KEY))).ok()?;
        let open: Value = serde_json::from_str(self.open.borrow().get(&locked)?).unwrap();
        Some(open["member"].as_str().unwrap().to_string())
    }

    fn start(&self, names: &[&str]) {
        self.running.borrow_mut().extend(set(names));
        if names.contains(&SENDS.service) && self.has(KEY) && self.has(KEY_LINES) && self.opens.get() {
            let open = self.place.at(Path::new(OPEN_KEY));
            fs::create_dir_all(open.parent().unwrap()).unwrap();
            fs::write(open, "open").unwrap();
        }
    }

    fn stop(&self, name: &str) {
        self.running.borrow_mut().remove(name);
        let open = self.place.at(Path::new(OPEN_KEY));
        if name == SENDS.service && open.exists() {
            fs::remove_file(open).unwrap();
        }
    }

    fn systemctl(&self, words: &[&str]) -> Answered {
        let yes = |yes: bool| if yes { Answered::Well(String::new()) } else { Answered::Badly };
        match words {
            ["daemon-reload"] | ["reset-failed", ..] => {}
            ["enable", "--quiet", names @ ..] => self.enabled.borrow_mut().extend(set(names)),
            ["restart", names @ ..] => {
                names.iter().for_each(|name| self.stop(name));
                self.start(names);
            }
            ["start", name] => self.start(&[*name]),
            ["try-restart", ..] => {}
            ["stop", name] => self.stop(name),
            ["disable", "--now", "--quiet", name] => {
                self.enabled.borrow_mut().remove(*name);
                self.stop(name);
            }
            ["is-active", "--quiet", name] => {
                let ended = self.ends_with.borrow().is_some() && self.member().as_deref() == *self.ends_with.borrow();
                return yes(self.running.borrow().contains(*name) && !(ended && *name == SENDS.service));
            }
            ["is-enabled", "--quiet", name] => return yes(self.enabled.borrow().contains(*name)),
            other => panic!("{other:?}"),
        }
        Answered::Well(String::new())
    }

    /// A program of a test is a text: what it says when it is asked for its version.
    fn version(&self, properties: &[&str], program: &str) -> Said {
        assert!(properties.contains(&"--property=DynamicUser=yes"), "never as root: {properties:?}");
        let program = if program == PROGRAM { self.place.at(Path::new(PROGRAM)) } else { PathBuf::from(program) };
        assert_eq!(fs::metadata(&program).unwrap().permissions().mode() & 0o111, 0o111, "{program:?} cannot be started");
        match fs::read_to_string(&program).unwrap() {
            text if text.starts_with("azdrive") => Said::Code { code: 0, printed: format!("{text}\nSUITES=5\n") },
            _ => Said::Code { code: 203, printed: String::new() },
        }
    }

    /// What `systemd-run` starts for root.
    fn as_root(&self, words: &[&str]) -> Said {
        let passwd = self.place.at(Path::new("/etc/passwd"));
        let (user, group) = own_numbers(&self.place);
        match words {
            ["groupadd", "--system", "azlin"] => self.group.set(true),
            ["useradd", "--system", "--user-group", "--no-create-home", "--home-dir", "/var/lib/azlin", "--shell", "/usr/sbin/nologin", "--groups", "azlin", name] => {
                fs::write(&passwd, format!("{}{name}:x:{user}:{group}::/:/usr/sbin/nologin\n", fs::read_to_string(&passwd).unwrap())).unwrap();
            }
            ["install", "-d", "-m", mode, "-o", _, "-g", _, path] => {
                let path = self.place.at(Path::new(path));
                fs::create_dir_all(&path).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(u32::from_str_radix(mode, 8).unwrap())).unwrap();
            }
            other => panic!("{other:?}"),
        }
        Said::Code { code: 0, printed: String::new() }
    }

    fn azdrive(&self, properties: &[&str], words: &[&str], input: Input) -> Said {
        let side = if words[0] == "sync" { &SENDS } else { &READS };
        assert!(properties.contains(&format!("--property=User={}", side.account).as_str()), "{properties:?}");
        match (words, input) {
            (["sync", "check", "--online", "--key", TRY_OPEN_KEY], Input::Closed) => {
                assert!(properties.contains(&format!("--property=LoadCredentialEncrypted=drive-key:{KEY_NEW}").as_str()) && self.has(KEY_NEW));
                let (code, printed) = self.about_key.borrow().clone();
                Said::Code { code, printed }
            }
            (["deliver", "restore", ..], Input::File(mut file)) => {
                assert!(!self.running.borrow().contains(READS.service));
                file.read_to_end(&mut self.mail.borrow_mut()).unwrap();
                self.says.borrow().clone()
            }
            (_, Input::Closed) => self.says.borrow().clone(),
            other => panic!("{other:?}"),
        }
    }
}

impl System for Rc<Server> {
    fn path(&self, program: &str) -> Read<PathBuf> {
        panic!("{program}")
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        let call = [&[program][..], words].concat().join(" ");
        assert!(!call.contains(SECRET), "a key is no word of a command, because everybody on the server can read those");
        self.calls.borrow_mut().push(call.clone());
        if self.fails.borrow().iter().any(|begin| call.starts_with(begin)) {
            return Answered::Badly.into();
        }
        match (program, words) {
            ("systemctl", words) => self.systemctl(words).into(),
            ("systemd-creds", ["encrypt", "--name=drive-key", "-", "-"]) => {
                let locked = format!("locked {}\n", self.open.borrow().len());
                self.open.borrow_mut().insert(locked.clone(), text_of(&input).to_string());
                Said::Code { code: 0, printed: locked }
            }
            ("systemd-run", words) => {
                let at = words.iter().position(|word| *word == "--").unwrap();
                let (properties, command) = (&words[..at], &words[at + 1..]);
                if self.fails.borrow().iter().any(|begin| command[0].starts_with(begin)) {
                    return Answered::Badly.into();
                }
                match command {
                    [program, "version"] => self.version(properties, program),
                    [PROGRAM, words @ ..] => self.azdrive(properties, words, input),
                    command => self.as_root(command),
                }
            }
            ("getent", ["group", "azlin"]) if self.group.get() => Said::Code { code: 0, printed: format!("azlin:x:{}:\n", own_numbers(&self.place).1) },
            ("getent", ["group", "azlin"]) => Answered::Badly.into(),
            other => panic!("{other:?}"),
        }
    }

    fn wait(&self, _time: Duration) {}
}

/// The files of a test belong to the one who runs it, so all accounts have these numbers here.
fn own_numbers(place: &Place) -> (u32, u32) {
    (kernel::user(), fs::metadata(place.at(Path::new("/etc"))).unwrap().gid())
}

/// A server with `azdrive` and its accounts.
fn bed(name: &str) -> (Bed, Rc<Server>) {
    let bed = Bed::new(name);
    let (user, group) = own_numbers(bed.owned.bed.home.place());
    let accounts = [READS.account, SENDS.account].map(|account| format!("{account}:x:{user}:{group}::/:/usr/sbin/nologin\n"));
    bed.owned.bed.put("/etc/passwd", &accounts.concat());
    install(&bed, "azdrive 0.5.0");
    let server = Rc::new(Server {
        place: bed.owned.bed.home.place().clone(),
        running: RefCell::default(),
        enabled: RefCell::default(),
        open: RefCell::default(),
        about_key: RefCell::new((0, FITS.to_string())),
        ends_with: RefCell::new(None),
        opens: Cell::new(true),
        says: RefCell::new(Said::Code { code: 0, printed: String::new() }),
        group: Cell::new(true),
        mail: RefCell::default(),
        fails: RefCell::default(),
        calls: RefCell::default(),
    });
    bed.owned.work.borrow_mut().system = Box::new(server.clone());
    (bed, server)
}

/// Puts a program there without an order.
fn install(bed: &Bed, text: &str) {
    bed.owned.bed.home.place().put(Path::new(PROGRAM), &Content { bytes: Zeroizing::new(text.as_bytes().to_vec()), mode: 0o755 }).unwrap();
}

fn own(bed: &Bed, order: Order) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Drive(order))
}

fn done(done: Done) -> Ended<crate::Done, RootNo> {
    Ended::Done(crate::Done::Drive(done))
}

fn no(no: No) -> Ended<crate::Done, RootNo> {
    Ended::No(RootNo::Drive(no))
}

fn stopped(why: No, left: Left) -> Ended<crate::Done, RootNo> {
    Ended::Stopped { why: RootNo::Drive(why), left }
}

fn number(digits: &str) -> Number {
    Number::try_from(digits.to_string()).unwrap()
}

fn drive() -> Drive {
    Drive {
        storage: StorageText::try_from("azlin://203.0.113.7:12611/ab?map=cd".to_string()).unwrap(),
        cluster: Cluster::try_from("eu1".to_string()).unwrap(),
        root: Root::try_from("cd".repeat(48)).unwrap(),
        space: number(SPACE),
        request: number(REQUEST),
        seal_to: Base64::try_from("QUJD".to_string()).unwrap(),
    }
}

fn address(text: &str) -> Address {
    Address::try_from(text.to_string()).unwrap()
}

fn key_of(member: &str, digits: &str) -> Order {
    Order::GiveKey { key: Key { account: number(TEAM), member: number(member), key: SecretText::new(digits.to_string()) } }
}

fn key(member: &str) -> Order {
    key_of(member, SECRET)
}

/// The JSON in a file that only its account can read.
fn private(bed: &Bed, path: &str) -> Value {
    assert_eq!(fs::metadata(bed.owned.bed.at(path)).unwrap().permissions().mode() & 0o7777, 0o600, "{path}");
    serde_json::from_str(&bed.owned.bed.text(path)).unwrap()
}

fn called(server: &Server, begin: &str) -> usize {
    server.calls.borrow().iter().filter(|call| call.starts_with(begin)).count()
}

#[test]
fn without_the_program_nothing_is_written() {
    let (bed, server) = bed("drive-no-program");
    fs::remove_file(bed.owned.bed.at(PROGRAM)).unwrap();
    assert_eq!(own(&bed, Order::Look), done(Done::Looked(Looked::NoProgram)));
    for order in [Order::ShowSender, Order::SetDrive { drive: drive() }, key(FIRST), Order::StopDeleting { address: address("anna@example.org") }] {
        assert_eq!(own(&bed, order), no(No::NoProgram));
    }
    assert!(server.calls.borrow().is_empty() && !server.has(DRIVE) && !server.has(KEY));
    // a rule needs the account that reads it
    bed.owned.bed.put("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\n");
    assert_eq!(own(&bed, Order::SetRules { rules: Rules::default() }), no(No::NoProgram));
    assert!(!server.has(RULES));
}

/// The order with the program behind it, as the app sends it.
fn brings(bed: &Bed, version: &str, program: &str) -> Ended<crate::Done, RootNo> {
    let program = program.as_bytes();
    let order = Order::Bring { version: Version::try_from(version).unwrap(), sha384: Digest::of(program), bytes: program.len() as u64 };
    let bytes = [&bed.owned.bytes(&Act::Own(RootOrder::Drive(order)))[..], program].concat();
    azlin_orders::testing::read(&bed.owned.take(&bytes))
}

/// A server on which `azdrive` never was.
fn empty_bed(name: &str) -> (Bed, Rc<Server>) {
    let (bed, server) = bed(name);
    fs::remove_file(bed.owned.bed.at(PROGRAM)).unwrap();
    bed.owned.bed.put("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\n");
    server.group.set(false);
    (bed, server)
}

#[test]
fn the_program_comes_with_its_accounts_folders_and_services() {
    let (bed, server) = empty_bed("drive-bring");
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), done(Done::Brought(Brought::New)));
    assert_eq!(bed.owned.bed.text(PROGRAM), "azdrive 0.5.0");
    let mode = |path: &str| fs::metadata(bed.owned.bed.at(path)).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(PROGRAM), 0o755);
    for (path, text) in UNITS {
        assert_eq!((bed.owned.bed.text(path).as_str(), mode(path)), (text, 0o644));
    }
    for (path, wanted) in [("/etc/azlin", 0o755), ("/etc/azlin/mailboxes", 0o711), ("/var/lib/azlin", 0o755), ("/var/lib/azlin/state", 0o700), ("/var/lib/azlin/sync", 0o700)] {
        assert_eq!(mode(path), wanted, "{path}");
    }
    assert_eq!(mode(SPOOL) & 0o777, 0o770);
    let calls = server.calls.borrow().join("\n");
    for call in [
        "-- install -d -m 0700 -o azlin-deliver -g azlin-deliver /var/lib/azlin/state",
        "-- install -d -m 2770 -o azlin-deliver -g azlin /var/lib/azlin/spool",
        "-- install -d -m 0700 -o azlin-sync -g azlin-sync /var/lib/azlin/sync",
    ] {
        assert_eq!(calls.matches(call).count(), 1, "{call}");
    }
    // one that runs gets the new program, and none is started
    assert_eq!((called(&server, "systemctl try-restart azlin-deliver.service azlin-sync.service"), called(&server, "systemctl start"), called(&server, "systemctl enable")), (1, 0, 0));
    assert!(server.running.borrow().is_empty() && server.enabled.borrow().is_empty());
}

#[test]
fn the_same_program_once_more_changes_nothing() {
    let (bed, server) = empty_bed("drive-bring-again");
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), done(Done::Brought(Brought::New)));
    let about = |path: &str| fs::metadata(bed.owned.bed.at(path)).unwrap().ino();
    let (program, unit, before) = (about(PROGRAM), about(UNITS[0].0), called(&server, "systemd-run"));
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), done(Done::Brought(Brought::AsItWas)));
    assert_eq!((about(PROGRAM), about(UNITS[0].0)), (program, unit));
    assert_eq!(called(&server, "systemd-run"), before);
    // somebody changed one file
    bed.owned.bed.put(UNITS[1].0, "[Service]\nUser=root\n");
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), done(Done::Brought(Brought::New)));
    assert_eq!(bed.owned.bed.text(UNITS[1].0), UNITS[1].1);
}

#[test]
fn a_program_that_is_not_what_the_order_says_never_stands_there() {
    let (bed, server) = bed("drive-bring-other");
    install(&bed, "azdrive 0.4.0");
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.4.9"), no(No::OtherVersion));
    assert_eq!(brings(&bed, "0.5.0", "azdrive says $(reboot)"), no(No::OtherVersion));
    assert_eq!(brings(&bed, "0.5.0", "for another processor"), no(No::DoesNotStart));
    assert_eq!(bed.owned.bed.text(PROGRAM), "azdrive 0.4.0");
    assert!(!server.has("/usr/local/bin/.azdrive.azlin-new") && !server.has(UNITS[0].0));
    // without its file the order is none
    let order = Order::Bring { version: Version::try_from("0.5.0").unwrap(), sha384: Digest::of(APP), bytes: APP.len() as u64 };
    assert!(matches!(own(&bed, order), Ended::Refused(_)));
    assert_eq!(called(&server, "systemctl"), 0);
}

/// The app of one person can be older than the one that another person set the server up with.
#[test]
fn a_newer_program_stays() {
    let (bed, server) = bed("drive-bring-newer");
    for (there, comes, answer) in [
        ("azdrive 0.10.0", "azdrive 0.5.0", no(No::Newer(Version::try_from("0.10.0").unwrap()))),
        ("azdrive 0.4.0", "azdrive 0.5.0", done(Done::Brought(Brought::New))),
        // the same version, built anew
        ("azdrive 0.5.0 ", "azdrive 0.5.0", done(Done::Brought(Brought::New))),
        ("a file that does not start", "azdrive 0.5.0", done(Done::Brought(Brought::New))),
    ] {
        install(&bed, there);
        let before = called(&server, "systemctl try-restart");
        assert_eq!(brings(&bed, "0.5.0", comes), answer, "{there}");
        let stays = answer != done(Done::Brought(Brought::New));
        assert_eq!((bed.owned.bed.text(PROGRAM).as_str(), called(&server, "systemctl try-restart") - before), if stays { (there, 0) } else { (comes, 1) });
    }
}

#[test]
fn what_is_missing_after_a_failure_comes_with_the_next_order() {
    let (bed, server) = empty_bed("drive-bring-half");
    for (fails, why) in [("groupadd", No::NoAccount), ("useradd", No::NoAccount), ("install", No::NoAccount), ("systemctl try-restart", No::NotStarted)] {
        server.fails.borrow_mut().insert(fails);
        assert!(matches!(brings(&bed, "0.5.0", "azdrive 0.5.0"), Ended::No(_) | Ended::Stopped { .. }), "{fails}");
        assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), if fails == "install" { stopped(why, Left::Changed) } else { no(why) }, "{fails}");
        server.fails.borrow_mut().clear();
    }
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), done(Done::Brought(Brought::AsItWas)));
    // somebody else can write in the folder of the services
    fs::set_permissions(bed.owned.bed.at("/etc/azlin"), fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(brings(&bed, "0.5.0", "azdrive 0.5.0"), no(No::NotWritten));
}

#[test]
fn the_copying_starts_when_the_server_knows_the_drive_and_has_the_key() {
    let (bed, server) = bed("drive-set");
    assert_eq!(own(&bed, Order::SetDrive { drive: drive() }), done(Done::DriveSet(Copying::WaitsForKey)));
    assert_eq!(private(&bed, DRIVE), json!({
        "version": 2, "storage": "azlin://203.0.113.7:12611/ab?map=cd", "cluster": "eu1", "space": SPACE, "key": OPEN_KEY,
    }));
    assert_eq!(private(&bed, SEAL_TO), json!({
        "version": 2, "storage": { "root": "cd".repeat(48), "cluster": "eu1" }, "space": SPACE, "request": REQUEST, "key": "QUJD",
    }));
    assert!(server.running.borrow().is_empty());

    assert_eq!(own(&bed, key(FIRST)), done(Done::KeyKept));
    assert_eq!((server.running.borrow().len(), server.enabled.borrow().len()), (2, 2));
    assert_eq!(own(&bed, Order::SetDrive { drive: drive() }), done(Done::DriveSet(Copying::Started)));
    server.fails.borrow_mut().insert("systemctl restart");
    assert_eq!(own(&bed, Order::SetDrive { drive: drive() }), stopped(No::NotStarted, Left::Changed));
}

/// Whoever set the drive may have left since. The list of what sends mail elsewhere names the storage, and the key that opens the copies.
#[test]
fn the_storage_and_the_key_of_the_copies_are_listed() {
    let (bed, _server) = bed("drive-listed");
    let place = bed.owned.bed.home.place();
    let listed = |to: &[&str]| Ok(to.iter().map(|to| Sender { name: SPACE.into(), to: vec![(*to).into()] }).collect());
    let key = format!("key {}", &Digest::of(b"QUJD").to_string()[..32]);
    let (storage, key) = ("eu1 azlin://203.0.113.7:12611", key.as_str());
    assert_eq!(copies(place), Ok(Vec::new()));
    assert_eq!(own(&bed, Order::SetDrive { drive: drive() }), done(Done::DriveSet(Copying::WaitsForKey)));
    assert_eq!(copies(place), listed(&[storage, key]));
    // one without the other is listed too: an order that stopped between the two files left it
    let seal_to = bed.owned.bed.text(SEAL_TO);
    fs::remove_file(bed.owned.bed.at(SEAL_TO)).unwrap();
    assert_eq!(copies(place), listed(&[storage]));
    bed.owned.bed.put(SEAL_TO, &seal_to);
    fs::remove_file(bed.owned.bed.at(DRIVE)).unwrap();
    assert_eq!(copies(place), listed(&[key]));
    // what cannot be read is not called empty
    bed.owned.bed.put(DRIVE, "{");
    assert_eq!(copies(place), Err(No::NotRead));
}

#[test]
fn the_server_shows_the_key_with_which_it_signs() {
    let (bed, server) = bed("drive-sender");
    *server.says.borrow_mut() = Said::Code { code: 0, printed: "SENDER=QUJDRA==\n".to_string() };
    let key = Base64::try_from("QUJDRA==".to_string()).unwrap();
    assert_eq!(own(&bed, Order::ShowSender), done(Done::Sender(key)));
    assert_eq!(server.calls.borrow().iter().filter(|call| call.ends_with("-- /usr/local/bin/azdrive deliver key")).count(), 1);
    // whatever a program prints there is a key or nothing
    for printed in ["", "usage: azdrive deliver run|once\n", "SENDER=\n", "SENDER=$(reboot)\n"] {
        *server.says.borrow_mut() = Said::Code { code: 0, printed: printed.to_string() };
        assert_eq!(own(&bed, Order::ShowSender), no(No::OldProgram), "{printed:?}");
    }
    *server.says.borrow_mut() = Said::Code { code: 1, printed: String::new() };
    assert_eq!(own(&bed, Order::ShowSender), no(No::Refused));
    *server.says.borrow_mut() = Said::NoAnswer;
    assert!(matches!(own(&bed, Order::ShowSender), Ended::NotKnown(_)));
}

#[test]
fn a_rule_says_what_becomes_of_the_mail() {
    let (bed, server) = bed("drive-rules");
    let day = Seconds::try_from(86_400).unwrap();
    let rules = BTreeMap::from([
        (address("anna@example.org"), Then::Stays),
        (address("bob@example.org"), Then::Goes { after: day, old: OldMail::Stays }),
        (address("clara@example.org"), Then::Goes { after: day, old: OldMail::Goes }),
    ]);
    assert_eq!(own(&bed, Order::SetRules { rules: Rules::try_from(rules).unwrap() }), done(Done::RulesSet));
    let rule = |address: &str, goes: bool, seconds: u64, backlog: &str| {
        let file = format!("/etc/azlin/mailboxes/{address}.secret");
        json!({ "address": address, "login": address, "password_file": file, "delete_after_sync": goes, "delay_seconds": seconds, "backlog": backlog })
    };
    let expected = [rule("anna@example.org", false, 0, "copy"), rule("bob@example.org", true, 86_400, "copy"), rule("clara@example.org", true, 86_400, "copy_delete")];
    assert_eq!(private(&bed, RULES), json!({ "version": 1, "mailboxes": expected }));
    assert_eq!(called(&server, "systemctl try-restart azlin-deliver.service"), 1);

    server.fails.borrow_mut().insert("systemctl try-restart");
    assert_eq!(own(&bed, Order::SetRules { rules: Rules::default() }), stopped(No::NotStarted, Left::Changed));
    assert_eq!(private(&bed, RULES)["mailboxes"], json!([]));
}

#[test]
fn a_key_is_locked_before_it_is_written() {
    let (bed, server) = bed("drive-key");
    assert_eq!(own(&bed, key(FIRST)), done(Done::KeyKept));
    let locked = bed.owned.bed.text(KEY);
    let open: Value = serde_json::from_str(&server.open.borrow()[&locked]).unwrap();
    assert_eq!(open, json!({ "version": 2, "account": TEAM, "member": FIRST, "key": SECRET }));
    assert_eq!(bed.owned.bed.text(KEY_LINES), format!("[Service]\nLoadCredentialEncrypted=drive-key:{KEY}\n"));
    assert!(!server.has(KEY_NEW));
    assert_eq!(fs::metadata(bed.owned.bed.at(KEY)).unwrap().permissions().mode() & 0o7777, 0o600);
}

#[test]
fn a_text_that_is_no_key_goes_nowhere() {
    let (bed, server) = bed("drive-key-unfit");
    // nothing, half a byte, other letters, and a line break
    for unfit in ["", "abc", "zz", "AB", "a\n", "a'b\"c$(reboot)`id`"] {
        assert_eq!(own(&bed, key_of(FIRST, unfit)), no(No::KeyUnfit), "{unfit:?}");
    }
    assert!(server.calls.borrow().is_empty());
    server.fails.borrow_mut().insert("systemd-creds");
    assert_eq!(own(&bed, key(FIRST)), no(No::NoSeal));
    assert!(!server.has(KEY) && !server.has(KEY_NEW));
}

#[test]
fn a_key_that_the_storage_does_not_take_leaves_the_old_one_in_use() {
    let (bed, server) = bed("drive-key-refused");
    assert_eq!(own(&bed, key(FIRST)), done(Done::KeyKept));
    let (locked, starts) = (bed.owned.bed.text(KEY), called(&server, "systemctl restart"));
    for (code, printed, why) in [
        // one from before servers signed in with a key of their own
        (0, "AZ-KEY=ok\nKEY_REACH=drop\nAZ-STATE=unchanged\n", No::OldProgram),
        (2, "AZ-STATE=drift\nAZ-DRIFT=link-bad:version\n", No::OldProgram),
        (2, "AZ-STATE=drift\nAZ-DRIFT=program-too-old\n", No::OldProgram),
        (2, "AZ-MISSING=link-missing\nAZ-STATE=needed\n", No::NoDrive),
        (2, "AZ-STATE=drift\nAZ-DRIFT=link-bad:storage\n", No::NoDrive),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=storage-denied\n", No::Storage(StorageSays::Denied)),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=storage-down\n", No::Storage(StorageSays::Down)),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=storage-other\n", No::Storage(StorageSays::OtherStorage)),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=storage-readonly\n", No::Storage(StorageSays::Full)),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=something-new\n", No::Storage(StorageSays::Other)),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=key-bad\n", No::KeyUnfit),
        (2, "STORAGE=eu1\nAZ-STATE=drift\nAZ-DRIFT=key-missing\n", No::KeyNotOpened),
        (1, "", No::KeyNotOpened),
        (243, "", No::KeyNotOpened),
    ] {
        *server.about_key.borrow_mut() = (code, printed.to_string());
        assert_eq!(own(&bed, key(SECOND)), no(why), "{code} {printed}");
        assert!(!server.has(KEY_NEW), "{printed}");
    }
    assert_eq!((bed.owned.bed.text(KEY), called(&server, "systemctl restart")), (locked, starts));
}

#[test]
fn a_key_with_which_a_service_ends_goes_back() {
    let (bed, server) = bed("drive-key-back");
    *server.ends_with.borrow_mut() = Some(SECOND);
    // there was none before, so both services are off again
    assert_eq!(own(&bed, key(SECOND)), stopped(No::DidNotStay, Left::AsBefore));
    assert!(!server.has(KEY) && !server.has(KEY_LINES) && server.running.borrow().is_empty() && server.enabled.borrow().is_empty());

    assert_eq!(own(&bed, key(FIRST)), done(Done::KeyKept));
    assert_eq!(own(&bed, key(SECOND)), stopped(No::DidNotStay, Left::AsBefore));
    assert_eq!((server.member().as_deref(), server.running.borrow().len()), (Some(FIRST), 2));

    // systemd opens no key any more, so nobody knows whether the old one is in use
    server.opens.set(false);
    assert_eq!(own(&bed, key(THIRD)), stopped(No::KeyNotOpened, Left::NotKnown));
    assert_eq!(server.member().as_deref(), Some(FIRST));
}

#[test]
fn a_key_is_gone_when_both_services_have_ended() {
    let (bed, server) = bed("drive-key-take");
    assert_eq!(own(&bed, key(FIRST)), done(Done::KeyKept));
    server.fails.borrow_mut().insert("systemctl disable --now --quiet azlin-sync.service");
    assert_eq!(own(&bed, Order::TakeKey), stopped(No::StillRuns, Left::Changed));
    server.fails.borrow_mut().clear();
    assert_eq!(own(&bed, Order::TakeKey), done(Done::KeyTaken));
    assert!([KEY, KEY_NEW, KEY_LINES, OPEN_KEY].iter().all(|path| !server.has(path)));
    // once more is no error
    assert_eq!(own(&bed, Order::TakeKey), done(Done::KeyTaken));
}

#[test]
fn a_look_changes_nothing_and_says_what_it_does_not_know() {
    let (bed, server) = bed("drive-look");
    server.running.borrow_mut().insert(READS.service.to_string());
    *server.says.borrow_mut() = Said::Code { code: 0, printed: "{\"state\":\"ok\"}\n".to_string() };
    let look = || {
        let Ended::Done(crate::Done::Drive(Done::Looked(Looked::There(services)))) = own(&bed, Order::Look) else { panic!("no look") };
        services
    };
    let services = look();
    let status = Seen::Known("{\"state\":\"ok\"}\n".to_string());
    assert_eq!(services.reads, Service { runs: Seen::Known(Runs::Yes), status: status.clone() });
    assert_eq!(services.sends, Service { runs: Seen::Known(Runs::No), status: status.clone() });
    assert_eq!(services.record, status);
    assert!(matches!(services.now, Seen::Known(1..)));
    assert_eq!(services.version, Seen::Known("azdrive 0.5.0".into()));
    for says in [Said::Code { code: 1, printed: "half".to_string() }, Said::NoAnswer] {
        *server.says.borrow_mut() = says;
        let services = look();
        assert_eq!((services.reads.status, services.record), (Seen::NotKnown, Seen::NotKnown));
    }
    assert!(server.calls.borrow().iter().all(|call| call.starts_with("systemctl is-active") || call.starts_with("systemd-run")));
}

#[test]
fn nothing_of_a_mailbox_is_deleted_until_the_other_order() {
    let (bed, server) = bed("drive-hold");
    let anna = || address("anna@example.org");
    assert_eq!(own(&bed, Order::StopDeleting { address: anna() }), done(Done::DeletingStopped));
    assert_eq!(own(&bed, Order::GoOnDeleting { address: anna() }), done(Done::DeletingGoesOn));
    let ends = |end: &str| server.calls.borrow().iter().filter(|call| call.ends_with(end)).count();
    assert_eq!((ends("deliver hold --mailbox anna@example.org"), ends("deliver release --mailbox anna@example.org")), (1, 1));
    *server.says.borrow_mut() = Said::Code { code: 2, printed: String::new() };
    assert_eq!(own(&bed, Order::StopDeleting { address: anna() }), no(No::Refused));
    *server.says.borrow_mut() = Said::NoAnswer;
    assert!(matches!(own(&bed, Order::StopDeleting { address: anna() }), Ended::NotKnown(_)));
}

/// An order with its file behind it, as the app sends it.
fn back(bed: &Bed, mail: &[u8]) -> Ended<crate::Done, RootNo> {
    let order = Order::BringBack { address: address("anna@example.org"), sha384: Digest::of(mail), bytes: mail.len() as u64 };
    let bytes = [&bed.owned.bytes(&Act::Own(RootOrder::Drive(order)))[..], mail].concat();
    azlin_orders::testing::read(&bed.owned.take(&bytes))
}

#[test]
fn mail_comes_back_while_the_copying_stands() {
    let (bed, server) = bed("drive-back");
    let printed = "RESTORED=2\nPRESENT=1\nFAILED=0\n".to_string();
    *server.says.borrow_mut() = Said::Code { code: 0, printed };
    let counts = |copying| done(Done::Back(Back { restored: 2, present: 1, failed: 0, copying }));
    // it was off, and stays off
    assert_eq!(back(&bed, b"three messages"), counts(Again::AsBefore));
    assert_eq!((server.mail.borrow().as_slice(), called(&server, "systemctl start")), (&b"three messages"[..], 0));

    assert_eq!(own(&bed, key(FIRST)), done(Done::KeyKept));
    assert_eq!(back(&bed, b"three messages"), counts(Again::AsBefore));
    assert!(server.running.borrow().contains(READS.service));
    server.fails.borrow_mut().insert("systemctl start");
    assert_eq!(back(&bed, b"three messages"), counts(Again::Stands));
    // two at a time cannot write the record of the messages
    let runs = called(&server, "systemd-run");
    server.fails.borrow_mut().insert("systemctl stop azlin-deliver.service");
    assert_eq!(back(&bed, b"three messages"), no(No::StillRuns));
    assert_eq!(called(&server, "systemd-run"), runs);
}

/// When the new version is worse, the mailboxes are again as they were before the upgrade. The messages would be gone, and the app would have said that they
/// are back.
#[test]
fn no_mail_comes_back_while_an_upgrade_works() {
    const PLAN: &str = "/var/lib/azlin-root/mail/upgrade";
    let (bed, server) = bed("drive-back-upgrade");
    for folder in ["/var/lib/azlin-root", "/var/lib/azlin-root/mail"] {
        bed.owned.bed.home.place().make_folder(Path::new(folder), 0o700).unwrap();
    }
    *server.says.borrow_mut() = Said::Code { code: 0, printed: "RESTORED=1\nPRESENT=0\nFAILED=0\n".to_string() };
    let plan = json!({ "from": "1.3.0", "to": "1.4.0", "began": 1_790_000_000_u64, "was": { "ports": [25], "domains": [] }, "stage": "started", "trouble": [] });
    bed.owned.bed.put(PLAN, &plan.to_string());
    assert_eq!(back(&bed, b"one message"), no(No::Mailbox(MailboxSays::Upgrading)));
    // a file that nobody can read is no yes
    bed.owned.bed.put(PLAN, "{");
    assert_eq!(back(&bed, b"one message"), no(No::NotRead));
    assert_eq!((called(&server, "systemctl stop"), called(&server, "systemd-run")), (0, 0));
    bed.owned.bed.home.place().remove(Path::new(PLAN)).unwrap();
    assert!(matches!(back(&bed, b"one message"), Ended::Done(_)));
}

#[test]
fn mail_that_does_not_go_back_says_why() {
    let (bed, server) = bed("drive-back-no");
    for (printed, why) in [
        ("AZ-ERROR=mailbox-unknown\n", MailboxSays::NoRule),
        ("AZ-ERROR=password-bad:anna\n", MailboxSays::Password),
        ("AZ-ERROR=jmap-down\n", MailboxSays::Down),
        ("RESTORED=5\nAZ-ERROR=jmap-quota\n", MailboxSays::TooMuch),
        ("RESTORED=5\nPRESENT=x\nFAILED=0\n", MailboxSays::Other),
        ("", MailboxSays::Other),
    ] {
        *server.says.borrow_mut() = Said::Code { code: 1, printed: printed.to_string() };
        assert_eq!(back(&bed, b"mail"), stopped(No::Mailbox(why), Left::Changed), "{printed}");
    }
    *server.says.borrow_mut() = Said::NoAnswer;
    assert!(matches!(back(&bed, b"mail"), Ended::NotKnown(_)));
    // without its file the order is none
    let runs = called(&server, "systemd-run");
    let order = Order::BringBack { address: address("anna@example.org"), sha384: Digest::of(APP), bytes: APP.len() as u64 };
    assert!(matches!(own(&bed, order), Ended::Refused(_)));
    assert_eq!(called(&server, "systemd-run"), runs);
}
