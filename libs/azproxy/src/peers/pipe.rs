//! The database of a site that runs on one server of a network, for the relays of the others.
//!
//! The database listens on the loopback address of its server and on no other: no port is opened and no firewall is changed. The relay of
//! another server reaches it over the link the servers have among themselves ([`super::channel`]): both prove the key that the owner
//! signed into the list, and every byte is sealed. The question is `database HOST`; after the answer `open` the link carries the bytes of
//! one connection of the database protocol, in both directions, until either side ends it.
//!
//! **What the other server gets.** Bytes to the one address that the configuration of the site names on the server of the database, and
//! only where the owner said so (`lend`). It signs in to the database itself: the link gives it no user and no password.

use std::{
    cell::Cell,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::BridgeKey;
use azul_crypto::rng::OsRng;

use super::{
    channel::{self, Channel, Kind, PIECE},
    hub::{Hub, Roster},
    peer::{CONNECT_TIME, HANDSHAKE_TIME},
};
use crate::{
    control,
    relay::{
        backend::{is_loopback_host, DbAddress, TlsMode},
        store::load_config,
    },
    store::Store,
};

/// The word of the question.
static WORD: &str = "database ";
/// The word of the answer that opens the way.
static OPEN: &str = "open";
/// The connections that a server carries to its databases for the others at the same moment.
pub const MOST_LENT: usize = 96;
/// How long a connection that says nothing is carried. A server that lost its power leaves one behind, and with it the locks of its
/// transaction. No statement of the relay runs that long.
const SILENT_MOST: Duration = Duration::from_secs(300);
/// How often a connection that is carried is looked at: whether its server is still one of the network, and the database still lent.
pub const LOOK_EVERY: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 5_000 });
/// The time the rest of a record has, once its first byte is there.
const RECORD_TIME: Duration = Duration::from_secs(10);

/// The way from this server to the database of a site on another one.
pub struct Way {
    network: String,
    server: String,
    id: String,
    addresses: Vec<IpAddr>,
    port: u16,
    key: BridgeKey,
}

impl std::fmt::Debug for Way {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Way").field("network", &self.network).field("server", &self.server).finish_non_exhaustive()
    }
}

/// The way to the server `server` of the network of the proxy in `root`.
///
/// # Errors
///
/// A sentence: this server has no key or is in several networks, or none of its networks has a server of that name.
pub fn way(root: &Path, server: &str) -> Result<Way, String> {
    let store = Store::new(root);
    let key = store.bridge_key().map_err(|failure| failure.message)?;
    let own = control::proxy_fingerprint(&store).map_err(|failure| failure.message)?;
    let (roster, trouble) = Roster::read(&store, &own, &Roster::default());
    if !roster.shares_apps() {
        return Err("this server is in more than one network, and servers share a database only when they are in one".to_string());
    }
    let found = roster.lists.iter().find_map(|list| list.members.iter().find(|member| member.name == server && member.id != own).map(|member| (list.network.clone(), member.clone())));
    let (network, member) = found.ok_or_else(|| trouble.unwrap_or_else(|| format!("{server} is no other server of the network of this one")))?;
    Ok(Way { network, server: member.name, id: member.id, addresses: member.addresses, port: member.port.unwrap_or(80), key })
}

impl Way {
    /// Opens a connection to the database of `site`.
    ///
    /// # Errors
    ///
    /// The error of the link, or what the other server said.
    pub fn open(&self, site: &str) -> io::Result<Pipe> {
        self.begin(&format!("{WORD}{site}")).and_then(|(word, pipe)| if word == OPEN { Ok(pipe) } else { Err(io::Error::other(format!("{}: it gave no answer", self.server))) })
    }

