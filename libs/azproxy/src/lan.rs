//! The local network, for debugging: `azproxy discover` asks who is there and `azproxy announce` answers.
//!
//! A machine that runs `announce` listens on one UDP port (47317), joins one multicast group, and answers a question
//! with one datagram that says its name, its ssh port, the port of its proxy and its version. `discover` sends the
//! question to the group and to the broadcast address from a port of its own and collects the answers for a few seconds.
//! Nothing else is sent, nothing is stored, and a datagram from an address that is not on a local network (a private
//! address, a link-local one, this computer) is dropped on both sides.
//!
//! The datagram is text and is read strictly: a first line, then each line once in a fixed order, at most
//! [`MAX_DATAGRAM`] bytes, the name a valid proxy name. A datagram that is anything else is ignored. The answer is
//! larger than the question, so the announcer answers at most [`REPLIES_PER_SECOND`] questions in a second. The standard
//! library cannot share a port, so a second `announce` on one computer is refused with a sentence.

use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};

use crate::home::{valid_name, NAME_MAX};

/// The multicast group of the question (an address of the organisation-local scope, 239.192.0.0/14).
pub const GROUP: Ipv4Addr = Ipv4Addr::new(239, 192, 47, 17);
/// The UDP port the announcer listens on.
pub const PORT: u16 = 47317;
/// The largest datagram that is read.
pub const MAX_DATAGRAM: usize = 512;
/// The most machines `discover` keeps.
pub const MAX_FOUND: usize = 64;
/// How long `discover` listens when it is not told.
pub const DISCOVER_SECONDS: u64 = 3;
/// The longest `discover` listens.
pub const DISCOVER_SECONDS_MAX: u64 = 30;
/// How long `announce` runs when it is not told.
pub const ANNOUNCE_SECONDS: u64 = 3600;
/// The longest `announce` runs (a day).
pub const ANNOUNCE_SECONDS_MAX: u64 = 86_400;
/// The most questions an announcer answers in one second.
pub const REPLIES_PER_SECOND: u32 = 20;
/// The first answers an announcer logs; after these it only counts.
const LOGGED_REPLIES: u32 = 20;

const HEADER: &str = "azlin-lan 1";
const QUERY: &str = "azlin-lan 1\nkind query\n";

/// What a machine says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    /// The program that announces: `azproxy`.
    pub program: String,
    /// The name of the machine (a valid proxy name).
    pub name: String,
    /// The port of its ssh server.
    pub ssh_port: u16,
    /// The port of its proxy, 0 when it has none.
    pub port: u16,
    /// The version, one word.
    pub version: String,
}

impl Announcement {
    /// The datagram.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{HEADER}\nkind announce\nprogram {}\nname {}\nssh-port {}\nport {}\nversion {}\n", self.program, self.name, self.ssh_port, self.port, self.version)
    }
}

/// What a datagram says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Who is there?"
    Query,
    /// "I am here."
    Announce(Announcement),
}

/// Reads a datagram; `None` for anything that is not exactly one of the two messages.
#[must_use]
pub fn parse(datagram: &[u8]) -> Option<Message> {
    if datagram.len() > MAX_DATAGRAM {
        return None;
    }
    let text = std::str::from_utf8(datagram).ok()?;
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    match lines.next()? {
        "kind query" => lines.next().is_none().then_some(Message::Query),
        "kind announce" => {
            let program = lines.next()?.strip_prefix("program ")?;
            let name = lines.next()?.strip_prefix("name ")?;
            let ssh_port: u16 = lines.next()?.strip_prefix("ssh-port ")?.parse().ok()?;
            let port: u16 = lines.next()?.strip_prefix("port ")?.parse().ok()?;
            let version = lines.next()?.strip_prefix("version ")?;
            if lines.next().is_some() {
                return None;
            }
            let plain_program = !program.is_empty() && program.len() <= 16 && program.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
            let plain_version = !version.is_empty() && version.len() <= 40 && version.bytes().all(|byte| byte.is_ascii_graphic());
            if plain_program && plain_version && valid_name(name) && ssh_port != 0 {
                Some(Message::Announce(Announcement { program: program.to_string(), name: name.to_string(), ssh_port, port, version: version.to_string() }))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Whether `address` is on a local network: this computer, a private address (10/8, 172.16/12, 192.168/16), a link-local
/// one (169.254/16, fe80::/10) or a unique local one (fc00::/7).
#[must_use]
pub fn is_lan_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_lan_address(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
            }
        },
    }
}

/// Where `discover` sends its question and what it listens on.
#[derive(Clone, Debug)]
pub struct DiscoverSettings {
    /// The addresses the question goes to.
    pub targets: Vec<SocketAddr>,
    /// The address the answers come back to.
    pub bind: SocketAddr,
    /// How long it listens.
    pub wait: Duration,
}

impl DiscoverSettings {
    /// The question to the group and to the broadcast address, from a port of the system's choosing.
    #[must_use]
    pub fn lan(wait: Duration) -> DiscoverSettings {
        DiscoverSettings { targets: vec![SocketAddr::from((GROUP, PORT)), SocketAddr::from((Ipv4Addr::BROADCAST, PORT))], bind: SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)), wait }
    }
}

