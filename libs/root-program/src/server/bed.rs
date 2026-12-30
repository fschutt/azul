//! A server for the tests: `sshd`, `nft`, `systemctl` and apt are functions that keep what they were told, and read the real files of the bed.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use azlin_known::{Read, Why};
use azlin_orders::{
    server::{sockets::Protocol, Place},
    testing::Owned,
};
use azlin_run_program::Input;

use super::{
    mail::{MailServer, Posted},
    sshd::ADDITION,
    system::{text_of, Answered, Said, System},
    Root,
};

/// How the `sshd` of the server answers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sshd {
    Usual,
    /// Something else in its settings lets one account in with a password, whatever the addition says.
    StillPassword,
    /// It lets in with a password whoever these words are about.
    PasswordFor(&'static str),
    /// A key alone is not enough.
    KeyAndPassword,
    /// It refuses the settings when the addition is there.
    RefusesAddition,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Updating {
    /// Another system than Debian.
    NoDebian,
    NotInstalled,
    Installed,
}

pub struct Server {
    pub place: RefCell<Option<Place>>,
    pub sshd: Cell<Sshd>,
    /// Where its settings let sshd listen.
    pub sshd_ports: RefCell<BTreeSet<u16>>,
    /// What the kernel has as rules.
    pub kernel: RefCell<Option<String>>,
    pub updating: Cell<Updating>,
    /// Commands that end with an error, by their beginning.
    pub fails: RefCell<BTreeSet<String>>,
    /// Programs that are not on the server.
    pub missing: RefCell<BTreeSet<String>>,
    /// All commands, in order.
    pub calls: RefCell<Vec<String>>,
}

impl Server {
    fn has(&self, path: &str) -> bool {
        self.place.borrow().as_ref().is_some_and(|place| place.at(Path::new(path)).exists())
    }

    fn sshd(&self, words: &[&str]) -> Answered {
        let added = self.has(ADDITION);
        if words == ["-t"] {
            return if added && self.sshd.get() == Sshd::RefusesAddition { Answered::Badly } else { Answered::Well(String::new()) };
        }
        let ["-T", "-C", who] = words else { panic!("{words:?}") };
        let let_in = match self.sshd.get() {
            Sshd::StillPassword => who.starts_with("user=bob,"),
            Sshd::PasswordFor(words) => who.contains(words),
            Sshd::Usual | Sshd::KeyAndPassword | Sshd::RefusesAddition => false,
        };
        let password = if !added || let_in { "yes" } else { "no" };
        let needs = if self.sshd.get() == Sshd::KeyAndPassword { "publickey,password" } else { "any" };
        let listens: String = self.sshd_ports.borrow().iter().map(|port| format!("port {port}\nlistenaddress [::]:{port}\nlistenaddress 0.0.0.0:{port}\n")).collect();
        Answered::Well(format!(
            "{listens}hostbasedauthentication no\npubkeyauthentication yes\npasswordauthentication {password}\nkbdinteractiveauthentication {password}\nauthenticationmethods {needs}\n"
        ))
    }

    fn nft(&self, words: &[&str], input: &str) -> Answered {
        match words {
            ["--version"] => Answered::Well("nftables v1.1.3\n".to_string()),
            ["-c", "-f", path] => fs::read_to_string(path).map_or(Answered::Badly, |_| Answered::Well(String::new())),
            ["-f", "-"] => {
                assert!(input.ends_with("delete table inet azlin_root\n"), "{input}");
                *self.kernel.borrow_mut() = None;
                Answered::Well(String::new())
            }
            ["-f", path] => {
                *self.kernel.borrow_mut() = Some(fs::read_to_string(path).unwrap());
                Answered::Well(String::new())
            }
            // only this chain, as `nft` shows it
            ["list", "chain", "inet", "azlin_root", "input"] => self.kernel.borrow().as_deref().map_or(Answered::Badly, |rules| {
                let (chain, _) = rules.split_once("\tchain input {").unwrap().1.split_once("\t}\n").unwrap();
                Answered::Well(format!("table inet azlin_root {{\n\tchain input {{{chain}\t}}\n}}\n"))
            }),
            other => panic!("{other:?}"),
        }
    }

    fn systemctl(words: &[&str]) -> Answered {
        match words {
            // this one is a Debian without other firewalls
            ["is-active", "--quiet", "sshd.service" | "firewalld.service" | "ssh.socket" | "sshd.socket"] => Answered::Badly,
            _ => Answered::Well(String::new()),
        }
    }
}

impl Server {
    fn answer(&self, program: &str, words: &[&str], input: &str) -> Answered {
        let call = [&[program][..], words].concat().join(" ");
        self.calls.borrow_mut().push(call.clone());
        if self.missing.borrow().contains(program) {
            return Answered::NotThere;
        }
        if self.fails.borrow().iter().any(|begin| call.starts_with(begin.as_str())) {
            return Answered::Badly;
        }
        let debian = self.updating.get();
        match program {
            "sshd" => self.sshd(words),
            "nft" => self.nft(words, input),
            "systemctl" => Server::systemctl(words),
            "dpkg-query" if words == ["-W", "-f", "${Version}", "openssh-server"] => Answered::Well("1:10.0p1-7".to_string()),
            "dpkg-query" if debian != Updating::NoDebian && words.contains(&"nftables") => {
                if self.missing.borrow().contains("nft") { Answered::Badly } else { Answered::Well("installed".to_string()) }
            }
            "dpkg-query" => match debian {
                Updating::NoDebian => Answered::NotThere,
                Updating::NotInstalled => Answered::Badly,
                Updating::Installed => Answered::Well("installed".to_string()),
            },
            "systemd-run" => {
                match words {
                    [.., "install", "--yes", "--no-install-recommends", "nftables"] => {
                        self.missing.borrow_mut().remove("nft");
                    }
                    [.., "install", "--yes", "--no-install-recommends", "unattended-upgrades"] => self.updating.set(Updating::Installed),
                    [.., "update"] => {}
                    other => panic!("{other:?}"),
                }
                Answered::Well(String::new())
            }
            "apt-config" => {
                let on = if self.has("/etc/apt/apt.conf.d/90azlin-updates") { "1" } else { "0" };
                Answered::Well(format!(
                    "APT::Periodic::Update-Package-Lists \"{on}\";\nAPT::Periodic::Unattended-Upgrade \"{on}\";\nUnattended-Upgrade::Origins-Pattern:: \"origin=Debian,label=Debian-Security\";\n"
                ))
            }
            other => panic!("{other}"),
        }
    }
}

impl System for Rc<Server> {
    fn path(&self, program: &str) -> Read<PathBuf> {
        if self.missing.borrow().contains(program) { Read::NotThere } else { Read::Known(Path::new("/usr/sbin").join(program)) }
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        self.answer(program, words, text_of(&input)).into()
    }
}

/// Nobody listens where a mail server is administered.
struct NoMail;

impl MailServer for NoMail {
    fn post(&self, _user: u32, _login: &str, _body: &[u8]) -> Posted {
        Posted::No(crate::mail::No::NotUp)
    }
}

pub struct Bed {
    pub owned: Owned<Root>,
    pub server: Rc<Server>,
}

/// One line of `/proc/net/tcp`: something that listens at this address and port.
fn line(address: &str, port: u16, inode: u64) -> String {
    format!("0: {address}:{port:04X} 00000000:0000 0A 0:0 0:0 0 0 0 {inode} 1\n")
}

impl Bed {
    /// A server as a company hands it out: sign-in with a password, SSH, and a database that everybody can reach.
    pub fn new(name: &str) -> Bed {
        let server = Rc::new(Server {
            place: RefCell::new(None),
            sshd: Cell::new(Sshd::Usual),
            sshd_ports: RefCell::new(BTreeSet::from([22])),
            kernel: RefCell::new(None),
            updating: Cell::new(Updating::NotInstalled),
            fails: RefCell::default(),
            missing: RefCell::default(),
            calls: RefCell::default(),
        });
        let owned = Owned::new(name, Root { system: Box::new(server.clone()), mail: Box::new(NoMail), proc: PathBuf::from("/nowhere") });
        *server.place.borrow_mut() = Some(owned.bed.home.place().clone());
        let bed = Bed { owned, server };
        for folder in ["/etc/ssh", "/etc/ssh/sshd_config.d", "/etc/systemd", "/etc/systemd/system", "/etc/apt", "/etc/apt/apt.conf.d", "/run"] {
            bed.owned.bed.home.place().make_folder(Path::new(folder), 0o755).unwrap();
        }
        bed.owned.bed.put("/etc/ssh/sshd_config", "Include /etc/ssh/sshd_config.d/*.conf\nPasswordAuthentication yes\n");
        bed.owned.bed.put("/etc/shadow", "root:$y$j9T$abc:1::::::\ndaemon:*:1::::::\nbob:$6$abc:1::::::\nazrun:!:1::::::\n");
        bed.owned.work.borrow_mut().proc = bed.owned.bed.at("/proc");
        fs::create_dir_all(bed.owned.bed.at("/proc/net")).unwrap();
        bed.listen(&[("sshd", "00000000", 22), ("mariadbd", "00000000", 3306), ("redis", "0100007F", 6379)]);
        bed
    }

    /// From now on exactly these programs listen.
    pub fn listen(&self, programs: &[(&str, &str, u16)]) {
        let proc = self.owned.bed.at("/proc");
        let mut tcp = String::from("head\n");
        for (at, (program, address, port)) in programs.iter().enumerate() {
            let (number, inode) = (700 + at, 9000 + at as u64);
            tcp.push_str(&line(address, *port, inode));
            let folder = proc.join(number.to_string());
            fs::create_dir_all(folder.join("fd")).unwrap();
            fs::write(folder.join("comm"), format!("{program}\n")).unwrap();
            let link = folder.join("fd/3");
            if fs::symlink_metadata(&link).is_ok() {
                fs::remove_file(&link).unwrap();
            }
            std::os::unix::fs::symlink(format!("socket:[{inode}]"), link).unwrap();
        }
        fs::write(proc.join("net/tcp"), tcp).unwrap();
        fs::write(proc.join("net/udp"), "head\n").unwrap();
    }

    /// The table of the kernel cannot be read.
    pub fn listeners_unreadable(&self) {
        fs::write(self.owned.bed.at("/proc/net/tcp"), "head\nnonsense\n").unwrap();
        let read = azlin_orders::server::sockets::sockets(&self.owned.bed.at("/proc"));
        assert_eq!(read, Read::NotKnown(Why::Unreadable));
    }

    pub fn fail(&self, call: &str) {
        self.server.fails.borrow_mut().insert(call.to_string());
    }

    /// The server does not have this program.
    pub fn lacks(&self, program: &str) {
        self.server.missing.borrow_mut().insert(program.to_string());
    }

    pub fn called(&self, call: &str) -> usize {
        self.server.calls.borrow().iter().filter(|found| found.starts_with(call)).count()
    }

    pub fn has(&self, path: &str) -> bool {
        self.server.has(path)
    }
}

/// The protocol of the socket table and the one of the orders are two types, because an app on Windows knows only the second.
#[test]
fn both_protocols_have_one_form() {
    for (socket, order) in [(Protocol::Tcp, crate::Protocol::Tcp), (Protocol::Udp, crate::Protocol::Udp)] {
        assert_eq!(serde_json::to_string(&socket).unwrap(), serde_json::to_string(&order).unwrap());
    }
}
