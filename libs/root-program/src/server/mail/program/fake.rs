//! A server on which a mail server can be set up: the programs of the system and the mail server itself are functions, and the files are real ones in the
//! folder of the test.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::{server::Place, Act, Attached, Digest, Ended};
use azlin_run_program::Input;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{super::Posted, archive::archive_test::{entry_of, packed}};
use crate::{
    mail::{
        program::{Order, Version},
        No,
    },
    names::DnsName,
    server::{
        bed::{Bed, Server},
        mail::MailServer,
        system::{text_of, Answered, Said, System},
    },
    No as RootNo, Order as RootOrder,
};

/// The number of the account of the mail server.
const MAIL: u32 = 998;
pub const PASSWD: &str = "/etc/passwd";
pub const VERSION: Version = Version { major: 1, minor: 4, patch: 0 };

pub fn name(text: &str) -> DnsName {
    DnsName::try_from(text.to_string()).unwrap()
}

/// How the mail server runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    /// As its service, at the ports of its settings.
    Service,
    /// For its first settings.
    Recovery,
}

pub struct World {
    system: Rc<Server>,
    place: Place,
    pub mode: Cell<Mode>,
    /// The settings that it keeps, by their kind and their id.
    pub kept: RefCell<BTreeMap<String, BTreeMap<String, Value>>>,
    /// What `--version` prints.
    pub says: RefCell<String>,
    /// Commands that end with an error, by their beginning.
    pub fails: RefCell<BTreeSet<&'static str>>,
    /// Commands that get no answer, by their beginning.
    pub no_answer: RefCell<BTreeSet<&'static str>>,
    /// The kind of setting that it does not take.
    pub refuses: Cell<Option<&'static str>>,
    /// The kind of setting after which the connection ends without an answer.
    pub silent: Cell<Option<&'static str>>,
    pub calls: RefCell<Vec<String>>,
    /// Every change of a setting, in order.
    pub changes: RefCell<Vec<String>>,
    /// Whether the service starts with the machine.
    pub enabled: Cell<bool>,
    /// Whether a rule of the kernel keeps others away from the mail server.
    pub alone: Cell<bool>,
    /// What is wrong with the version 1.5.0.
    pub newer: Cell<Newer>,
    /// All letters that it took. A server that sent one does not send it again.
    pub took: RefCell<Vec<String>>,
    /// The call with this number ends with an error, counted from now on.
    pub fails_at: Cell<Option<usize>>,
    /// At the call with this number the power goes, before it is carried out.
    pub off_at: Cell<Option<usize>>,
    /// How large its data are, in kilobytes.
    pub size: Cell<u64>,
    /// What somebody does while its data are copied, once.
    pub during_copy: RefCell<Option<Box<dyn FnOnce()>>>,
}

/// How a newer version is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Newer {
    Good,
    /// It starts, and says nothing.
    Silent,
    /// It ends by itself, again and again.
    Falls,
    /// It changes the data and forgets a domain.
    ForgetsDomain,
    /// It does not listen at this port.
    WithoutPort(u16),
}

pub const NEWER: Version = Version { major: 1, minor: 5, patch: 0 };
/// What a call says when the power goes.
pub const POWER: &str = "the power is gone";
const KEPT: &str = "/var/lib/stalwart/data/kept";
/// The kind under which the letters are kept.
const LETTERS: &str = "letters";

impl World {
    pub fn called(&self, begin: &str) -> usize {
        self.calls.borrow().iter().filter(|call| call.starts_with(begin)).count()
    }

    pub fn ids(&self, kind: &str) -> Vec<String> {
        self.kept.borrow().get(kind).map(|all| all.keys().cloned().collect()).unwrap_or_default()
    }

    pub fn named(&self, kind: &str) -> BTreeSet<String> {
        self.kept.borrow().get(kind).map(|all| all.values().map(|one| one["name"].as_str().unwrap().to_string()).collect()).unwrap_or_default()
    }