/// A machine that answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The address the answer came from (not what the datagram says).
    pub address: IpAddr,
    pub announcement: Announcement,
}

/// Asks the local network who is there.
///
/// # Errors
///
/// A failure when the socket cannot be made or when the question could be sent to none of the targets.
pub fn discover(settings: &DiscoverSettings) -> Result<Vec<Found>, Failure> {
    let socket = UdpSocket::bind(settings.bind).map_err(|error| Failure::io("the LAN socket", &error))?;
    socket.set_broadcast(true).map_err(|error| Failure::io("the LAN socket", &error))?;
    // The question stays on this link.
    let _ = socket.set_multicast_ttl_v4(1);
    let mut sent = 0usize;
    let mut last = None;
    for target in &settings.targets {
        match socket.send_to(QUERY.as_bytes(), target) {
            Ok(_) => sent += 1,
            Err(error) => last = Some(error),
        }
    }
    if sent == 0 {
        let why = last.map_or_else(|| "there is no address to ask".to_string(), |error| error.to_string());
        return Err(Failure::new(exit::FAILED, "lan-send", format!("nothing could be sent on the local network: {why}")));
    }
    let deadline = Instant::now() + settings.wait;
    let mut found: Vec<Found> = Vec::new();
    let mut buffer = [0u8; MAX_DATAGRAM + 1];
    while found.len() < MAX_FOUND {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        socket.set_read_timeout(Some(deadline - now)).map_err(|error| Failure::io("the LAN socket", &error))?;
        let (size, from) = match socket.recv_from(&mut buffer) {
            Ok(got) => got,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
            Err(error) if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::ConnectionReset) => continue,
            Err(error) => return Err(Failure::io("the LAN socket", &error)),
        };
        // The source address says only that the datagram came from a local network: any machine there can announce any name. The host key
        // that `install --lan` shows and asks about (or `--host-key`) is what tells the right machine.
        if size > MAX_DATAGRAM || !is_lan_address(from.ip()) {
            continue;
        }
        if let Some(Message::Announce(announcement)) = parse(&buffer[..size]) {
            let one = Found { address: from.ip(), announcement };
            if !found.contains(&one) {
                found.push(one);
            }
        }
    }
    found.sort_by(|a, b| a.announcement.name.cmp(&b.announcement.name).then_with(|| a.address.cmp(&b.address)));
    Ok(found)
}

/// The lines `azproxy discover` prints.
#[must_use]
pub fn found_text(found: &[Found], seconds: u64) -> String {
    if found.is_empty() {
        return format!("nobody answered in {seconds} seconds\nNext: on the other machine run: azproxy announce\n");
    }
    let mut text = String::new();
    for one in found {
        let proxy = if one.announcement.port == 0 { String::new() } else { format!("  proxy on port {}", one.announcement.port) };
        text.push_str(&format!("{:<16} {:<15}  ssh {}{proxy}  {} {}\n", one.announcement.name, one.address, one.announcement.ssh_port, one.announcement.program, one.announcement.version));
    }
    text.push_str(&format!("Next: azproxy install --ssh USER@{} --lan\n", found[0].announcement.name));
    text
}

/// `azproxy discover --json`.
#[must_use]
pub fn found_json(found: &[Found], seconds: u64) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = found
        .iter()
        .map(|one| {
            serde_json::json!({
                "name": one.announcement.name,
                "address": one.address.to_string(),
                "ssh_port": one.announcement.ssh_port,
                "port": one.announcement.port,
                "program": one.announcement.program,
                "version": one.announcement.version,
            })
        })
        .collect();
    serde_json::json!({ "seconds": seconds, "found": rows })
}

