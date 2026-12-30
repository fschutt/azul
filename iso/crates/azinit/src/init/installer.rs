//! A server that was started from the ISO (`image/mkiso.sh`). It is no node and stores nothing: it is a rescue system of our own, for a provider that has
//! a drive for an ISO and no rescue system, or for an owner who trusts that system less.
//!
//! ```text
//! the ISO has settings   a node on a disk                      the server
//! yes                    one that was set up from this ISO     starts it: the ISO is still in the drive
//! yes                    another one, or none                  takes the orders of its owner's computer
//! no                     exactly one                           starts it
//! no                     none, or several                      says on its screen what is missing
//! ```
//!
//! AzCtl writes the settings into the ISO (`azlin_proto::iso_start`): the network of the server, a join code, and the public key of the one computer
//! whose orders the server takes. **Nothing here writes to a disk by itself.** Only an order does. It names the disk and all that the person was shown of
//! it, and the program of the rescue system carries it out (`azlin-node-setup`).
//!
//! Three programs have a part in it, so that the one that a stranger can talk to can do nothing:
//!
//! ```text
//! init                 accepts connections, starts the two others, and starts the node at the end
//! azinit setup-door    one for each connection, a user without rights, all locks closed: both sides prove who they are (door.rs)
//! azinit setup         one for each order, root: checks the signature and does the work (orders.rs). It starts only after the proof
//! ```

pub mod disk;
pub mod door;
pub mod network;
pub mod orders;

use std::{
    io::{self, Read as _, Write as _},
    net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use azlin_mesh::Id;
use azlin_orders::{read_answer, Claim, ClaimEnded, Ended, Zeroizing};
use azlin_proto::{
    iso_start::{self, Asks, CLAIM, MARK, NODE, PORT},
    node_json::{self, NodeJson},
};
use rustix::{io::Errno, net::RecvFlags, process::Signal};

use self::{disk::OnDisk, door::Settings, network::Answers};
use super::{
    net, net_cards,
    page::FromIso,
    power::Request,
    reconcile::Once,
    status,
    supervisor::{self, Vetted},
    sys::{self, Power},
    watchdog,
    worker::worker,
};
use crate::{
    contract::roles,
    initlog, initwarn,
    util::{
        logrec::Source,
        present, safe_fs,
        sys_raw::{self, RunAs},
    },
};

/// The files of init and of the orders, for root alone. They are gone with the next start.
pub const FOLDER: &str = "/run/azlin/iso";
/// The user of the programs at the door. No file belongs to it.
const DOOR: RunAs = RunAs::User(1002);

/// How often init looks at its programs and for new connections.
const EVERY: Duration = Duration::from_millis(100);
/// How long the look at the disks, and the start of the node, may take.
const FOR_THE_DISKS: Duration = Duration::from_secs(180);
/// How long the other side may take to prove that it is the owner's computer.
const FOR_THE_PROOF: Duration = Duration::from_secs(20);
/// How long the last answer has to reach the owner's computer, before the node on the disk starts.
const FOR_THE_ANSWER: Duration = Duration::from_secs(15);
/// How long the claim in the ISO may take.
const FOR_THE_CLAIM: Duration = Duration::from_secs(60);
/// A server with another node on its disk waits this long for an order, and then starts that node. The ISO can be in the drive by mistake.
const WITHOUT_ORDERS: Duration = Duration::from_secs(60 * 60);
/// How often the disks are looked at, once a second, before the server does something else than start a node.
const FIRST_LOOKS: u32 = 5;
/// The time between two later looks, when no order comes. A disk behind a controller can be found minutes after the start.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// The most connections at once.
const GUESTS: usize = 24;
/// The most new ones in one look, so that a flood of them does not hold init up.
const NEW_GUESTS: usize = 4;
/// The most of an answer to the claim.
const ANSWER_MOST: u64 = 64 << 10;

/// What this server was started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartedFrom {
    /// A disk, or a way that has nothing to do with the ISO, for example the network.
    Disk,
    Iso,
}