    /// The ports of the listeners, as the kernel lists them.
    pub fn listen(&self, user: u32, ports: &[u16]) {
        let mut table = String::from("head\n");
        for port in ports {
            table.push_str(&format!("0: 00000000:{port:04X} 00000000:0000 0A 0:0 0:0 0 {user} 0 {} 1\n", 9000 + u32::from(*port)));
        }
        fs::write(self.place.at(Path::new("/proc/net/tcp")), table).unwrap();
    }

    fn version(&self) -> String {
        let unit = fs::read_to_string(self.place.at(Path::new("/etc/systemd/system/stalwart.service"))).unwrap();
        unit.split_once("ExecStart=/opt/stalwart/").unwrap().1.split_once('/').unwrap().0.to_string()
    }

    fn is_newer(&self) -> bool {
        self.version() == NEWER.to_string()
    }

    /// A letter arrives, when somebody can reach the mail server.
    fn letter(&self) {
        if self.mode.get() == Mode::Service && !self.alone.get() {
            let mut took = self.took.borrow_mut();
            let letter = format!("letter {}", took.len());
            self.kept.borrow_mut().entry(LETTERS.to_string()).or_default().insert(letter.clone(), json!({}));
            took.push(letter);
        }
    }

    /// The letters that it has now.
    pub fn letters(&self) -> Vec<String> {
        self.ids(LETTERS)
    }

    /// The power went and came back: what was in memory is gone, and what starts with the machine starts.
    pub fn starts_anew(&self) {
        self.off_at.set(None);
        self.alone.set(false);
        self.now_in(Mode::Off);
        if self.enabled.get() {
            self.started();
        }
    }

    fn now_in(&self, mode: Mode) {
        let data = self.place.at(Path::new(KEPT));
        if self.mode.get() != Mode::Off {
            fs::write(&data, serde_json::to_vec(&*self.kept.borrow()).unwrap()).unwrap();
        }
        self.mode.set(mode);
        if mode != Mode::Off && data.exists() {
            *self.kept.borrow_mut() = serde_json::from_slice(&fs::read(&data).unwrap()).unwrap();
        }
        if mode != Mode::Service {
            return self.listen(0, &[22]);
        }
        if self.is_newer() && self.newer.get() == Newer::ForgetsDomain {
            self.kept.borrow_mut().remove("x:Domain");
        }
        self.serve();
        self.letter();
    }

    /// Opens its ports, with what it makes by itself.
    fn serve(&self) {
        let mut kept = self.kept.borrow_mut();
        let listeners = kept.entry("x:NetworkListener".to_string()).or_default();
        if listeners.is_empty() {
            // a mail server that was told nothing lets everybody at its administration
            for (name, bind) in [("smtp", "[::]:25"), ("https", "[::]:443"), ("http", "[::]:8080")] {
                listeners.insert(name.to_string(), json!({ "name": name, "bind": { bind: true } }));
            }
        }
        let binds = listeners.values().map(|one| one["bind"].as_object().unwrap().keys().next().unwrap().clone());
        let mut ports: Vec<u16> = binds.map(|bind| bind.rsplit(':').next().unwrap().parse().unwrap()).collect();
        match self.newer.get() {
            Newer::WithoutPort(port) if self.is_newer() => ports.retain(|one| *one != port),
            Newer::Good | Newer::Silent | Newer::Falls | Newer::ForgetsDomain | Newer::WithoutPort(_) => {}
        }
        // it makes the keys of a domain by itself, when it runs as a service
        let domains: Vec<String> = kept.get("x:Domain").map(|all| all.keys().cloned().collect()).unwrap_or_default();
        for domain in domains {
            let key = json!({ "@type": "Dkim1RsaSha256", "selector": "v1-rsa", "publicKey": "QUJD", "stage": "active", "domainId": domain });
            kept.entry("x:DkimSignature".to_string()).or_default().insert(format!("k-{domain}"), key);
        }
        drop(kept);
        self.listen(MAIL, &ports);
    }

    fn started(&self) -> Said {
        // a first start makes the folder of the data
        fs::create_dir_all(self.place.at(Path::new("/var/lib/stalwart/data"))).unwrap();
        self.now_in(Mode::Service);
        Answered::Well(String::new()).into()
    }