    /// Asks a question on a link of its own; returns the first words of the answer and what follows them.
    ///
    /// # Errors
    ///
    /// The error of the link, or what the other server said (`refused WHY`).
    pub fn begin(&self, question: &str) -> io::Result<(String, Pipe)> {
        let mut channel = self.link()?;
        channel.set_write_time(RECORD_TIME)?;
        channel.send(Kind::Ask, question.as_bytes())?;
        let (kind, answer) = channel.receive(Instant::now() + CONNECT_TIME + RECORD_TIME)?;
        let answer = String::from_utf8_lossy(&answer).into_owned();
        if kind != Kind::Reply {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the answer does not start as one"));
        }
        if answer == "unknown" {
            return Err(io::Error::other(format!("the azproxy of {} is too old to share a database: update it", self.server)));
        }
        if let Some(why) = answer.strip_prefix("refused ") {
            return Err(io::Error::other(format!("{}: {why}", self.server)));
        }
        Ok((answer, Pipe { channel, held: Vec::new(), at: 0, time: Cell::new(RECORD_TIME), ended: false }))
    }

    fn link(&self) -> io::Result<Channel> {
        let mut last = io::Error::new(io::ErrorKind::AddrNotAvailable, format!("the signed list names no address of {}", self.server));
        for address in &self.addresses {
            let opened = TcpStream::connect_timeout(&SocketAddr::new(*address, self.port), CONNECT_TIME).and_then(|stream| {
                stream.set_nodelay(true)?;
                let request = format!("GET {}{} HTTP/1.1\r\nHost: {}\r\nConnection: Upgrade\r\nUpgrade: {}\r\n\r\n", channel::PATH_PREFIX, self.network, self.network, channel::PROTOCOL);
                channel::call(stream, request.as_bytes(), &self.network, &self.key, &self.id, &mut OsRng, Instant::now() + HANDSHAKE_TIME)
            });
            match opened {
                Ok(channel) => return Ok(channel),
                Err(error) => last = io::Error::new(error.kind(), format!("{} does not answer: {error}", self.server)),
            }
        }
        Err(last)
    }
}

/// One connection to a database on another server: what is written goes there, what is read comes from there.
pub struct Pipe {
    channel: Channel,
    held: Vec<u8>,
    at: usize,
    time: Cell<Duration>,
    ended: bool,
}

impl Pipe {
    /// How long one read waits.
    pub fn set_read_time(&self, time: Duration) {
        self.time.set(time);
    }

    /// How long one write waits.
    ///
    /// # Errors
    ///
    /// The error of the socket.
    pub fn set_write_time(&self, time: Duration) -> io::Result<()> {
        self.channel.set_write_time(time)
    }
}

/// A record that broke off in its middle: the link is of no use any more, and the error must not read as "nothing there yet".
fn broken(error: io::Error) -> io::Error {
    if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) {
        io::Error::new(io::ErrorKind::ConnectionAborted, "the link to the other server broke off")
    } else {
        error
    }
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.at < self.held.len() || buffer.is_empty() {
                let count = (self.held.len() - self.at).min(buffer.len());
                buffer[..count].copy_from_slice(&self.held[self.at..self.at + count]);
                self.at += count;
                return Ok(count);
            }
            if self.ended {
                return Ok(0);
            }
            if !self.channel.wait(self.time.get())? {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match self.channel.receive(Instant::now() + RECORD_TIME).map_err(broken)? {
                (Kind::Data, piece) => (self.held, self.at) = (piece, 0),
                (Kind::End, _) => self.ended = true,
                _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "the other server sent something else than bytes of the database")),
            }
        }
    }
}

impl Write for Pipe {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let piece = &buffer[..buffer.len().min(PIECE)];
        if !piece.is_empty() {
            self.channel.send(Kind::Data, piece)?;
        }
        Ok(piece.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The site a question asks the database of, when it is one.
#[must_use]
pub fn wanted(question: &str) -> Option<&str> {
    question.strip_prefix(WORD)
}

/// The address of the database of `site` here, when the owner lends it to the other servers.
///
/// # Errors
///
/// A sentence for the owner of the other server. It names no address and no user.
pub(crate) fn address_here(root: &Path, site: &str) -> Result<SocketAddr, String> {
    let not_lent = || format!("it lends no database of {site}");
    let folder = Store::new(root).site(site).map_err(|_| not_lent())?.relay_dir();
    if !folder.join("config.toml").is_file() {
        return Err(not_lent());
    }
    let config = load_config(&folder).map_err(|_| format!("the configuration of its database of {site} cannot be read"))?;
    // A database that is on its way elsewhere is not lent: the other server goes there itself.
    if !config.lend || config.tls != TlsMode::Disabled {
        return Err(not_lent());
    }
    let address = config.address.as_deref().and_then(|text| DbAddress::parse(config.engine, text).ok()).filter(|address| is_loopback_host(&address.host)).ok_or_else(not_lent)?;
    let host = address.host.trim_matches(['[', ']']).parse::<IpAddr>().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    Ok(SocketAddr::new(host, address.port))
}

/// Gives a place back.
struct Place<'a>(&'a Hub);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.lent.give_back();
    }
}

