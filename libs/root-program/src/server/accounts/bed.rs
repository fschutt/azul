//! A server with accounts for the tests: root, clara and ben. The files are real ones in the folder of the test, the processes are files in its `/proc`, and
//! `systemctl`, `journalctl`, `getent` and `sshd` are functions.
//!
//! Clara is the user who runs the test, so that her files can be opened as hers. Only a test that runs as root can open files as somebody else. For all
//! others ben's folder is one that cannot be read.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::{self, Permissions},
    os::unix::fs::{chown, PermissionsExt as _},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::{
    server::{
        kernel,
        processes::{Process, Signal},
        CameBy, Place,
    },
    testing::Owned,
    Ended,
};
use azlin_run_program::Input;

use super::keys;
use crate::{
    accounts::{Done, KeyPrint, Login, No, Order},
    server::{
        mail::{MailServer, Posted},
        system::{text_of, Answered, Said, System},
        Root,
    },
    Done as RootDone, No as RootNo, Order as RootOrder,
};

pub const APP: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
pub const CLARA: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB";
pub const BEN: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgIC";
/// The process of the connection over which the orders come.
pub const OURS: u32 = 4711;
pub const BENS_NUMBER: u32 = 54_321;

/// Where the list of what was stopped is, for an account with this login and Clara's number.
pub fn claras_list(login: &str) -> String {
    format!("/var/lib/azlin-root/ended/{}-{}.json", claras_number(), &azlin_orders::Digest::of(login.as_bytes()).to_string()[..16])
}

pub fn claras_number() -> u32 {
    match kernel::user() {
        0 => 1001,
        user => user,
    }
}

pub fn print(key: &str) -> KeyPrint {
    keys::print(key.as_bytes()).unwrap()
}

#[derive(Clone, Copy)]
pub struct Unit {
    pub user: &'static str,
    pub file: &'static str,
    pub active: &'static str,
    pub started_by: &'static str,
}

pub struct Fake {
    place: RefCell<Option<Place>>,
    people: RefCell<String>,
    /// What sshd says beside the place of the key files.
    pub sshd: RefCell<String>,
    pub journal: RefCell<Vec<String>>,
    pub units: RefCell<BTreeMap<&'static str, Unit>>,
    /// Processes that do not end.
    pub stubborn: RefCell<BTreeSet<u32>>,
    /// What a program does while the order waits.
    pub meanwhile: RefCell<Option<Box<dyn Fn()>>>,
    pub fails: RefCell<BTreeSet<&'static str>>,
    pub calls: RefCell<Vec<String>>,
}

impl Fake {
    fn show(&self, names: &[&str]) -> String {
        let units = self.units.borrow();
        let mut text = String::new();
        let mut said = BTreeSet::new();
        for name in names {
            let of_the_pattern = units.keys().copied().filter(|unit| *name == "*.service" && unit.ends_with(".service"));
            for unit in of_the_pattern.chain([*name].into_iter().filter(|name| *name != "*.service")) {
                if said.insert(unit.to_string()) {
                    let about = units.get(unit).copied().unwrap_or(Unit { user: "", file: "", active: "inactive", started_by: "" });
                    text.push_str(&format!("Id={unit}\nUser={}\nTriggeredBy={}\nUnitFileState={}\nActiveState={}\n\n", about.user, about.started_by, about.file, about.active));
                }
            }
        }
        text
    }

    fn change(&self, names: &[&str], change: impl Fn(&mut Unit)) -> Answered {
        for name in names {
            if let Some(unit) = self.units.borrow_mut().get_mut(*name) {
                change(unit);
            }
        }
        Answered::Well(String::new())
    }

    fn systemctl(&self, words: &[&str]) -> Answered {
        match words {
            ["list-unit-files", ..] => {
                Answered::Well(self.units.borrow().iter().filter(|(_, unit)| unit.file == "enabled").map(|(name, _)| format!("{name} enabled enabled\n")).collect::<String>() + "getty@.service enabled enabled\n")
            }
            ["show", .., "--"] => panic!("asks about all units"),
            ["show", rest @ ..] => {
                let names = rest.iter().position(|word| *word == "--").map(|at| &rest[at + 1..]).unwrap();
                assert!(names.iter().all(|name| !name.contains("@.")), "{names:?}");
                Answered::Well(self.show(names))
            }
            ["disable", "--quiet", "--", names @ ..] => self.change(names, |unit| unit.file = "disabled"),
            ["stop", "--quiet", "--", names @ ..] => self.change(names, |unit| unit.active = "inactive"),
            ["enable", "--now", "--quiet", "--", names @ ..] => self.change(names, |unit| (unit.file, unit.active) = ("enabled", "active")),
            ["enable", "--quiet", "--", names @ ..] => self.change(names, |unit| unit.file = "enabled"),
            ["start", "--quiet", "--", names @ ..] => self.change(names, |unit| unit.active = "active"),
            other => panic!("{other:?}"),
        }
    }
}