/// What the boot loader wrote on the command line of the kernel.
#[must_use]
pub fn started_from() -> StartedFrom {
    // the kernel has its command line always. Without it, this is a node like any other
    of_line(&std::fs::read_to_string("/proc/cmdline").unwrap_or_default())
}

fn of_line(line: &str) -> StartedFrom {
    if line.split_whitespace().any(|word| word == MARK) {
        StartedFrom::Iso
    } else {
        StartedFrom::Disk
    }
}

/// What AzCtl wrote into the ISO for this server.
struct Given {
    node: NodeJson,
    claim: Zeroizing<Vec<u8>>,
    /// The computer in the claim.
    owner: Id,
}

impl Given {
    /// `None`: this is the ISO of the release, without settings. `folder` is where the kernel unpacked them.
    fn read(folder: &Path) -> Result<Option<Given>, String> {
        let file = |name: &str| match safe_fs::read_regular(
            &folder.join(name),
            iso_start::LENGTH as u64,
        ) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{name}: {error}")),
        };
        let (Some(node), Some(claim)) = (file(NODE)?, file(CLAIM)?) else {
            return Ok(None);
        };
        let node = match node_json::read(&node) {
            Ok(node_json::Given::Here(node)) => node,
            Ok(node_json::Given::NotYet) => return Ok(None),
            Err(why) => return Err(format!("{NODE}: {why:?}")),
        };
        let owner = Claim::read(&mut claim.as_slice())
            .map_err(|why| format!("{CLAIM}: {why:?}"))?
            .key
            .read()
            .map_err(|why| format!("{CLAIM}: {why:?}"))?;
        Ok(Some(Given {
            node,
            claim,
            owner: Id::of(&owner),
        }))
    }
}

/// What the server does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does<'a> {
    /// Starts this node.
    Starts(&'a OnDisk),
    /// Takes orders. When none comes for [`WITHOUT_ORDERS`], it starts this node.
    TakesOrders { or_starts: Option<&'a OnDisk> },
    /// Waits for a person at its screen.
    Stays(FromIso),
}

/// `mark` is that of the settings in the ISO. `None`: it has none.
fn does<'a>(mark: Option<&str>, nodes: &'a [OnDisk]) -> Does<'a> {
    let only = match nodes {
        [node] => Some(node),
        [] | [_, _, ..] => None,
    };
    match (mark, only) {
        (Some(mark), or_starts) => nodes
            .iter()
            .find(|node| node.mark.as_deref() == Some(mark))
            .map_or(Does::TakesOrders { or_starts }, Does::Starts),
        (None, Some(node)) => Does::Starts(node),
        (None, None) if nodes.is_empty() => Does::Stays(FromIso::NoSettings),
        (None, None) => Does::Stays(FromIso::DiskNotStarted),
    }
}

/// Whether the owner's computer had its time to give an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waited {
    NotYet,
    /// [`WITHOUT_ORDERS`]
    LongEnough,
}

/// What came of a try to start a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tried {
    /// Its kernel is loaded, and init only has to change to it.
    Loaded,
    /// None is to start, or it cannot. The screen says this.
    No(FromIso),
}