    fn service(&self, properties: &[&str], words: &[&str]) -> Said {
        let well = |printed: &str| Said::Code { code: 0, printed: printed.to_string() };
        match words {
            [_, "--version"] => {
                assert!(properties.contains(&"--property=DynamicUser=yes"), "never as root: {properties:?}");
                well(&self.says.borrow())
            }
            ["apt", "list", "--upgradable"] => {
                assert!(properties.contains(&"--property=DynamicUser=yes"), "never as root: {properties:?}");
                well("Listing...\nlibssl3/stable-security 3.5.4-1 amd64 [upgradable from: 3.5.1-1]\nnano/stable 8.4-1 amd64 [upgradable from: 8.3-1]\n")
            }
            ["useradd", .., account] => {
                let accounts = self.place.at(Path::new(PASSWD));
                fs::write(&accounts, format!("{}{account}:x:{MAIL}:{MAIL}::/var/lib/stalwart:/usr/sbin/nologin\n", fs::read_to_string(&accounts).unwrap())).unwrap();
                well("")
            }
            [_, "--config=/etc/stalwart/config.json"] => {
                for wanted in ["--unit=stalwart-recovery", "--property=RuntimeMaxSec=1h", "--property=User=stalwart", "--setenv=STALWART_RECOVERY_MODE_BIND=127.0.0.1"] {
                    assert!(properties.contains(&wanted), "{wanted} is not in {properties:?}");
                }
                // this run reads what the network sends as well as the service does, so it stands behind the same walls
                for wall in super::files::WALLS {
                    assert!(properties.contains(&format!("--property={wall}").as_str()), "{wall} is not in {properties:?}");
                }
                assert_eq!(self.mode.get(), Mode::Off, "two cannot have the data");
                fs::create_dir_all(self.place.at(Path::new("/var/lib/stalwart/data"))).unwrap();
                self.kept.borrow_mut().entry("x:Application".to_string()).or_default().entry("w".to_string()).or_insert_with(|| json!({ "enable": true }));
                self.now_in(Mode::Recovery);
                well("")
            }
            other => panic!("{other:?}"),
        }
    }

    fn setting(&self, method: &str, asked: &Value) -> Value {
        let (kind, verb) = method.split_once('/').unwrap();
        let mut all = self.kept.borrow_mut();
        let kept = all.entry(kind.to_string()).or_default();
        match verb {
            "query" => json!({ "ids": kept.keys().collect::<Vec<_>>() }),
            "get" => {
                let list = kept.iter().map(|(id, one)| {
                    let mut one = one.clone();
                    one["id"] = json!(id);
                    one
                });
                json!({ "list": list.collect::<Vec<_>>() })
            }
            "set" => {
                self.changes.borrow_mut().push(kind.to_string());
                let refused = |what: &str, id: &str| json!({ what: { id: { "type": "invalidProperties" } } });
                if let Some(new) = asked.get("create") {
                    if self.refuses.get() == Some(kind) {
                        return refused("notCreated", "new");
                    }
                    let id = (0..).map(|number| format!("n{number}")).find(|id| !kept.contains_key(id)).unwrap();
                    kept.insert(id.clone(), new["new"].clone());
                    return json!({ "created": { "new": { "id": id } } });
                }
                let (id, change) = asked["update"].as_object().unwrap().iter().next().unwrap();
                if self.refuses.get() == Some(kind) {
                    return refused("notUpdated", id);
                }
                let one = kept.entry(id.clone()).or_insert_with(|| json!({}));
                for (name, value) in change.as_object().unwrap() {
                    one[name] = value.clone();
                }
                json!({ "updated": { id: null } })
            }
            other => panic!("{other}"),
        }
    }
}

impl System for Rc<World> {
    fn path(&self, program: &str) -> Read<PathBuf> {
        self.system.path(program)
    }

    fn own_address(&self) -> Option<Ipv4Addr> {
        Some(Ipv4Addr::new(192, 0, 2, 7))
    }

