//! The processes and the listening ports of a Linux server, as every account can read them below `/proc`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::{
    alert::Origin,
    item::{Item, Kind},
    sessions::{self, Session},
    share::{Found, Shared, Shares, Whose},
};

/// What is kept of the processes, of the ports, and of the connections of the one account that is asked for.
static PROCESSES: Shares = Shares { root: 32_768, account: 16_384, accounts: 65_536 };
static PORTS: Shares = Shares { root: 4_096, account: 512, accounts: 8_192 };
static CONNECTIONS: Shares = Shares { root: 16_384, account: 16_384, accounts: 16_384 };
/// The most bytes read of the words of a process.
const MOST_WORDS: u64 = 1_024;

/// A process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub id: u32,
    pub parent: u32,
    pub account: u32,
    /// The name that the kernel has for it (at most 15 bytes).
    pub name: String,
    /// Its words, joined by spaces. A process can write what it likes here.
    pub words: String,
}

impl Process {
    /// One line of the evidence. Without its words: they may hold a secret.
    #[must_use]
    pub fn line(&self) -> String {
        format!("{} {} {} {}", self.id, self.parent, self.account, self.name)
    }
}

fn read(path: &Path, most: u64) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(most).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The name and the parent of `ID (NAME) STATE PARENT ...`: the name may hold spaces and brackets.
fn parse_stat(text: &str) -> Option<(String, u32)> {
    let (begin, end) = (text.find('(')?, text.rfind(')')?);
    let name = text.get(begin + 1..end)?.to_string();
    let parent = text.get(end + 1..)?.split_whitespace().nth(1)?.parse().ok()?;
    Some((name, parent))
}

/// The part of the path of a control group that names the service. Slices only group the services, and below `user@1000.service` a user has services of his
/// own. What stands behind the service was made by the service itself, for example a group for each app.
fn unit_of(path: &str) -> Option<String> {
    let mut unit = String::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        unit = format!("{unit}/{part}");
        if part.ends_with(".slice") || (part.starts_with("user@") && part.ends_with(".service")) {
            continue;
        }
        return part.ends_with(".service").then_some(unit);
    }
    None
}

#[cfg(unix)]
fn owner(path: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|meta| meta.uid())
}

#[cfg(not(unix))]
fn owner(_: &Path) -> Option<u32> {
    None
}

/// The account of a process. In the tests all folders belong to one account, so a file in the folder can name another one.
fn account_of(folder: &Path) -> Option<u32> {
    #[cfg(test)]
    if let Some(number) = read(&folder.join("account"), 16).and_then(|text| text.trim().parse().ok()) {
        return Some(number);
    }
    owner(folder)
}

/// Whether the rows after this one are wanted.
enum Go {
    On,
    Enough,
}

/// Reads a table of the kernel row by row, without its head and without keeping it.
fn rows(path: &Path, each: &mut dyn FnMut(&str) -> Go) {
    let Ok(mut file) = fs::File::open(path) else { return };
    let (mut held, mut piece, mut is_first) = (Vec::new(), [0u8; 16 << 10], true);
    loop {
        let count = match file.read(&mut piece) {
            Ok(0) | Err(_) => return,
            Ok(count) => count,
        };
        held.extend_from_slice(&piece[..count]);
        // the lines that are whole, all at once: the rest of the piece is moved to the front once and not after each line
        let whole = held.iter().rposition(|byte| *byte == b'\n').map_or(0, |end| end + 1);
        for line in held[..whole].split_inclusive(|byte| *byte == b'\n') {
            if std::mem::take(&mut is_first) {
                continue;
            }
            match each(String::from_utf8_lossy(line).trim_end_matches('\n')) {
                Go::On => {}
                Go::Enough => return,
            }
        }
        held.drain(..whole);
        if held.len() > 4_096 {
            return;
        }
    }
}

/// The folder `/proc`, or one that looks like it.
#[derive(Clone, Debug)]
pub struct Proc(pub PathBuf);

