//! The locks a program of the node closes on itself, before it reads the first byte from outside
//! (S0208, S0210), and how it gets its sockets after that.
//!
//! [`begin`] is the first thing `azinit s3d`, `azinit logship` and `azinit door` do. The program reads its settings,
//! closes every file and port that is not on its list here (Landlock), and every system call that is
//! not on its list in `azlin_syscalls` (`node.txt`). Then it says so to init on handle 3 and waits:
//! init looks at it from outside, and only then sends the sockets ([`send`]).
//!
//! A list names each folder and each port. A program that asks for something else gets an error: a
//! new feature that needs a folder more has to write it down here.

use std::io::{self, IoSlice, IoSliceMut, Write};
use std::mem::MaybeUninit;
use std::net::UdpSocket;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

use azlin_proto::node_toml::NodeToml;
use azlin_syscalls::node::{self, Node};
use azlin_syscalls::reach::{
    self, reads, reads_if_there, writes, Connects, Place, Reach, Sends, Tcp, Udp, WITH_UDP,
};
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};

use crate::contract::exit::Fault;
use crate::contract::files;
use crate::contract::started::{
    read_settings, DoorSettings, Handed, LineName, Lines, Locks, LogSettings, Settings, Started,
    StoreSettings, ToInit, LOCKED, SOCKETS_MAX,
};
use crate::s3d::keyholder::program::KeysSettings;
use crate::s3d::node_rows::RowsSettings;
use crate::s3d::offsite::program::CopySettings;
use crate::util::http::port_of;

/// The folder below which init mounts the data disks and the metadata SSD.
const DISKS: &str = super::disks::DATA_ROOT;

const HTTPS: u16 = 443;
/// DNS over TLS.
const DOT: u16 = 853;
const DNS: u16 = 53;

/// A program of the node that closes its own locks.
pub trait Locked: Settings {
    /// Its list of system calls.
    const PROGRAM: Node;

    /// The files and ports it reaches with these settings.
    ///
    /// # Errors
    /// An address in the settings has no port that reads.
    fn reach(&self) -> Result<Reach, String>;
}

impl Locked for StoreSettings {
    const PROGRAM: Node = Node::Store;

    fn reach(&self) -> Result<Reach, String> {
        let mut places = what_the_machine_says();
        places.extend([
            // also the disks that are mounted there later
            writes(DISKS),
            // its orders to init, each kind in a folder of its own
            writes(files::next::DIR),
            writes(files::DISK_REQUESTS),
            writes(files::CONFIG_DIR),
            writes(files::FIREWALL_DIR),
            // the orders of the operator to the machine, which init checks
            writes(crate::contract::orders::passed_on::FOLDER),
            // the answers of init
            reads(files::HEALTH_DIR),
            // resolv.conf, which init replaces at a new lease: the folder, so that the new file counts
            reads("/etc"),
            // SQLite puts what does not fit into its memory here
            writes("/tmp"),
        ]);
        let node = &self.node;
        Ok(Reach {
            places,
            tcp: Tcp {
                listens: ports_opened(node),
                connects: Connects::To(ports_asked(node, &self.beside)?),
            },
            udp: Udp {
                // the socket of `[native]` comes from init
                listens: iroh_port(node),
                // its answers go to the port of the client, and a client has any
                sends: Sends::ToAnyPort,
            },
        })
    }
}

impl Locked for LogSettings {
    const PROGRAM: Node = Node::Logs;

    fn reach(&self) -> Result<Reach, String> {
        let database = match self.database.address() {
            None => None,
            Some(url) => {
                Some(port_of(&url).ok_or("the address of its database has no port that reads")?)
            }
        };
        let mut connects = vec![DNS];
        connects.extend(database);
        Ok(Reach {
            places: vec![
                reads("/proc/self"),
                reads("/etc"),
                reads_if_there("/dev/urandom"),
                reads(files::LOG_RING),
                // the rings of the data disks, also of those that come later
                reads(files::DISK_RINGS),
                writes(files::LOGSHIP_DIR),
            ],
            tcp: Tcp {
                listens: vec![],
                connects: Connects::To(connects),
            },
            udp: Udp {
                listens: vec![],
                sends: Sends::To(vec![DNS]),
            },
        })
    }
}

/// The door reaches no file and no port. Its sockets and its lines come from init, and the only thing it does with the network is to answer
/// on these sockets.
impl Locked for DoorSettings {
    const PROGRAM: Node = Node::Door;

    fn reach(&self) -> Result<Reach, String> {
        Ok(Reach {
            places: vec![],
            tcp: Tcp {
                listens: vec![],
                connects: Connects::To(vec![]),
            },
            udp: Udp {
                listens: vec![],
                // the answer goes to the port of the client, and a client has any
                sends: Sends::ToAnyPort,
            },
        })
    }
}