impl Fake {
    fn answer(&self, program: &str, words: &[&str], _input: &str) -> Answered {
        let call = [&[program][..], words].concat().join(" ");
        self.calls.borrow_mut().push(call.clone());
        if self.fails.borrow().iter().any(|begin| call.starts_with(begin)) {
            return Answered::Badly;
        }
        match (program, words) {
            ("getent", ["passwd"]) => Answered::Well(self.people.borrow().clone()),
            ("sshd", ["-T", "-C", _]) => Answered::Well(format!(
                "port 22\nlistenaddress [::]:22\npubkeyauthentication yes\npasswordauthentication no\nkbdinteractiveauthentication no\nauthenticationmethods any\nauthorizedkeysfile .ssh/authorized_keys /etc/ssh/keys/%u\n{}",
                self.sshd.borrow()
            )),
            ("journalctl", words) => {
                let is_asked = |line: &&String| words.iter().any(|word| word.strip_prefix("_PID=").is_some_and(|number| line.contains(&format!("\"_PID\":\"{number}\""))));
                Answered::Well(self.journal.borrow().iter().filter(is_asked).cloned().collect())
            }
            ("systemctl", words) => self.systemctl(words),
            other => panic!("{other:?}"),
        }
    }
}

impl System for Rc<Fake> {
    fn path(&self, program: &str) -> Read<PathBuf> {
        Read::Known(Path::new("/usr/bin").join(program))
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        self.answer(program, words, text_of(&input)).into()
    }

    fn end(&self, proc: &Path, process: &Process, signal: Signal) -> Read<()> {
        self.calls.borrow_mut().push(format!("{signal:?} {}", process.number));
        if !self.stubborn.borrow().contains(&process.number) {
            fs::remove_dir_all(proc.join(process.number.to_string())).unwrap();
        }
        Read::Known(())
    }

    fn wait(&self, _time: Duration) {
        if let Some(meanwhile) = &*self.meanwhile.borrow() {
            meanwhile();
        }
    }
}

struct NoMail;

impl MailServer for NoMail {
    fn post(&self, _user: u32, _login: &str, _body: &[u8]) -> Posted {
        Posted::No(crate::mail::No::NotUp)
    }
}

pub struct Bed {
    pub owned: Owned<Root>,
    pub server: Rc<Fake>,
}

impl Bed {
    /// Root signs in with the key of the app. Clara has a key and is signed in with it (4800). Ben's folder is his own.
    pub fn new(name: &str) -> Bed {
        let clara = claras_number();
        let people = format!(
            "root:x:0:0:root:/root:/bin/bash\nsshd:x:104:65534::/run/sshd:/usr/sbin/nologin\nclara:x:{clara}:{clara}:Clara:/home/clara:/bin/bash\nben:x:{BENS_NUMBER}:{BENS_NUMBER}::/home/ben:/bin/sh\n"
        );
        let server = Rc::new(Fake {
            place: RefCell::new(None),
            people: RefCell::new(people),
            sshd: RefCell::default(),
            journal: RefCell::default(),
            units: RefCell::default(),
            stubborn: RefCell::default(),
            meanwhile: RefCell::new(None),
            fails: RefCell::default(),
            calls: RefCell::default(),
        });
        let owned = Owned::new(name, Root { system: Box::new(server.clone()), mail: Box::new(NoMail), proc: PathBuf::from("/nowhere") });
        *server.place.borrow_mut() = Some(owned.bed.home.place().clone());
        owned.work.borrow_mut().proc = owned.bed.at("/proc");
        let bed = Bed { owned, server };
        for folder in ["/root", "/root/.ssh", "/home", "/etc/ssh", "/proc", "/var/spool", "/var/spool/cron", "/var/lib/systemd", "/var/lib/systemd/linger"] {
            bed.place().make_folder(Path::new(folder), 0o755).unwrap();
        }
        bed.owned.bed.put("/etc/ssh/sshd_config", "Include /etc/ssh/sshd_config.d/*.conf\n");
        bed.owned.bed.put("/etc/shadow", "root:*:1::::::\n");
        bed.owned.bed.put("/root/.ssh/authorized_keys", &format!("ssh-ed25519 {APP} azlin-workspace\n"));
        bed.folder("/var/spool/cron/crontabs", 0o1730);
        bed.folder("/home/clara", 0o775);
        bed.folder("/home/clara/.ssh", 0o700);
        bed.claras("/home/clara/.ssh/authorized_keys", &format!("# hers\nssh-ed25519 {CLARA} clara@laptop\n"));
        bed.process(1, "systemd", 0, 0, "/sbin/init", "/init.scope");
        bed.process(700, "sshd", 1, 0, "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups", "/system.slice/ssh.service");
        bed.connection(OURS, 0, "root", Some(APP));
        bed.connection(4800, clara, "clara", Some(CLARA));
        bed.owned.bed.machine.came_by.set(Read::Known(CameBy { process: OURS, user: 0 }));
        bed
    }