    fn said(&self, program: &str, words: &[&str], input: Input, time: Duration) -> Said {
        let at = words.iter().position(|word| *word == "--").filter(|_| program == "systemd-run");
        let command = at.map_or_else(|| [&[program][..], words].concat(), |at| words[at + 1..].to_vec());
        let call = command.join(" ");
        self.calls.borrow_mut().push(call.clone());
        let is_next = |at: &Cell<Option<usize>>| {
            let next = at.get();
            at.set(next.and_then(|left| left.checked_sub(1)));
            next == Some(0)
        };
        assert!(!is_next(&self.off_at), "{POWER}");
        if is_next(&self.fails_at) {
            return Answered::Badly.into();
        }
        if self.fails.borrow().iter().any(|begin| call.starts_with(begin)) {
            return Answered::Badly.into();
        }
        if self.no_answer.borrow().iter().any(|begin| call.starts_with(begin)) {
            return Said::NoAnswer;
        }
        let well = || Said::from(Answered::Well(String::new()));
        match (&command[..], at) {
            (command, Some(at)) => self.service(&words[..at], command),
            (["df", "-P", "-k", "--", "/var/lib"], _) => {
                Answered::Well("Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/vda1 4000000 1000000 3000000 25% /\n".to_string()).into()
            }
            (["df", ..], _) => Answered::Badly.into(),
            (["systemctl", "restart", "stalwart.service"], _) => {
                self.now_in(Mode::Off);
                self.started()
            }
            (["systemctl", "start", "stalwart.service"], _) => match self.mode.get() {
                Mode::Service => well(),
                Mode::Off | Mode::Recovery => self.started(),
            },
            (["systemctl", "show", "--property=NRestarts", "stalwart.service"], _) => {
                let count = if self.is_newer() && self.newer.get() == Newer::Falls { 14 } else { 0 };
                Answered::Well(format!("NRestarts={count}\n")).into()
            }
            (["systemctl", "enable", "--quiet", "stalwart.service"], _) => {
                self.enabled.set(true);
                well()
            }
            (["systemctl", "disable", "--quiet", "stalwart.service"], _) => {
                self.enabled.set(false);
                well()
            }
            (["systemctl", "is-enabled", "--quiet", "stalwart.service"], _) if !self.enabled.get() => Answered::Badly.into(),
            (["du", "-s", "-k", "--", data], _) => Answered::Well(format!("{}\t{data}\n", self.size.get())).into(),
            (["cp", "--archive", "--reflink=auto", "--no-target-directory", "--", from, to], _) => {
                assert_eq!(self.mode.get(), Mode::Off, "a copy of data that change is none");
                let during = self.during_copy.borrow_mut().take();
                if let Some(during) = during {
                    during();
                }
                let (from, to) = (self.place.at(Path::new(from)), self.place.at(Path::new(to)));
                fs::create_dir_all(to.join("data")).unwrap();
                fs::copy(from.join("data/kept"), to.join("data/kept")).unwrap();
                well()
            }
            (["sync", ..], _) => well(),
            (["nft", "-f", "-"], _) if text_of(&input).contains("azlin_mail_test") => {
                // nobody comes in at its ports, and it calls nobody. With one of the two rules alone a letter still arrives or leaves
                let rules = text_of(&input);
                let keeps_out = rules.contains("iif != \"lo\" tcp dport { 25, 587, 465, 993, 80, 443 } drop");
                self.alone.set(keeps_out && rules.contains("oif != \"lo\" meta skuid 998 drop"));
                self.letter();
                well()
            }
            (["systemctl", "stop", "stalwart.service"], _) => {
                self.now_in(Mode::Off);
                well()
            }
            (["systemctl", "is-active", "--quiet", "stalwart-recovery.service"], _) => match self.mode.get() {
                Mode::Recovery => well(),
                Mode::Off | Mode::Service => Answered::Badly.into(),
            },
            (["systemctl", "stop", "stalwart-recovery.service"], _) => match self.mode.get() {
                Mode::Recovery => {
                    self.now_in(Mode::Off);
                    well()
                }
                Mode::Off | Mode::Service => Answered::Badly.into(),
            },
            (["systemctl", "disable", "--now", "--quiet", "stalwart.service"], _) => {
                self.enabled.set(false);
                self.now_in(Mode::Off);
                well()
            }
            (["systemctl", "is-active", "--quiet", "stalwart.service"], _) => match self.mode.get() {
                Mode::Service => well(),
                Mode::Off | Mode::Recovery => Answered::Badly.into(),
            },
            _ => self.system.said(program, words, input, time),
        }
    }