impl Locked for RowsSettings {
    const PROGRAM: Node = Node::Rows;

    fn reach(&self) -> Result<Reach, String> {
        let database = match self.address(crate::s3d::BUILD) {
            None => None,
            Some(url) => Some(port_of(&url).ok_or("control_url has no port that reads")?),
        };
        Ok(asks_one_address(database, &self.dns, &self.dns_fallback))
    }
}

impl Locked for CopySettings {
    const PROGRAM: Node = Node::Copy;

    fn reach(&self) -> Result<Reach, String> {
        let target = match self.target.url.as_deref() {
            None => None,
            Some(url) => Some(port_of(url).ok_or("[offsite] url has no port that reads")?),
        };
        Ok(asks_one_address(target, &self.dns, &self.dns_fallback))
    }
}

/// The program with the keys reaches its own folders, and no port. Its lines come from init.
impl Locked for KeysSettings {
    const PROGRAM: Node = Node::Keys;

    fn reach(&self) -> Result<Reach, String> {
        Ok(Reach {
            places: self.folders.iter().map(writes).collect(),
            tcp: Tcp {
                listens: vec![],
                connects: Connects::To(vec![]),
            },
            udp: Udp {
                listens: vec![],
                sends: Sends::To(vec![]),
            },
        })
    }
}

/// What a program reaches that asks one server on the internet for the store: this server, and the resolvers for its name. It writes no
/// file, and no folder of the node is open to it.
fn asks_one_address(port: Option<u16>, dns: &[String], dns_fallback: &[String]) -> Reach {
    let resolvers = ports_of(dns.iter().chain(dns_fallback));
    let mut connects = vec![HTTPS, DOT, DNS];
    connects.extend(port);
    connects.extend(&resolvers);
    connects.sort_unstable();
    connects.dedup();
    let mut sends = resolvers;
    sends.push(DNS);
    sends.sort_unstable();
    sends.dedup();
    Reach {
        places: vec![
            reads("/proc/self"),
            // resolv.conf, which init replaces at a new lease: the folder, so that the new file counts
            reads("/etc"),
            reads_if_there("/dev/urandom"),
        ],
        tcp: Tcp {
            listens: vec![],
            connects: Connects::To(connects),
        },
        udp: Udp {
            listens: vec![],
            sends: Sends::To(sends),
        },
    }
}

/// The ports of the resolvers of node.toml. An entry that does not read is said by the resolver, which goes on without it.
fn ports_of<'a>(resolvers: impl Iterator<Item = &'a String>) -> Vec<u16> {
    resolvers
        .filter_map(|s| Some(crate::util::dns::parse_server(s).ok()?.addr.port()))
        .collect()
}

/// What the store reads of the kernel: its own state, the memory, the processors, the disks and the
/// network cards. `/sys` differs from machine to machine, so a folder that is not there is passed over.
fn what_the_machine_says() -> Vec<Place> {
    vec![
        reads("/proc/self"),
        reads("/proc/meminfo"),
        reads("/proc/cpuinfo"),
        reads("/proc/cmdline"),
        reads_if_there("/proc/pressure"),
        reads_if_there("/sys/block"),
        reads_if_there("/sys/bus/pci"),
        reads_if_there("/sys/class/net"),
        reads_if_there("/sys/dev/block"),
        reads_if_there("/sys/devices"),
        reads_if_there("/sys/kernel/mm/transparent_hugepage"),
        reads_if_there("/dev/kmsg"),
        reads_if_there("/dev/urandom"),
    ]
}

/// The TCP ports the store opens.
fn ports_opened(node: &NodeToml) -> Vec<u16> {
    let mut ports = vec![node.ports.s3, node.ports.cluster, node.ports.admin];
    if node.tls.enabled {
        ports.extend(node.tls.plain_port);
    }
    ports
}

fn iroh_port(node: &NodeToml) -> Vec<u16> {
    if cfg!(feature = "iroh") {
        vec![node.iroh.udp_port()]
    } else {
        vec![]
    }
}