/// Looks at the disks, and loads the kernel of the node that is to start, if there is one.
fn try_to_start(mark: Option<&str>, waited: Waited, said: &mut Once) -> Tried {
    let nodes = worker()
        .ask(
            "the look for a node on the disks",
            FOR_THE_DISKS,
            disk::nodes,
        )
        .done();
    let mut say = |text: String| {
        if said.fresh(&text, Instant::now()) {
            initwarn!("iso: {text}");
        }
    };
    let Some(nodes) = nodes else {
        say("the disks do not answer".to_string());
        return Tried::No(FromIso::DiskNotStarted);
    };
    let node = match (does(mark, &nodes), waited) {
        (Does::Starts(node), _)
        | (
            Does::TakesOrders {
                or_starts: Some(node),
            },
            Waited::LongEnough,
        ) => node,
        (Does::TakesOrders { .. }, _) => return Tried::No(FromIso::WaitsForAzCtl),
        (Does::Stays(shows), _) => {
            status::set_waits_for("several of its disks have a node");
            return Tried::No(shows);
        }
    };
    match start(node) {
        Ok(()) => {
            initlog!("iso: the node on {} starts", node.device);
            Tried::Loaded
        }
        Err(why) => {
            say(format!("the node on {} does not start: {why}", node.device));
            status::set_waits_for(&why);
            Tried::No(FromIso::DiskNotStarted)
        }
    }
}

/// Loads the kernel of the node, on the disk worker.
fn start(node: &OnDisk) -> Result<(), String> {
    if let Err(why) = &node.starts {
        return Err(why.to_string());
    }
    let device = node.device.clone();
    worker()
        .ask(
            "the start of the node on the disk",
            FOR_THE_DISKS,
            move || disk::load(&device),
        )
        .done()
        .unwrap_or_else(|| Err("the disk does not answer".to_string()))
}

/// init's work on a server that was started from the ISO, in place of all that a node does. The answer is how the server goes on.
pub fn run(rx: &mpsc::Receiver<Request>) -> Power {
    if let Err(error) = super::make_dir(FOLDER, 0, 0o700) {
        initwarn!("iso: {FOLDER}: {error}");
    }
    let given = Given::read(&Path::new("/").join(iso_start::FOLDER)).unwrap_or_else(|why| {
        initwarn!("iso: the settings in the ISO cannot be read: {why}");
        None
    });
    let mark = given
        .as_ref()
        .map(|given| iso_start::mark_of(&given.node.join_code));
    let mut said = Once::default();
    let mut shows = FromIso::NoSettings;
    // a disk can need some seconds until the kernel has found it
    for look in 0..FIRST_LOOKS {
        if look > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        watchdog::alive();
        match try_to_start(mark.as_deref(), Waited::NotYet, &mut said) {
            Tried::Loaded => return Power::Kexec,
            Tried::No(why) => shows = why,
        }
    }
    let mut office = given.as_ref().and_then(|given| {
        Office::open(given)
            .inspect_err(|why| {
                initwarn!("iso: this server cannot take orders: {why}");
                status::set_waits_for(why);
            })
            .ok()
    });
    status::set_from_iso(shown(shows, office.as_ref()));

    let began = Instant::now();
    let mut looked = began;
    loop {
        watchdog::alive();
        match rx.recv_timeout(EVERY) {
            Ok(Request::Power(power)) => return power,
            Ok(Request::Child | Request::KillHung) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Power::Off,
        }
        let ended: Vec<u32> = sys::reap()
            .into_iter()
            .filter_map(|(pid, _)| u32::try_from(pid).ok())
            .collect();
        let quiet = match office.as_mut().map(|office| office.look(&ended)) {
            Some(Stands::SetUp) => return leave(mark.as_deref().unwrap_or_default()),
            // the disks belong to the orders as long as they come
            Some(Stands::TakesOrders { quiet }) if quiet < LOOK_AGAIN => continue,
            Some(Stands::TakesOrders { quiet }) => quiet,
            None => began.elapsed(),
        };
        if looked.elapsed() < LOOK_AGAIN {
            continue;
        }
        looked = Instant::now();
        let waited = if quiet < WITHOUT_ORDERS {
            Waited::NotYet
        } else {
            Waited::LongEnough
        };
        match try_to_start(mark.as_deref(), waited, &mut said) {
            Tried::Loaded => return Power::Kexec,
            Tried::No(shows) => status::set_from_iso(shown(shows, office.as_ref())),
        }
    }
}