    fn wait(&self, _time: Duration) {}
}

impl MailServer for Rc<World> {
    fn post(&self, user: u32, login: &str, body: &[u8]) -> Posted {
        assert_eq!(user, MAIL);
        let answers = match self.mode.get() {
            Mode::Off => false,
            Mode::Recovery => true,
            Mode::Service => self.named("x:NetworkListener").contains("admin") && !(self.is_newer() && [Newer::Silent, Newer::Falls].contains(&self.newer.get())),
        };
        if !answers {
            return Posted::No(No::NotUp);
        }
        let file = fs::read_to_string(self.place.at(Path::new("/etc/stalwart/cli.env"))).unwrap();
        let password = file.lines().find_map(|line| line.strip_prefix("STALWART_PASSWORD=")).unwrap();
        assert_eq!(login, super::super::basic("admin", password).as_str());
        let request: Value = serde_json::from_slice(body).unwrap();
        let mut answers = Vec::new();
        for call in request["methodCalls"].as_array().unwrap() {
            let method = call[0].as_str().unwrap();
            let answer = self.setting(method, &call[1]);
            if method.ends_with("/set") && self.silent.get().is_some_and(|kind| method.starts_with(kind)) {
                return Posted::NotKnown;
            }
            answers.push(json!([method, answer, call[2]]));
        }
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": answers }).to_string().into_bytes()))
    }

    fn wait(&self) {}
}

/// A server without a mail server.
pub fn bed(name: &str) -> (Bed, Rc<World>) {
    let bed = Bed::new(name);
    bed.owned.bed.put(PASSWD, "root:x:0:0:root:/root:/bin/bash\n");
    fs::create_dir_all(bed.owned.bed.at("/var/lib")).unwrap();
    let world = Rc::new(World {
        system: bed.server.clone(),
        place: bed.owned.bed.home.place().clone(),
        mode: Cell::new(Mode::Off),
        kept: RefCell::new(BTreeMap::from([("x:Http".to_string(), BTreeMap::from([("singleton".to_string(), json!({ "allowedEndpoints": { "match": {}, "else": "200" } }))]))])),
        says: RefCell::new("1.4.0\n".to_string()),
        fails: RefCell::default(),
        no_answer: RefCell::default(),
        refuses: Cell::new(None),
        silent: Cell::new(None),
        calls: RefCell::default(),
        changes: RefCell::default(),
        enabled: Cell::new(false),
        alone: Cell::new(false),
        newer: Cell::new(Newer::Good),
        took: RefCell::default(),
        fails_at: Cell::new(None),
        off_at: Cell::new(None),
        size: Cell::new(1000),
        during_copy: RefCell::default(),
    });
    world.listen(0, &[22]);
    let mut work = bed.owned.work.borrow_mut();
    work.system = Box::new(world.clone());
    work.mail = Box::new(world.clone());
    drop(work);
    (bed, world)
}

pub fn own(bed: &Bed, order: Order) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(crate::mail::Order::Program(order)))
}

/// Gives the order with this file.
pub fn send(bed: &Bed, version: Version, file: &[u8]) -> Ended<crate::Done, RootNo> {
    let order = Order::Bring { version, sha384: Digest::of(file), bytes: file.len() as u64 };
    assert!(matches!(order.attached(), Attached::File { .. }));
    let bytes = [&bed.owned.bytes(&Act::Own(RootOrder::Mail(crate::mail::Order::Program(order))))[..], file].concat();
    azlin_orders::testing::read(&bed.owned.take(&bytes))
}

pub fn archive(program: &[u8]) -> Vec<u8> {
    packed(&[entry_of("LICENSE", b'0', b"AGPL"), entry_of("stalwart", b'0', program)])
}