/// Carries one connection of the server `channel.peer` to the database of `site`, until it ends.
pub(crate) fn lend(hub: &Arc<Hub>, network: &str, mut channel: Channel, site: &str) {
    let refuse = |channel: &mut Channel, why: &str| {
        let _ = channel.send(Kind::Reply, format!("refused {why}").as_bytes());
        let _ = channel.send(Kind::End, b"");
    };
    if !hub.shares_apps() {
        return refuse(&mut channel, "it is in more than one network, and servers share a database only when they are in one");
    }
    if !hub.lent.take(MOST_LENT, Duration::ZERO) {
        return refuse(&mut channel, "it carries as many connections to its databases as it may");
    }
    let _place = Place(hub);
    let address = match address_here(hub.store_root(), site) {
        Ok(address) => address,
        Err(why) => return refuse(&mut channel, &why),
    };
    let database = match TcpStream::connect_timeout(&address, CONNECT_TIME) {
        Ok(database) => database,
        Err(_) => return refuse(&mut channel, "its database does not answer"),
    };
    let _ = database.set_nodelay(true);
    let peer = channel.peer.clone();
    if channel.send(Kind::Reply, OPEN.as_bytes()).is_ok() {
        // It ends too when the owner lends the database no more, or another one: a removal counts on it.
        let _ = carry(channel, database, &mut || hub.roster().is_member(network, &peer, hub.own()) && address_here(hub.store_root(), site) == Ok(address));
    }
}

/// Carries the bytes both ways until one side ends, nothing was said for [`SILENT_MOST`], or `stays` says no.
fn carry(channel: Channel, database: TcpStream, stays: &mut dyn FnMut() -> bool) -> io::Result<()> {
    let (mut out, mut back) = channel.split()?;
    let started = Instant::now();
    let elapsed = move || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let last = Arc::new(AtomicU64::new(0));
    let mut answers = database.try_clone()?;
    database.set_write_timeout(Some(RECORD_TIME))?;
    let ending = thread::Builder::new().name("azproxy-database".to_string()).spawn({
        let last = Arc::clone(&last);
        move || {
            let mut buffer = vec![0u8; PIECE];
            loop {
                match answers.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        last.store(elapsed(), Ordering::Relaxed);
                        if out.send(Kind::Data, &buffer[..count]).is_err() {
                            break;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = out.send(Kind::End, b"");
            // The other half waits for bytes of a caller who has nothing more to say.
            let _ = answers.shutdown(Shutdown::Both);
        }
    })?;
    let mut database = database;
    let mut looked = Instant::now();
    let result = loop {
        // A busy connection is looked at too: one of a server that was taken off the list ends.
        if looked.elapsed() >= LOOK_EVERY {
            looked = Instant::now();
            let silent = elapsed().saturating_sub(last.load(Ordering::Relaxed));
            if ending.is_finished() || u128::from(silent) >= SILENT_MOST.as_millis() || !stays() {
                break Ok(());
            }
        }
        match back.wait(LOOK_EVERY) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => break Err(error),
        }
        match back.receive(Instant::now() + RECORD_TIME) {
            Ok((Kind::Data, piece)) => {
                last.store(elapsed(), Ordering::Relaxed);
                if let Err(error) = database.write_all(&piece) {
                    break Err(error);
                }
            }
            Ok(_) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    let _ = database.shutdown(Shutdown::Both);
    // The bytes the database gave last are sent before the link ends, unless the caller takes none.
    let _ = ending.join();
    back.end();
    result
}

#[cfg(test)]
#[path = "pipe_test.rs"]
mod tests;