/// What the screen says. A server that cannot take orders does not say that it waits for them.
fn shown(shows: FromIso, office: Option<&Office>) -> FromIso {
    match (shows, office) {
        (FromIso::WaitsForAzCtl, None) => FromIso::TakesNoOrders,
        (shows, _) => shows,
    }
}

/// The disk has its node: it starts, by its own kernel. When that fails, the server starts anew, and the firmware chooses.
fn leave(mark: &str) -> Power {
    let (had, mark) = (orders::disks_had(Path::new(FOLDER)), mark.to_string());
    let started = worker()
        .ask("the first start of the node", FOR_THE_DISKS, move || {
            disk::start_the_new_one(&had, &mark)
        })
        .done()
        .unwrap_or_else(|| Err("the disk does not answer".to_string()));
    match started {
        Ok(()) => Power::Kexec,
        Err(why) => {
            initwarn!("iso: {why}: the server starts anew");
            Power::Reboot
        }
    }
}

/// One connection.
struct Guest {
    /// The program at the door. `None`: it has ended.
    door: Option<u32>,
    came: Instant,
    stage: Stage,
}

enum Stage {
    /// Nobody has proved anything yet. The first byte on this line says that the other side is the owner's computer.
    AtTheDoor(UnixStream),
    /// This process carries out its order.
    Order(u32),
    /// The program at the door sends the answer, or was ended.
    Over,
}

impl Guest {
    /// An order that has begun goes on, also when the connection is gone.
    fn is_gone(&self) -> bool {
        match self.stage {
            Stage::Order(_) => false,
            Stage::AtTheDoor(_) | Stage::Over => self.door.is_none(),
        }
    }
}

/// What came over a line, without taking it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    Nothing,
    Something,
    Closed,
}

fn heard(line: &UnixStream) -> Heard {
    let mut byte = [0_u8];
    match rustix::net::recv(
        line,
        byte.as_mut_slice(),
        RecvFlags::PEEK | RecvFlags::DONTWAIT,
    ) {
        Ok((0, _)) => Heard::Closed,
        Ok(_) => Heard::Something,
        Err(Errno::AGAIN | Errno::INTR) => Heard::Nothing,
        Err(_) => Heard::Closed,
    }
}

/// Where the set-up stands.
enum Stands {
    /// `quiet`: how long nobody has given an order.
    TakesOrders { quiet: Duration },
    /// The disk has its node and its settings, and the last answer has gone out.
    SetUp,
}

/// Where the orders come in.
struct Office {
    listener: TcpListener,
    /// This program.
    exe: PathBuf,
    /// For the programs at the door.
    settings: Zeroizing<String>,
    guests: Vec<Guest>,
    quiet_since: Instant,
    /// Since when the disk has its node.
    set_up_since: Option<Instant>,
}

impl Office {
    /// Sets the network up, takes the claim, and opens the port.
    fn open(given: &Given) -> Result<Office, String> {
        let Given { node, claim, owner } = given;
        let nets = net_cards::at_this_server(&net_cards::nets_of(node));
        let dns: Vec<String> = node.dns.iter().map(ToString::to_string).collect();
        let net::Configured {
            resolvers: _,
            leases,
            wanting,
        } = net::configure(&nets, &dns);
        // the reverse-path filter would refuse the answer to a first question for an address
        if network::has_address(&nets, &leases) {
            super::sysctls_after_network();
        }
        let is_written = Answers::here(&nets, &leases).write(Path::new(FOLDER));
        if let Err(error) = is_written {
            // the owner's computer then shows that the addresses are not known
            initwarn!("iso: the addresses were not noted: {error}");
        }
        net::renewal_thread(leases, wanting, dns, super::sysctls_after_network);
        status::set_phase(status::NET);

        // where a rescue system has them, and the image does not: the place of the program and the one of its record
        for folder in ["/usr", "/usr/local", "/usr/local/bin", "/var", "/var/lib"] {
            super::make_dir(folder, 0, 0o755).map_err(|error| format!("{folder}: {error}"))?;
        }
        let exe = std::env::current_exe().unwrap_or_else(|_| "/init".into());
        take_claim(&exe, claim)?;

        let listener = TcpListener::bind((Ipv6Addr::UNSPECIFIED, PORT))
            // a kernel that was told to do without IPv6
            .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .map_err(|error| format!("port {PORT}: {error}"))?;
        initlog!("iso: this server takes the orders of its owner on port {PORT}");
        let seed = iso_start::link_seed(&node.join_code);
        let settings = Settings {
            seed,
            owner: *owner,
        };
        Ok(Office {
            listener,
            exe,
            settings: settings.text(),
            guests: Vec::new(),
            quiet_since: Instant::now(),
            set_up_since: None,
        })
    }