/// How `announce` listens.
#[derive(Clone, Debug)]
pub struct AnnounceSettings {
    /// The address to listen on.
    pub bind: SocketAddr,
    /// Whether to join the multicast group (the broadcast question is heard without it).
    pub join_group: bool,
    /// How long to listen.
    pub seconds: u64,
}

impl AnnounceSettings {
    /// Every address of this computer, the port of the protocol, the group joined.
    #[must_use]
    pub fn lan(seconds: u64) -> AnnounceSettings {
        AnnounceSettings { bind: SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)), join_group: true, seconds }
    }
}

/// What an announcer did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announced {
    /// The address it listened on.
    pub address: SocketAddr,
    /// Whether the multicast group was joined.
    pub joined_group: bool,
    /// The questions it read.
    pub questions: u32,
    /// The answers it sent.
    pub answers: u32,
}

/// Answers the questions of the local network until `settings.seconds` have passed or `stop` is set. `log` gets a line for
/// the first answers.
///
/// # Errors
///
/// A usage failure (64) for a name that cannot be announced, a refusal (2) when the port is in use (another announcer on
/// this computer), a failure for any other socket error.
pub fn announce(settings: &AnnounceSettings, me: &Announcement, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<Announced, Failure> {
    check_announcement(me)?;
    let socket = UdpSocket::bind(settings.bind).map_err(|error| match error.kind() {
        ErrorKind::AddrInUse => Failure::new(exit::REFUSED, "lan-port-taken", format!("{} is in use: another azproxy announce runs on this computer, or another program listens on that UDP port", settings.bind)),
        _ => Failure::io("the LAN socket", &error),
    })?;
    announce_on(socket, settings.join_group, settings.seconds, me, stop, log)
}

/// Checks that what is announced can be read back by [`parse`].
///
/// # Errors
///
/// A usage failure (64) for a name or a program that cannot be announced.
pub fn check_announcement(me: &Announcement) -> Result<(), Failure> {
    if parse(me.to_text().as_bytes()).as_ref() == Some(&Message::Announce(me.clone())) {
        Ok(())
    } else {
        Err(Failure::usage(format!("{:?} cannot be announced: a name is letters, digits and . _ - (at most {NAME_MAX}, not starting with a dot or a dash), the program is lower case letters, digits and -", me.name)))
    }
}

/// [`announce`] on a socket that is bound already (the tests bind one on the loopback address).
///
/// # Errors
///
/// As [`announce`], without the port that is in use.
pub fn announce_on(socket: UdpSocket, join_group: bool, seconds: u64, me: &Announcement, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<Announced, Failure> {
    check_announcement(me)?;
    let reply = me.to_text();
    let address = socket.local_addr().map_err(|error| Failure::io("the LAN socket", &error))?;
    let joined_group = join_group
        && match socket.join_multicast_v4(&GROUP, &Ipv4Addr::UNSPECIFIED) {
            Ok(()) => true,
            Err(error) => {
                log(&format!("the multicast group {GROUP} was not joined ({error}); questions sent to the broadcast address are still answered"));
                false
            }
        };
    socket.set_read_timeout(Some(Duration::from_millis(200))).map_err(|error| Failure::io("the LAN socket", &error))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut buffer = [0u8; MAX_DATAGRAM + 1];
    let (mut questions, mut answers) = (0u32, 0u32);
    let mut window = Instant::now();
    let mut in_window = 0u32;
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        let (size, from) = match socket.recv_from(&mut buffer) {
            Ok(got) => got,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::ConnectionReset) => continue,
            Err(error) => return Err(Failure::io("the LAN socket", &error)),
        };
        if size > MAX_DATAGRAM || !is_lan_address(from.ip()) || parse(&buffer[..size]) != Some(Message::Query) {
            continue;
        }
        questions = questions.saturating_add(1);
        if window.elapsed() >= Duration::from_secs(1) {
            window = Instant::now();
            in_window = 0;
        }
        if in_window >= REPLIES_PER_SECOND {
            continue;
        }
        in_window += 1;
        if socket.send_to(reply.as_bytes(), from).is_ok() {
            answers = answers.saturating_add(1);
            if answers <= LOGGED_REPLIES {
                log(&format!("answered {from}"));
            }
        }
    }
    Ok(Announced { address, joined_group, questions, answers })
}

#[cfg(test)]
#[path = "lan_test.rs"]
mod tests;
