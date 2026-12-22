//! The local network: who is there. One machine asks, the others answer.
//!
//! A machine that announces listens on one UDP port (47317), joins one multicast group, and answers a question with one datagram that
//! says its name, its ssh port, the port of its proxy and its version. [`discover`] sends the question to the group and to the broadcast
//! address from a port of its own and collects the answers for a few seconds. Nothing else is sent, nothing is stored, and a datagram
//! from an address that is not on a local network (a private address, a link-local one, this computer) is dropped on both sides.
//!
//! `azproxy announce`, `azci node announce` and the service of azci answer; `azproxy discover`, `azci node discover` and AzWorkspace ask.
//!
//! The datagram is text and is read strictly: a first line, then each line once in a fixed order, at most [`MAX_DATAGRAM`] bytes. A
//! datagram that is anything else is ignored. The answer is larger than the question, so the announcer answers at most
//! [`REPLIES_PER_SECOND`] questions in a second. The standard library cannot share a port, so one program of a computer answers.
//!
//! What a machine says about itself proves nothing: any machine of the network can announce any name. The host key of its ssh does.

use std::{
    fmt,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};


/// The multicast group of the question (an address of the organisation-local scope, 239.192.0.0/14).
pub const GROUP: Ipv4Addr = Ipv4Addr::new(239, 192, 47, 17);
/// The UDP port the announcer listens on.
pub const PORT: u16 = 47317;
/// The largest datagram that is read.
pub const MAX_DATAGRAM: usize = 512;
/// The most machines `discover` keeps.
pub const MAX_FOUND: usize = 64;
/// The most answers of one address that `discover` keeps: one machine cannot fill the list with names.
pub const MAX_PER_ADDRESS: usize = 4;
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

/// The longest name of a machine.
pub const NAME_MAX: usize = 48;

const HEADER: &str = "azlin-lan 1";
const QUERY: &str = "azlin-lan 1\nkind query\n";

/// Why a question or an announcement did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanError {
    /// The port is taken: another announcer runs on this computer, or another program listens there.
    InUse(SocketAddr),
    /// What was to be announced cannot be read back.
    NotPlain(String),
    /// The question went to nobody.
    NotSent(String),
    /// The socket.
    Io(String),
}

impl fmt::Display for LanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LanError::InUse(at) => write!(f, "{at} is in use: another program of this computer answers on the local network, or listens on that UDP port"),
            LanError::NotPlain(name) => write!(f, "{name:?} cannot be announced: a name is letters, digits and . _ - (at most {NAME_MAX}, not starting with a dot or a dash), the program is lower case letters, digits and -"),
            LanError::NotSent(why) => write!(f, "nothing could be sent on the local network: {why}"),
            LanError::Io(why) => write!(f, "the LAN socket: {why}"),
        }
    }
}

impl std::error::Error for LanError {}

fn io(error: &std::io::Error) -> LanError {
    LanError::Io(error.to_string())
}

/// Letters, digits and `. _ -`, not starting with a dot or a dash.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// What a machine says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    /// The program that announces: `azproxy`, `azci`.
    pub program: String,
    /// The name of the machine ([`NAME_MAX`]).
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
/// When the socket cannot be made or when the question could be sent to none of the targets.
pub fn discover(settings: &DiscoverSettings) -> Result<Vec<Found>, LanError> {
    let socket = UdpSocket::bind(settings.bind).map_err(|error| io(&error))?;
    socket.set_broadcast(true).map_err(|error| io(&error))?;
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
        return Err(LanError::NotSent(why));
    }
    let deadline = Instant::now() + settings.wait;
    let mut found: Vec<Found> = Vec::new();
    let mut buffer = [0u8; MAX_DATAGRAM + 1];
    while found.len() < MAX_FOUND {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        socket.set_read_timeout(Some(deadline - now)).map_err(|error| io(&error))?;
        let (size, from) = match socket.recv_from(&mut buffer) {
            Ok(got) => got,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
            Err(error) if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::ConnectionReset) => continue,
            Err(error) => return Err(io(&error)),
        };
        // The source address says only that the datagram came from a local network: any machine there can announce any name. The host key
        // that an install shows and asks about (or `--host-key`) is what tells the right machine.
        if size > MAX_DATAGRAM || !is_lan_address(from.ip()) {
            continue;
        }
        if let Some(Message::Announce(announcement)) = parse(&buffer[..size]) {
            let one = Found { address: from.ip(), announcement };
            if !found.contains(&one) && found.iter().filter(|have| have.address == one.address).count() < MAX_PER_ADDRESS {
                found.push(one);
            }
        }
    }
    found.sort_by(|a, b| a.announcement.name.cmp(&b.announcement.name).then_with(|| a.address.cmp(&b.address)));
    Ok(found)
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
/// A name that cannot be announced, a port that is in use (another announcer on this computer), any other socket error.
pub fn announce(settings: &AnnounceSettings, me: &Announcement, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<Announced, LanError> {
    check_announcement(me)?;
    let socket = UdpSocket::bind(settings.bind).map_err(|error| match error.kind() {
        ErrorKind::AddrInUse => LanError::InUse(settings.bind),
        _ => io(&error),
    })?;
    announce_on(socket, settings.join_group, settings.seconds, me, stop, log)
}

/// Checks that what is announced can be read back by [`parse`].
///
/// # Errors
///
/// [`LanError::NotPlain`].
pub fn check_announcement(me: &Announcement) -> Result<(), LanError> {
    if parse(me.to_text().as_bytes()).as_ref() == Some(&Message::Announce(me.clone())) {
        Ok(())
    } else {
        Err(LanError::NotPlain(me.name.clone()))
    }
}

/// [`announce`] on a socket that is bound already (the tests bind one on the loopback address).
///
/// # Errors
///
/// As [`announce`], without the port that is in use.
pub fn announce_on(socket: UdpSocket, join_group: bool, seconds: u64, me: &Announcement, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<Announced, LanError> {
    check_announcement(me)?;
    let reply = me.to_text();
    let address = socket.local_addr().map_err(|error| io(&error))?;
    let joined_group = join_group
        && match socket.join_multicast_v4(&GROUP, &Ipv4Addr::UNSPECIFIED) {
            Ok(()) => true,
            Err(error) => {
                log(&format!("the multicast group {GROUP} was not joined ({error}); questions sent to the broadcast address are still answered"));
                false
            }
        };
    socket.set_read_timeout(Some(Duration::from_millis(200))).map_err(|error| io(&error))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut buffer = [0u8; MAX_DATAGRAM + 1];
    let (mut questions, mut answers) = (0u32, 0u32);
    let mut window = Instant::now();
    let mut in_window = 0u32;
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        let (size, from) = match socket.recv_from(&mut buffer) {
            Ok(got) => got,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::ConnectionReset) => continue,
            Err(error) => return Err(io(&error)),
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
#[path = "lib_test.rs"]
mod tests;
