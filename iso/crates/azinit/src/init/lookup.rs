//! The addresses of a name that init itself has to reach: a time server.
//!
//! init asks every name server of `/etc/resolv.conf` at once and takes the packets that come back. What stands in them is read by a program without rights, one for
//! each packet ([`super::net_reader::addresses`]). The store and the other programs ask for their names themselves.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

use rustix::event::{poll, PollFd, PollFlags, Timespec};

use super::net_reader::{
    self,
    names::{Asked, Family, Name},
    Known, PACKET_MOST,
};

/// The file with the name servers. init writes it.
const SERVERS: &str = "/etc/resolv.conf";
/// So many reasons are kept for the log.
const WHYS_MOST: usize = 12;

/// How a name is asked for.
pub struct Lookup<'a> {
    pub servers: Vec<SocketAddr>,
    /// Reads an answer, or says why it is none.
    pub read: &'a dyn Fn(&[u8], &Asked) -> Result<Known, String>,
    /// So often the question goes out to those who did not answer.
    pub tries: u32,
    /// So long each try takes at most.
    pub wait: Duration,
    /// So long the addresses of the other family may still come when there is one address: a name server that never answers for IPv6 costs no more.
    pub other_family: Duration,
}

/// One question on its way to one name server.
struct Sent {
    /// It takes packets from this server only.
    socket: UdpSocket,
    server: SocketAddr,
    asked: Asked,
    state: State,
}

enum State {
    Waits,
    Answered(Vec<IpAddr>),
}

/// The addresses of `name`, the ones that this server has a way to first.
///
/// # Errors
/// Nobody knows an address of it. The words begin with the name.
pub fn addresses(name: &str) -> Result<Vec<IpAddr>, String> {
    let file = std::fs::read_to_string(SERVERS).map_err(|e| format!("{name}: {SERVERS}: {e}"))?;
    let lookup = Lookup {
        servers: servers_in(&file),
        read: &|packet, asked| net_reader::addresses(packet, asked).map_err(|e| e.to_string()),
        tries: 3,
        wait: Duration::from_secs(1),
        other_family: Duration::from_millis(300),
    };
    let mut all = lookup.addresses(name)?;
    // the order stays among those with a way, and among those without one
    all.sort_by_key(|address| !has_a_way(*address));
    Ok(all)
}

/// The name servers in the text of `/etc/resolv.conf`: lines like `nameserver 9.9.9.9`.
fn servers_in(file: &str) -> Vec<SocketAddr> {
    let addresses = file
        .lines()
        .filter_map(|line| line.strip_prefix("nameserver "));
    addresses
        .filter_map(|address| address.trim().parse::<IpAddr>().ok())
        .map(|address| SocketAddr::new(address, 53))
        .collect()
}

/// Whether the kernel knows a way to `address`. It sends nothing for this answer.
fn has_a_way(address: IpAddr) -> bool {
    socket_to(SocketAddr::new(address, 9)).is_ok()
}

/// A socket on a port that the system picks, for one other computer.
pub(super) fn socket_to(other: SocketAddr) -> io::Result<UdpSocket> {
    let any = match other {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let socket = UdpSocket::bind(SocketAddr::new(any, 0))?;
    socket.connect(other)?;
    Ok(socket)
}

impl Lookup<'_> {
    /// The addresses of `name`: one for IPv4, one for IPv6, and so on, so that the first few of them are of both kinds.
    ///
    /// # Errors
    /// No server gives one. The words begin with the name.
    pub fn addresses(&self, name: &str) -> Result<Vec<IpAddr>, String> {
        let asked = Name::parse(name).ok_or_else(|| format!("{name}: this is no name"))?;
        let mut whys = Whys::default();
        let mut all: Vec<Sent> = Vec::new();
        for server in &self.servers {
            for family in Family::ALL {
                match Sent::to(*server, family, &asked) {
                    Ok(one) => all.push(one),
                    Err(e) => whys.add(*server, &e),
                }
            }
        }
        for _ in 0..self.tries {
            if !is_open(&all) || all.iter().any(Sent::has_addresses) {
                break;
            }
            for one in all.iter().filter(|one| one.waits()) {
                if let Err(e) = one.socket.send(&one.asked.packet()) {
                    whys.add(one.server, &e);
                }
            }
            self.listen(&mut all, &mut whys);
        }
        let (v4, v6) = (found(&all, Family::V4), found(&all, Family::V6));
        let both = in_turn(v4, v6);
        if both.is_empty() {
            return Err(format!("{name}: {whys}"));
        }
        Ok(both)
    }

    /// Takes what comes until each family has its addresses, or the time of this try is over.
    fn listen(&self, all: &mut [Sent], whys: &mut Whys) {
        let mut until = Instant::now() + self.wait;
        while is_open(all) && Instant::now() < until {
            let had_one = all.iter().any(Sent::has_addresses);
            let Ok(ready) = ready(all, until) else {
                return;
            };
            if ready.is_empty() {
                return;
            }
            for at in ready {
                let Some(one) = all.get_mut(at) else {
                    continue;
                };
                let mut packet = [0u8; PACKET_MOST];
                let said = one.socket.recv(&mut packet).map_err(|e| e.to_string());
                let said = said.and_then(|length| {
                    (self.read)(packet.get(..length).unwrap_or_default(), &one.asked)
                });
                match said {
                    Ok(Known::Addresses(addresses)) => one.state = State::Answered(addresses),
                    Ok(Known::NoSuchName) => {
                        whys.add(one.server, &"there is no such name");
                        one.state = State::Answered(Vec::new());
                    }
                    // perhaps the right one still comes
                    Err(why) => whys.add(one.server, &why),
                }
            }
            if !had_one && all.iter().any(Sent::has_addresses) {
                until = until.min(Instant::now() + self.other_family);
            }
        }
    }
}