/// The TCP ports the store connects to: the other servers, whose ports are the same as its own (S3
/// too: a copy to another block, and the test of its own door), the control database, the off-site
/// copy, certificates and relays (443), and the resolvers. A local VM finds the other nodes at ports
/// of its host (`[dev] peer_ports`). The control database and the off-site copy have a port here only when the store asks them itself, and
/// no program `beside` it does.
fn ports_asked(node: &NodeToml, beside: &[LineName]) -> Result<Vec<u16>, String> {
    let mut ports = vec![HTTPS, DOT, DNS, node.ports.cluster, node.ports.s3];
    if node.tls.enabled {
        ports.extend(node.tls.plain_port);
    }
    let control_url = crate::s3d::control_url(crate::s3d::BUILD, node.control_url.as_deref());
    let mut addresses: Vec<(&str, &str)> = Vec::new();
    if !beside.contains(&LineName::Rows) {
        addresses.extend(control_url.as_deref().map(|url| ("control_url", url)));
    }
    if !beside.contains(&LineName::Copies) {
        let url = node.offsite.url.as_deref();
        addresses.extend(url.map(|url| ("[offsite] url", url)));
    }
    addresses.extend(
        node.iroh
            .relays
            .iter()
            .map(|url| ("[iroh] relays", url.as_str())),
    );
    for (key, url) in addresses {
        ports.push(port_of(url).ok_or_else(|| format!("{key} has no port that reads"))?);
    }
    ports.extend(ports_of(node.dns.iter().chain(&node.dns_fallback)));
    // a build for servers has none of `[dev]`
    let (dev, _) = crate::s3d::dev_knobs(node.dev.clone(), crate::s3d::BUILD);
    ports.extend(dev.peer_ports);
    ports.sort_unstable();
    ports.dedup();
    Ok(ports)
}

/// The start of a program of the node, up to where it may read what strangers send. Call it in the
/// first lines of `main`, with one thread, before the runtime.
///
/// # Errors
/// [`Fault::Config`]: the settings do not read. [`Fault::Locks`]: a lock does not close, or init is not
/// there. Another error: init sent something else than these settings ask for.
pub fn begin<S: Locked>() -> anyhow::Result<Started<S>> {
    let line = crate::util::sys_raw::line_to_init()
        .map_err(|e| Fault::locks(format!("handle 3, the line to init: {e}")))?;
    begin_with(line, read_settings(standard_input()?)?, WITH_UDP)
}

/// [`begin`] from the settings on, with the smallest version of Landlock that will do: a test runs on a
/// computer whose kernel is older than ours.
///
/// # Errors
/// As [`begin`].
pub fn begin_with<S: Locked>(
    line: UnixStream,
    settings: S,
    wanted: u32,
) -> anyhow::Result<Started<S>> {
    // what the program writes is for its user. The rights of the root of a data disk let the others pass, and an object with the usual rights
    // could then be read by each of them that knows its name
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let reach = settings
        .reach()
        .map_err(|why| Fault::config(format!("the settings of {}: {why}", S::ROLE)))?;
    let locks = close(S::PROGRAM, &reach, wanted)?;
    (&line)
        .write_all(LOCKED.as_bytes())
        .map_err(|e| anyhow::anyhow!("the word to init that the locks are closed: {e}"))?;
    let handed = receive(&line).map_err(|e| anyhow::anyhow!("the sockets from init: {e}"))?;
    settings
        .check(&handed)
        .map_err(|why| anyhow::anyhow!("init sent the wrong sockets: {why}"))?;
    Ok(Started {
        settings,
        locks,
        handed,
        init: ToInit::Line(line),
    })
}

/// Standard input without the buffer of `std::io::stdin`, which would keep a copy of the secrets in it
/// for as long as the program runs.
fn standard_input() -> anyhow::Result<std::fs::File> {
    let handle = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|e| anyhow::anyhow!("standard input: {e}"))?;
    Ok(handle.into())
}

/// Closes both locks on this process, for good. `wanted`: the smallest version of Landlock that will do.
///
/// # Errors
/// [`Fault::Locks`]: one of them does not close, or something stands open behind it.
pub fn close(program: Node, reach: &Reach, wanted: u32) -> anyhow::Result<Locks> {
    let landlock = reach::close(reach, wanted).map_err(Fault::locks)?;
    node::shut(program).map_err(Fault::locks)?;
    Ok(Locks::Closed { landlock })
}

/// Closes the locks of a node of the local test cluster ([`local_reach`]). The kernel is that of the
/// person's computer, and may be older than the one of our image: the version it has is said ([`Locks`]).
///
/// # Errors
/// As [`close`].
#[cfg(feature = "local")]
pub fn close_local(node: &NodeToml, folders: &[std::path::PathBuf]) -> anyhow::Result<Locks> {
    close(
        Node::Store,
        &local_reach(node, folders),
        reach::WITH_SIGNALS,
    )
}