impl Proc {
    /// The numbers of the processes. `account` says whose a process is when that is known already.
    pub fn ids(&self, account: &dyn Fn(u32) -> Option<u32>) -> Found<BTreeMap<u32, ()>> {
        let mut out = Shared::new(PROCESSES);
        for entry in fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let Some(id) = entry.file_name().to_str().and_then(|name| name.parse().ok()) else { continue };
            // drop: a process that ended between the two calls
            let Some(account) = account(id).or_else(|| owner(&entry.path())) else { continue };
            out.put(Whose::of(account), id, || Some(()));
        }
        out.end()
    }

    /// A process; `None` when it has ended.
    #[must_use]
    pub fn process(&self, id: u32) -> Option<Process> {
        let folder = self.0.join(id.to_string());
        let (name, parent) = parse_stat(&read(&folder.join("stat"), 4_096)?)?;
        let words = read(&folder.join("cmdline"), MOST_WORDS)?.replace('\0', " ").trim_end().to_string();
        Some(Process { id, parent, account: account_of(&folder)?, name, words })
    }

    /// The service of systemd that a process was started in, as the folder of its control group: `/system.slice/azproxy.service`. A process stays in it
    /// when the one that started it has ended, and only root can take it out; from a service of a user, that user can. `None` for what a person started
    /// in a sign-in.
    #[must_use]
    pub fn unit(&self, id: u32) -> Option<String> {
        read(&self.0.join(id.to_string()).join("cgroup"), 4_096)?.lines().find_map(|line| unit_of(line.splitn(3, ':').nth(2)?))
    }

    /// The file that a process runs. Only for processes of the same account.
    #[must_use]
    pub fn program(&self, id: u32) -> Option<PathBuf> {
        fs::read_link(self.0.join(id.to_string()).join("exe")).ok()
    }

    /// When the server was started, in seconds since 1970.
    #[must_use]
    pub fn started(&self) -> Option<u64> {
        let text = read(&self.0.join("stat"), 1 << 20)?;
        text.lines().find_map(|line| line.strip_prefix("btime ")?.trim().parse().ok())
    }

    /// The first port that the kernel gives to a program that asks for any.
    #[must_use]
    pub fn first_any_port(&self) -> u16 {
        read(&self.0.join("sys/net/ipv4/ip_local_port_range"), 64).and_then(|text| text.split_whitespace().next()?.parse().ok()).unwrap_or(32_768)
    }

    /// The listening ports. For UDP, and for TCP that only this server reaches, only the ones that somebody chose: every program that asks a name server
    /// has another one open for a moment, and so has every test that starts a server for itself.
    pub fn ports(&self, first_any: u16) -> Found<BTreeMap<Item, Port>> {
        let mut out = Shared::new(PORTS);
        for (file, protocol) in [("tcp", Protocol::Tcp), ("tcp6", Protocol::Tcp), ("udp", Protocol::Udp), ("udp6", Protocol::Udp)] {
            // `net` is a link to the calling process; it is the same for each of them
            Proc::table(&self.0.join("net").join(file), protocol, first_any, &mut out);
        }
        out.end()
    }

    /// Reads a table. The kernel writes the listening TCP ports first, so a server with many connections is not read to its end.
    fn table(path: &Path, protocol: Protocol, first_any: u16, out: &mut Shared<Item, Port>) {
        rows(path, &mut |line| match parse_socket(line, protocol) {
            Row::Open(port) => {
                if port.port < first_any || protocol == Protocol::Tcp && !is_here(&port.address) {
                    out.put(Whose::of(port.account), port.item(), || Some(port));
                }
                Go::On
            }
            Row::NotRead => Go::On,
            Row::Connected => match protocol {
                Protocol::Tcp => Go::Enough,
                Protocol::Udp => Go::On,
            },
        });
    }

    /// The TCP connections to other servers that `account` made from here, by socket: not those to this server itself, and not those that came in at one of
    /// the ports `listening`. The table has the rows of all accounts, and those of the others take no place.
    pub fn connections(&self, account: u32, listening: &BTreeSet<u16>) -> Found<BTreeMap<u64, Connection>> {
        let mut out = Shared::new(CONNECTIONS);
        for file in ["tcp", "tcp6"] {
            rows(&self.0.join("net").join(file), &mut |line| {
                if let Some(row) = parse_connection(line, account).filter(|row| !listening.contains(&row.from)) {
                    out.put(Whose::of(account), row.socket, || Some(row));
                }
                Go::On
            });
        }
        out.end()
    }

    /// The sockets that a process holds. None for a process of another account.
    #[must_use]
    pub fn sockets_of(&self, id: u32) -> BTreeSet<u64> {
        let handles = fs::read_dir(self.0.join(id.to_string()).join("fd")).into_iter().flatten().flatten();
        let links = handles.take(65_536).filter_map(|handle| fs::read_link(handle.path()).ok());
        links.filter_map(|to| to.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()).collect()
    }

    /// The process that holds the socket. Only processes of the same account can be asked.
    #[must_use]
    pub fn holder(&self, socket: u64, processes: &BTreeMap<u32, Process>, account: u32) -> Option<u32> {
        let wanted = format!("socket:[{socket}]");
        processes.values().filter(|process| process.account == account).map(|process| process.id).find(|id| {
            let handles = fs::read_dir(self.0.join(id.to_string()).join("fd")).into_iter().flatten().flatten();
            handles.take(4_096).any(|handle| fs::read_link(handle.path()).is_ok_and(|to| to.as_os_str() == wanted.as_str()))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Tcp,
    Udp,
}

/// A listening port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub protocol: Protocol,
    pub address: String,
    pub port: u16,
    pub account: u32,
    /// The number of the socket.
    pub socket: u64,
}

impl Port {
    #[must_use]
    pub fn item(&self) -> Item {
        let protocol = match self.protocol {
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
        };
        Item::new(Kind::Port, format!("{protocol} {}:{}", self.address, self.port))
    }
}

/// A connection to another server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    /// The port of this end.
    from: u16,
    pub address: String,
    pub port: u16,
    pub socket: u64,
}