    pub fn place(&self) -> &Place {
        self.owned.bed.home.place()
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.owned.bed.at(path)
    }

    /// A folder with this mode, which is clara's when it is below `/home`.
    pub fn folder(&self, path: &str, mode: u32) {
        let at = self.at(path);
        fs::create_dir_all(&at).unwrap();
        fs::set_permissions(&at, Permissions::from_mode(mode)).unwrap();
        self.is_claras(path);
    }

    fn is_claras(&self, path: &str) {
        if kernel::user() == 0 && !path.starts_with("/var/spool/cron/crontabs") {
            chown(self.at(path), Some(claras_number()), Some(claras_number())).unwrap();
        }
    }

    pub fn claras(&self, path: &str, text: &str) {
        fs::write(self.at(path), text).unwrap();
        fs::set_permissions(self.at(path), Permissions::from_mode(0o600)).unwrap();
        self.is_claras(path);
    }

    pub fn text(&self, path: &str) -> String {
        self.owned.bed.text(path)
    }

    pub fn has(&self, path: &str) -> bool {
        fs::symlink_metadata(self.at(path)).is_ok()
    }

    pub fn process(&self, number: u32, name: &str, parent: u32, user: u32, title: &str, group: &str) {
        let folder = self.at(&format!("/proc/{number}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("stat"), format!("{number} ({name}) S {parent} 1 1 0 -1 1 1 2 3 4 5 6 7 8 20 0 1 0 500 1 2\n")).unwrap();
        fs::write(folder.join("status"), format!("Name:\t{name}\nState:\tS (sleeping)\nUid:\t{user}\t{user}\t{user}\t{user}\n")).unwrap();
        fs::write(folder.join("cmdline"), format!("{title}\0")).unwrap();
        fs::write(folder.join("cgroup"), format!("0::{group}\n")).unwrap();
    }

    /// A connection with the processes that sshd has for it, and the line in the journal when it says a key.
    pub fn connection(&self, number: u32, user: u32, login: &str, key: Option<&str>) {
        let group = format!("/user.slice/user-{user}.slice/session-{number}.scope");
        self.process(number, "sshd-session", 700, 0, &format!("sshd-session: {login} [priv]"), &group);
        let parent = if user == 0 { number } else { number + 1 };
        if user != 0 {
            self.process(parent, "sshd-session", number, user, &format!("sshd-session: {login}@pts/0"), &group);
        }
        self.process(number + 2, "sh", parent, user, "-sh", &group);
        if let Some(key) = key {
            self.wrote(number, 6_000, &format!("Accepted publickey for {login} from 192.0.2.7 port 50412 ssh2: ED25519 {}", print(key).as_str()));
        }
    }

    /// sshd wrote this line, so many milliseconds after the start of the server. The processes of the bed began after five seconds.
    pub fn wrote(&self, process: u32, at: u64, message: &str) {
        let line = serde_json::json!({ "MESSAGE": message, "_PID": process.to_string(), "__MONOTONIC_TIMESTAMP": (at * 1000).to_string(), "__CURSOR": "s=1" });
        self.server.journal.borrow_mut().push(format!("{line}\n"));
    }

    pub fn order(&self, order: Order) -> Ended<RootDone, RootNo> {
        self.server.calls.borrow_mut().clear();
        self.owned.own(RootOrder::Accounts(order))
    }

    pub fn done(&self, order: Order) -> Done {
        match self.order(order) {
            Ended::Done(RootDone::Accounts(done)) => done,
            other => panic!("{other:?}"),
        }
    }

    pub fn no(&self, order: Order) -> No {
        match self.order(order) {
            Ended::No(RootNo::Accounts(no)) => no,
            other => panic!("{other:?}"),
        }
    }

    pub fn called(&self, call: &str) -> usize {
        self.server.calls.borrow().iter().filter(|found| found.starts_with(call)).count()
    }
}

pub fn login(name: &str) -> Login {
    Login::try_from(name.to_string()).unwrap()
}