    /// One look at everything. `ended` are the processes that have ended since the last one.
    fn look(&mut self, ended: &[u32]) -> Stands {
        for guest in &mut self.guests {
            if guest.door.is_some_and(|door| ended.contains(&door)) {
                guest.door = None;
            }
            if matches!(guest.stage, Stage::Order(order) if ended.contains(&order)) {
                guest.stage = Stage::Over;
                self.quiet_since = Instant::now();
            }
        }
        self.guests.retain(|guest| !guest.is_gone());

        if self.set_up_since.is_none()
            && present::present(&orders::is_set_up(Path::new(FOLDER))).unwrap_or(false)
        {
            self.set_up_since = Some(Instant::now());
        }
        if let Some(since) = self.set_up_since {
            let is_answered = self
                .guests
                .iter()
                .all(|guest| matches!(guest.stage, Stage::AtTheDoor(_)));
            if is_answered || since.elapsed() >= FOR_THE_ANSWER {
                return Stands::SetUp;
            }
            // no new order: the next one would find a server that starts
            return Stands::TakesOrders {
                quiet: Duration::ZERO,
            };
        }

        for guest in &mut self.guests {
            if let Err(error) = guest.go_on(&self.exe) {
                initwarn!("iso: an order did not start: {error}");
                guest.send_away();
            }
        }
        for _ in 0..NEW_GUESTS {
            match self.listener.accept() {
                Ok((stream, _)) => self.let_in(stream),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                // this one is gone again
                Err(_) => {}
            }
        }
        let works = self
            .guests
            .iter()
            .any(|guest| matches!(guest.stage, Stage::Order(_)));
        Stands::TakesOrders {
            quiet: if works {
                Duration::ZERO
            } else {
                self.quiet_since.elapsed()
            },
        }
    }

    /// Starts a program at the door for this connection. When there are too many, the one goes that has been there for the longest time without a proof.
    /// So somebody who opens connections and says nothing cannot keep the owner out.
    fn let_in(&mut self, stream: TcpStream) {
        if self.guests.len() >= GUESTS {
            let oldest = self
                .guests
                .iter_mut()
                .filter(|guest| matches!(guest.stage, Stage::AtTheDoor(_)))
                .min_by_key(|guest| guest.came);
            match oldest {
                Some(guest) => guest.send_away(),
                None => return,
            }
        }
        match start_door(&self.exe, &self.settings, stream) {
            Ok(guest) => self.guests.push(guest),
            Err(error) => initwarn!("iso: no program for a connection: {error}"),
        }
    }
}