enum Row {
    Open(Port),
    /// A connection, not a listening port.
    Connected,
    NotRead,
}

/// `0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000 1000 0 12345 ...`
fn parse_socket(line: &str, protocol: Protocol) -> Row {
    let parts: Vec<&str> = line.split_whitespace().collect();
    let (Some(local), Some(state), Some(account), Some(socket)) = (parts.get(1), parts.get(3), parts.get(7), parts.get(9)) else { return Row::NotRead };
    // 0A is LISTEN; a UDP socket that waits for anybody has 07
    if *state != if protocol == Protocol::Tcp { "0A" } else { "07" } {
        return Row::Connected;
    }
    let read = || {
        let (address, port) = local.split_once(':')?;
        Some(Port { protocol, address: parse_address(address)?, port: u16::from_str_radix(port, 16).ok()?, account: account.parse().ok()?, socket: socket.parse().ok()? })
    };
    read().map_or(Row::NotRead, Row::Open)
}

/// The same row for a connection of `account` that is there (01) or is being made (02).
fn parse_connection(line: &str, account: u32) -> Option<Connection> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if !matches!(*parts.get(3)?, "01" | "02") || parts.get(7)?.parse() != Ok(account) {
        return None;
    }
    let (address, port) = parts.get(2)?.split_once(':')?;
    let address = parse_address(address)?;
    let number = |text: &str| u16::from_str_radix(text, 16).ok();
    let from = number(parts.get(1)?.split_once(':')?.1)?;
    (!is_here(&address)).then_some(Connection { from, address, port: number(port)?, socket: parts.get(9)?.parse().ok()? })
}

/// Whether only this server reaches the address.
fn is_here(address: &str) -> bool {
    ["127.", "[::1]", "[::ffff:127."].iter().any(|here| address.starts_with(here))
}

/// The kernel writes each 32 bits of an address as one number of the processor.
fn parse_address(text: &str) -> Option<String> {
    let bytes: Vec<u8> = crate::unhex(text)?.chunks_exact(4).flat_map(|part| u32::from_be_bytes([part[0], part[1], part[2], part[3]]).to_ne_bytes()).collect();
    if let Ok(four) = <[u8; 4]>::try_from(bytes.as_slice()) {
        return Some(std::net::Ipv4Addr::from(four).to_string());
    }
    let six = std::net::Ipv6Addr::from(<[u8; 16]>::try_from(bytes.as_slice()).ok()?);
    Some(format!("[{six}]"))
}

/// What a process says about a sign-in over ssh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Door {
    /// Somebody is in.
    In { user: String, from: Origin },
    /// A process of the ssh service, and nobody is in yet. It gets another name and a session when somebody comes in, so it is asked again.
    NotYet,
    /// Another process tells this sign-in, or it is no process of the ssh service.
    Other,
}

/// What stands behind the name of the ssh service in the words of a process: `felix@pts/0`, `felix [priv]`, `/usr/sbin/sshd -D [listener] 0 of 10-100 startups`.
fn after_ssh(words: &str) -> Option<&str> {
    words.strip_prefix("sshd-session: ").or_else(|| words.strip_prefix("sshd: "))
}

/// Whether these words say that somebody is in. `[accepted]`, `NAME [priv]` and `NAME [net]`: somebody is only asking. With ` [listener] ` it is the service
/// that waits for connections, or for a moment the process that it has just started for one. Its settings can hold any words, also an `@`.
fn is_name(rest: &str) -> bool {
    !rest.is_empty() && !rest.ends_with(']') && !rest.contains(" [listener] ")
}

/// What the control group of a process below process 1 says about ssh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Started {
    /// Systemd started it for one connection.
    ForOne,
    /// It is in a session of root, and systemd has not written down yet who opened that.
    NotYet,
    No,
}