/// Why there is no address, for the log. A computer that sends a thousand wrong packets is named once.
#[derive(Default)]
struct Whys(Vec<String>);

impl Whys {
    fn add(&mut self, server: SocketAddr, why: &dyn std::fmt::Display) {
        let why = format!("{server}: {why}");
        if self.0.len() < WHYS_MOST && !self.0.contains(&why) {
            self.0.push(why);
        }
    }
}

impl std::fmt::Display for Whys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.as_slice() {
            [] => f.write_str("no name server gives an address"),
            some => f.write_str(&some.join("; ")),
        }
    }
}

impl Sent {
    fn to(server: SocketAddr, family: Family, name: &Name) -> io::Result<Sent> {
        // nobody else knows this number, and the answer has to have it
        let [a, b, ..] = super::sntp::cookie().to_be_bytes();
        let socket = socket_to(server)?;
        // the kernel may say that a packet is there and then find it broken
        socket.set_nonblocking(true)?;
        Ok(Sent {
            socket,
            server,
            asked: Asked {
                number: u16::from_be_bytes([a, b]),
                family,
                name: name.clone(),
            },
            state: State::Waits,
        })
    }

    fn waits(&self) -> bool {
        matches!(self.state, State::Waits)
    }

    fn has_addresses(&self) -> bool {
        matches!(&self.state, State::Answered(addresses) if !addresses.is_empty())
    }
}

/// The addresses of one family, as the first server in the list gives them that has some.
fn found(all: &[Sent], family: Family) -> Vec<IpAddr> {
    let mut of_it = all.iter().filter(|one| one.asked.family == family);
    of_it
        .find_map(|one| match &one.state {
            State::Answered(addresses) if !addresses.is_empty() => Some(addresses.clone()),
            State::Answered(_) | State::Waits => None,
        })
        .unwrap_or_default()
}

/// Whether an answer is still worth waiting for: a family has no address yet, and a server that was asked for it is silent. One server may say that there is no
/// such name, and the next one knows it: a name that is only known inside a company.
fn is_open(all: &[Sent]) -> bool {
    Family::ALL.into_iter().any(|family| {
        let of_it = || all.iter().filter(|one| one.asked.family == family);
        !of_it().any(Sent::has_addresses) && of_it().any(Sent::waits)
    })
}

/// Waits until `until` for a packet, and gives the places of the questions that have one. None: the time is over.
fn ready(all: &[Sent], until: Instant) -> io::Result<Vec<usize>> {
    let waiting = all.iter().enumerate().filter(|(_, one)| one.waits());
    let (places, mut asked): (Vec<usize>, Vec<PollFd<'_>>) = waiting
        .map(|(at, one)| (at, PollFd::new(&one.socket, PollFlags::IN)))
        .unzip();
    let left = until.saturating_duration_since(Instant::now());
    let left = Timespec::try_from(left).map_err(io::Error::other)?;
    match poll(&mut asked, Some(&left)) {
        Ok(_) => {}
        // the next look waits for the rest of the time
        Err(rustix::io::Errno::INTR) => return ready(all, until),
        Err(e) => return Err(e.into()),
    }
    let has_one = |fd: &PollFd<'_>| !fd.revents().is_empty();
    let both = places.into_iter().zip(&asked);
    Ok(both
        .filter(|(_, fd)| has_one(fd))
        .map(|(at, _)| at)
        .collect())
}

/// One of the first, one of the second, and so on.
fn in_turn(first: Vec<IpAddr>, second: Vec<IpAddr>) -> Vec<IpAddr> {
    let mut out = Vec::with_capacity(first.len() + second.len());
    let (mut first, mut second) = (first.into_iter(), second.into_iter());
    loop {
        let (one, other) = (first.next(), second.next());
        if one.is_none() && other.is_none() {
            return out;
        }
        out.extend(one);
        out.extend(other);
    }
}

#[cfg(test)]
#[path = "lookup_test.rs"]
mod tests;