impl Guest {
    /// Starts the order as soon as the other side has proved who it is.
    fn go_on(&mut self, exe: &Path) -> io::Result<()> {
        let (Stage::AtTheDoor(line), Some(door)) = (&self.stage, self.door) else {
            return Ok(());
        };
        match heard(line) {
            Heard::Nothing if self.came.elapsed() < FOR_THE_PROOF => return Ok(()),
            Heard::Nothing | Heard::Closed => {
                self.send_away();
                return Ok(());
            }
            Heard::Something => {}
        }
        // as with the store: the program at the door has to be the locked one that it is meant to be, before anything of it counts
        let read = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/status"));
        match supervisor::vet_started(door, DOOR, read, |pid, why| {
            initwarn!("iso: the program at the door: {why}: ended");
            end(pid);
        }) {
            Vetted::Serves => {}
            Vetted::Gone | Vetted::Killed(_) => {
                self.stage = Stage::Over;
                return Ok(());
            }
        }
        let Stage::AtTheDoor(line) = std::mem::replace(&mut self.stage, Stage::Over) else {
            return Ok(());
        };
        self.stage = Stage::Order(start_order(exe, line)?);
        Ok(())
    }

    fn send_away(&mut self) {
        if let Some(door) = self.door {
            end(door);
        }
        self.stage = Stage::Over;
    }
}

fn end(pid: u32) {
    let ended = i32::try_from(pid)
        .map_err(io::Error::other)
        .and_then(|pid| sys::kill(pid, Signal::KILL));
    if let Err(error) = ended {
        initwarn!("iso: process {pid} was not ended: {error}");
    }
}

/// The program at the door of one connection. It gets the connection, its settings and a line, and nothing else of init.
fn start_door(exe: &Path, settings: &str, stream: TcpStream) -> io::Result<Guest> {
    let (mut mine, input) = UnixStream::pair()?;
    mine.write_all(settings.as_bytes())?;
    // what was written stays in the line, and the program reads up to its end
    drop(mine);
    let (line, to_the_order) = UnixStream::pair()?;
    let mut command = Command::new(exe);
    command
        .arg(roles::SETUP_DOOR)
        .env_clear()
        .stdin(OwnedFd::from(input))
        .stdout(OwnedFd::from(stream))
        .stderr(Stdio::piped());
    sys_raw::begin_with(&mut command, DOOR, to_the_order.into());
    let mut child = command.spawn()?;
    if let Some(errors) = child.stderr.take() {
        super::log::forward(Source::Init, "setup-door", errors);
    }
    Ok(Guest {
        door: Some(child.id()),
        came: Instant::now(),
        stage: Stage::AtTheDoor(line),
    })
}

/// The process of one order. `line` is all that it has of the other side.
fn start_order(exe: &Path, line: UnixStream) -> io::Result<u32> {
    let mut command = Command::new(exe);
    command
        .arg(roles::SETUP)
        .env_clear()
        .stdin(OwnedFd::from(line.try_clone()?))
        .stdout(OwnedFd::from(line))
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    if let Some(errors) = child.stderr.take() {
        super::log::forward(Source::Init, "setup", errors);
    }
    Ok(child.id())
}

/// The server belongs to the computer in the claim from now on. After a crash of init the claim comes a second time, and changes nothing.
fn take_claim(exe: &Path, claim: &[u8]) -> Result<(), String> {
    let answer = || -> io::Result<Vec<u8>> {
        let (mut line, theirs) = UnixStream::pair()?;
        line.set_read_timeout(Some(FOR_THE_CLAIM))?;
        line.set_write_timeout(Some(FOR_THE_CLAIM))?;
        start_order(exe, theirs)?;
        line.write_all(format!("{}\n", Asks::Claim.word()).as_bytes())?;
        line.write_all(claim)?;
        line.shutdown(Shutdown::Write)?;
        let mut answer = Vec::new();
        line.take(ANSWER_MOST).read_to_end(&mut answer)?;
        Ok(answer)
    };
    let answer = answer().map_err(|error| format!("the claim in the ISO: {error}"))?;
    match read_answer::<ClaimEnded>(&answer) {
        Ok(Ended::Done(_)) => Ok(()),
        Ok(other) => Err(format!("the claim in the ISO was refused: {other:?}")),
        Err(why) => Err(format!("the claim in the ISO has no answer: {why:?}")),
    }
}

#[cfg(test)]
#[path = "installer/installer_test.rs"]
mod tests;