impl Proc {
    /// What a process of the ssh service says. Any program can write such words, so the parent counts: it is the ssh service of root, or systemd, which
    /// starts one for each connection on some servers ([`Proc::by_systemd`]).
    ///
    /// For each connection there is a process of root, `sshd-session: NAME [priv]`, already before the password or the key was checked. Behind the sign-in
    /// it starts one with the rights of the account: `sshd-session: NAME`, and `sshd-session: NAME@pts/0` as soon as there is a terminal or a command. With
    /// `ssh -N`, which only forwards ports, it stays `NAME`. The second process tells the sign-in, never the first one.
    ///
    /// Up to OpenSSH 9.7 there is no second process for root: the first one gets the name `sshd: root` itself. Then it starts the shell of root, and until
    /// that runs its own program it has the same words. That is the same sign-in, so a process of root below one that says who is in is asked again.
    #[must_use]
    pub fn door(&self, root: &Path, process: &Process, parent: Option<&Process>) -> Door {
        let Some(rest) = after_ssh(&process.words) else { return Door::Other };
        let of_service = parent.filter(|parent| parent.account == 0 && parent.name.starts_with("sshd"));
        if of_service.is_none() {
            match self.by_systemd(root, process) {
                Started::ForOne => {}
                Started::NotYet => return Door::NotYet,
                Started::No => return Door::Other,
            }
        }
        // the process of root opened the session, and the one of the account is in it too
        let session = || self.session(root, process.id).filter(|session| [process.id, process.parent].contains(&session.leader));
        if process.account == 0 && rest.ends_with(" [priv]") {
            return match session().filter(|session| session.leader == process.id) {
                Some(session) if session.account != 0 => Door::Other,
                Some(_) | None => Door::NotYet,
            };
        }
        let is_told_above = || process.account == 0 && of_service.and_then(|parent| after_ssh(&parent.words)).is_some_and(is_name);
        if !is_name(rest) || is_told_above() {
            return Door::NotYet;
        }
        match rest.rsplit_once('@').map_or(rest, |(user, _)| user) {
            "" => Door::NotYet,
            user => Door::In { user: user.to_string(), from: session().map_or(Origin::NotKnown, |session| session.from) },
        }
    }

    /// Whether systemd started this process of root for one connection, from a socket with `Accept=yes`. Its parent is process 1 then, and it is in a service
    /// of its own: `sshd@2-3450203-1000.service`, `ssh@...`, `sshd-vsock@...`. When root is in, it leaves the service for the session of root. Debian 13 has
    /// such a socket for connections from the server itself, `sshd-unix-local.socket`.
    ///
    /// That it belongs to root is not enough: whoever starts `passwd` or `su` chooses the words, and the process is one of root. So the control group counts
    /// too. Only root puts a service below `/system.slice`, but what the service starts stays in it, for example in `postgresql@17-main.service`: the name
    /// has to say ssh. In the same way a program that root started in another account, for example with `su postgres`, stays in the session of root: there
    /// only the process counts that opened the session. A sign-in through a service with another name is told by [`crate::sessions`].
    fn by_systemd(&self, root: &Path, process: &Process) -> Started {
        if process.parent != 1 || process.account != 0 {
            return Started::No;
        }
        let Some(groups) = read(&self.0.join(process.id.to_string()).join("cgroup"), 4_096) else { return Started::No };
        let paths = || groups.lines().filter_map(|line| line.splitn(3, ':').nth(2));
        let is_for_one = |unit: String| unit.starts_with("/system.slice/") && unit.rsplit('/').next().is_some_and(|name| name.contains("ssh") && name.contains('@'));
        if paths().filter_map(unit_of).any(is_for_one) {
            return Started::ForOne;
        }
        if !paths().any(|path| path.starts_with("/user.slice/user-0.slice/session-")) {
            return Started::No;
        }
        match self.session(root, process.id) {
            None => Started::NotYet,
            Some(session) if session.leader == process.id => Started::ForOne,
            Some(_) => Started::No,
        }
    }

    /// The number of the session that a process is in.
    #[must_use]
    pub fn session_number(&self, id: u32) -> Option<String> {
        let groups = read(&self.0.join(id.to_string()).join("cgroup"), 4_096)?;
        let number = groups.lines().flat_map(|line| line.split('/')).find_map(|part| part.strip_prefix("session-")?.strip_suffix(".scope"))?;
        Some(number.to_string())
    }

    fn session(&self, root: &Path, id: u32) -> Option<Session> {
        sessions::read(root, &self.session_number(id)?)
    }
}

#[cfg(test)]
#[path = "proc_test.rs"]
mod tests;