/// What a node of the local test cluster reaches. Its disks, its settings and its state lie in `folders`,
/// and so do the temporary files of SQLite: `azctl dev up` names the folder of the node for them
/// (`SQLITE_TMPDIR`). The `/tmp` of the computer belongs to other programs and stays closed. Every node
/// there has ports of its own and more nodes come later, so it connects to any port; the ports it opens
/// are its own as on a server.
#[cfg(any(test, feature = "local"))]
fn local_reach(node: &NodeToml, folders: &[std::path::PathBuf]) -> Reach {
    let mut places = what_the_machine_says();
    places.extend([
        reads_if_there("/etc/resolv.conf"),
        reads_if_there("/etc/hosts"),
    ]);
    places.extend(folders.iter().map(writes));
    Reach {
        places,
        tcp: Tcp {
            listens: ports_opened(node),
            connects: Connects::ToAnyPort,
        },
        udp: Udp {
            listens: iroh_port(node),
            sends: Sends::ToAnyPort,
        },
    }
}

/// What init says with the handles: how many sockets there are, and then the name of each line. Example: `go 4 connections proofs`.
fn go(sockets: usize, lines: &[LineName]) -> String {
    let names: String = lines.iter().map(|l| format!(" {}", l.word())).collect();
    format!("go {sockets}{names}\n")
}

/// Longer than any [`go`].
const GO_MAX: usize = 128;

/// The most handles that go over at once: each line comes once.
const HANDLES_MAX: usize = SOCKETS_MAX + LineName::ALL.len();

/// init's half of the hand-over: sends the sockets and the ends of `handed` over `line`. The sender's own handles
/// stay open until it drops them.
///
/// # Errors
/// There are more than [`SOCKETS_MAX`], or the program is gone.
pub fn send(line: &UnixStream, handed: &Handed) -> io::Result<()> {
    let sockets = handed.native.len();
    let names: Vec<LineName> = handed.lines.iter().map(|(name, _)| name).collect();
    // The room of the message is no limit: it has a few bytes more than it needs, and two handles more fit into them.
    if sockets > SOCKETS_MAX || names.len() > LineName::ALL.len() {
        return Err(io::Error::other(format!(
            "{sockets} sockets and {} lines, and at most {SOCKETS_MAX} and {} go over at once",
            names.len(),
            LineName::ALL.len()
        )));
    }
    let sockets_first = handed.native.iter().map(AsFd::as_fd);
    let ends = handed.lines.iter().map(|(_, end)| end.as_fd());
    let handles: Vec<BorrowedFd<'_>> = sockets_first.chain(ends).collect();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(HANDLES_MAX))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !handles.is_empty() && !control.push(SendAncillaryMessage::ScmRights(&handles)) {
        return Err(io::Error::other("the handles do not fit into one message"));
    }
    let text = go(sockets, &names);
    let sent = rustix::net::sendmsg(
        line,
        &[IoSlice::new(text.as_bytes())],
        &mut control,
        SendFlags::NOSIGNAL,
    )?;
    if sent != text.len() {
        return Err(io::Error::other("the line to the program is full"));
    }
    Ok(())
}

/// The program's half: waits for [`send`].
///
/// # Errors
/// init is gone, or what it says is not what came.
pub fn receive(line: &UnixStream) -> io::Result<Handed> {
    let mut text = [0u8; GO_MAX];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(HANDLES_MAX))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let got = rustix::io::retry_on_intr(|| {
        rustix::net::recvmsg(
            line,
            &mut [IoSliceMut::new(&mut text)],
            &mut control,
            RecvFlags::CMSG_CLOEXEC,
        )
    })?;
    let mut came: Vec<OwnedFd> = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(handles) = message {
            came.extend(handles);
        }
    }
    let said = text.get(..got.bytes).unwrap_or_default();
    if said.is_empty() {
        return Err(io::Error::other("init closed the line"));
    }
    let names = names_in(said);
    let sockets = came.len().checked_sub(names.len());
    let sockets = sockets.filter(|many| go(*many, &names).as_bytes() == said);
    let Some(sockets) = sockets else {
        return Err(io::Error::other(format!(
            "init said {:?}, and {} came",
            String::from_utf8_lossy(said),
            came.len()
        )));
    };
    let ends = came.split_off(sockets);
    let mut lines = Lines::default();
    for (name, end) in names.into_iter().zip(ends) {
        lines.put(name, end);
    }
    Ok(Handed {
        native: came.into_iter().map(UdpSocket::from).collect(),
        lines,
    })
}

/// The lines that [`go`] names in `said`. A word that is none is left out, and the comparison with [`go`] then fails.
fn names_in(said: &[u8]) -> Vec<LineName> {
    let text = String::from_utf8_lossy(said);
    let line_of = |word: &str| LineName::ALL.into_iter().find(|l| l.word() == word);
    text.split_ascii_whitespace().filter_map(line_of).collect()
}

#[cfg(test)]
#[path = "locks_test.rs"]
mod tests;
