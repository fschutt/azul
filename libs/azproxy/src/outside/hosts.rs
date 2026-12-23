//! The host door: a proxy for HTTPS, as every program for the web can use one (`HTTPS_PROXY`). It knows one request, `CONNECT NAME:443`, and
//! connects to the hosts that the signed file of the version names in `run.reach`, and to no other. What goes through is the app's own TLS:
//! this program sees neither its key nor its answers, and it lets nothing through before the first message of the TLS names the same host
//! ([`crate::functions::reach::hello_for`]).
//!
//! The name is looked up once, here. One address that is not public refuses it, and the connection goes to an address that was looked at
//! ([`crate::functions::reach::connect_public`]), so a name that changes between the look and the connection leads nowhere else.

use std::{
    fmt,
    io::{self, BufReader, Write},
    net::{IpAddr, TcpStream},
    os::unix::net::UnixStream,
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_sdt::proxy::valid_host;

use super::smtp::Login;
use crate::{
    acme::unbase64,
    door::{hear, Entered, Guest, Heard},
    functions::reach::{hello_for, pass, Connect, NoHello, NoWay, CONNECT_WAIT},
};

/// The bytes of the head of a request, and how long an app may take to send it.
const MOST_HEAD: usize = 8 * 1024;
const HEAD_WAIT: Duration = Duration::from_secs(10);
/// The requests of one connection. Some programs ask without a login first, and again with it when they are told to.
const MOST_ASKED: usize = 4;
/// How long an app may take no bytes that a host sent.
const WRITE_WAIT: Duration = Duration::from_secs(120);
/// The one port behind a name.
const PORT: u16 = 443;

/// Whether a version may go to a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Listed {
    Yes,
    /// `run.reach` of the version does not name it.
    No,
    /// The version is not on the site any more.
    OldVersion,
}

/// Why an app does not get to a host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum No {
    NotUnderstood,
    /// Another request than `CONNECT`: only HTTPS goes through.
    NotConnect,
    /// No login, or one that no version of this site was given.
    SignIn,
    Port(u16),
    NotListed,
    OldVersion,
    Way(NoWay),
    /// What the app said on its connection is not TLS.
    NotTls,
    /// The TLS is for another host than the one that the app asked for.
    OtherName(Option<String>),
}

/// The kinds of [`No`], for a file and for another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    NotUnderstood,
    NotConnect,
    SignIn,
    Port,
    NotListed,
    OldVersion,
    NoAddress,
    NotPublic,
    Here,
    Silent,
    NotTls,
    OtherName,
}

impl Kind {
    pub const ALL: [Kind; 12] = [Kind::NotUnderstood, Kind::NotConnect, Kind::SignIn, Kind::Port, Kind::NotListed, Kind::OldVersion, Kind::NoAddress, Kind::NotPublic, Kind::Here, Kind::Silent, Kind::NotTls, Kind::OtherName];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::NotUnderstood => "not-understood",
            Kind::NotConnect => "not-connect",
            Kind::SignIn => "sign-in",
            Kind::Port => "port",
            Kind::NotListed => "not-listed",
            Kind::OldVersion => "old-version",
            Kind::NoAddress => "no-address",
            Kind::NotPublic => "not-public",
            Kind::Here => "here",
            Kind::Silent => "silent",
            Kind::NotTls => "not-tls",
            Kind::OtherName => "other-name",
        }
    }

    /// The one with this word; `None` is a word that this version does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

impl No {
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            No::NotUnderstood => Kind::NotUnderstood,
            No::NotConnect => Kind::NotConnect,
            No::SignIn => Kind::SignIn,
            No::Port(_) => Kind::Port,
            No::NotListed => Kind::NotListed,
            No::OldVersion => Kind::OldVersion,
            No::Way(NoWay::NoAddress { .. }) => Kind::NoAddress,
            No::Way(NoWay::NotPublic { .. }) => Kind::NotPublic,
            No::Way(NoWay::Here { .. }) => Kind::Here,
            No::Way(NoWay::Silent { .. }) => Kind::Silent,
            No::NotTls => Kind::NotTls,
            No::OtherName(_) => Kind::OtherName,
        }
    }

    /// The status of the answer.
    fn status(&self) -> &'static str {
        match self {
            No::NotUnderstood => "400 Bad Request",
            No::NotConnect => "405 Method Not Allowed",
            No::SignIn => "407 Proxy Authentication Required",
            No::Port(_) | No::NotListed | No::OldVersion | No::NotTls | No::OtherName(_) | No::Way(NoWay::NotPublic { .. } | NoWay::Here { .. }) => "403 Forbidden",
            No::Way(NoWay::NoAddress { .. }) => "502 Bad Gateway",
            No::Way(NoWay::Silent { .. }) => "504 Gateway Timeout",
        }
    }

    /// The sentence for the app. Which address of a private network a name leads to is for the log and not for the app.
    fn for_app(&self) -> String {
        match self {
            No::Way(NoWay::NotPublic { host, .. } | NoWay::Here { host }) => format!("{host} leads to no public address"),
            No::NotUnderstood | No::NotConnect | No::SignIn | No::Port(_) | No::NotListed | No::OldVersion | No::NotTls | No::OtherName(_) | No::Way(NoWay::NoAddress { .. } | NoWay::Silent { .. }) => self.to_string(),
        }
    }
}

impl fmt::Display for No {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            No::NotUnderstood => out.write_str("the request is not understood"),
            No::NotConnect => out.write_str("only HTTPS goes through this proxy"),
            No::SignIn => out.write_str("this is not the login of an app of this site"),
            No::Port(port) => write!(out, "port {port} is not open: only {PORT} is"),
            No::NotListed => out.write_str("the host is not in run.reach of azproxy.json"),
            No::OldVersion => out.write_str("the version is not on the site any more"),
            No::Way(way) => way.fmt(out),
            No::NotTls => NoHello::NotTls.fmt(out),
            No::OtherName(name) => NoHello::OtherName { name: name.clone() }.fmt(out),
        }
    }
}

/// A host that an app of the site asked for and did not get to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub version: u64,
    pub host: String,
    pub no: No,
}

/// What the door needs. A test hands in its own.
#[derive(Clone)]
pub struct Desk {
    pub login: Login,
    pub listed: Arc<dyn Fn(u64, &str) -> Listed + Send + Sync>,
    pub connect: Connect,
    /// Gets what was refused to an app that is signed in.
    pub refused: Arc<dyn Fn(&Refused) + Send + Sync>,
}

/// Whether the head of a request is over: an empty line, also of a program that writes only LF.
fn is_head(said: &[u8]) -> bool {
    said.ends_with(b"\n\r\n") || said.ends_with(b"\n\n")
}

fn lines_of(head: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(head).lines().map(str::trim_end).filter(|line| !line.is_empty()).map(str::to_string).collect()
}

/// The version whose login stands in the head.
fn version_of(lines: &[String], login: &Login) -> Option<u64> {
    let value = lines.iter().skip(1).find_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("proxy-authorization")).map(|(_, value)| value.trim()))?;
    let (kind, text) = value.split_once(' ')?;
    if !kind.eq_ignore_ascii_case("basic") {
        return None;
    }
    let pair = String::from_utf8(unbase64(text.trim(), false)?).ok()?;
    let (user, password) = pair.split_once(':')?;
    login(user, password)
}

/// The host and the port of `CONNECT NAME:PORT HTTP/1.1`.
fn target_of(line: &str) -> Result<(String, u16), No> {
    let mut words = line.split(' ');
    let (Some(method), Some(target), Some(protocol), None) = (words.next(), words.next(), words.next(), words.next()) else { return Err(No::NotUnderstood) };
    if !protocol.starts_with("HTTP/1.") {
        return Err(No::NotUnderstood);
    }
    if method != "CONNECT" {
        return Err(No::NotConnect);
    }
    let (host, port) = target.rsplit_once(':').ok_or(No::NotUnderstood)?;
    let port = port.parse::<u16>().map_err(|_| No::NotUnderstood)?;
    let host = host.trim_start_matches('[').trim_end_matches([']', '.']).to_ascii_lowercase();
    // An address is understood, and stands on no list.
    if !valid_host(&host) && host.parse::<IpAddr>().is_err() {
        return Err(No::NotUnderstood);
    }
    Ok((host, port))
}

/// The host of a request and the connection to it, or why there is none.
fn way(lines: &[String], version: u64, desk: &Desk) -> Result<(String, TcpStream), (String, No)> {
    let (host, port) = target_of(lines.first().map_or("", String::as_str)).map_err(|no| (String::new(), no))?;
    let no = if port == PORT {
        match (desk.listed)(version, &host) {
            Listed::Yes => match (desk.connect)(&host, PORT, CONNECT_WAIT) {
                Ok(stream) => return Ok((host, stream)),
                Err(way) => No::Way(way),
            },
            Listed::No => No::NotListed,
            Listed::OldVersion => No::OldVersion,
        }
    } else {
        No::Port(port)
    };
    Err((host, no))
}

fn answer(mut out: &UnixStream, no: &No) -> io::Result<()> {
    let body = format!("{}\n", no.for_app());
    let more = match no.kind() {
        // The connection stays: the program asks again on it, with its login.
        Kind::SignIn => "Proxy-Authenticate: Basic realm=\"azproxy\"\r\nProxy-Connection: keep-alive\r\n",
        Kind::NotConnect => "Allow: CONNECT\r\nConnection: close\r\n",
        Kind::NotUnderstood | Kind::Port | Kind::NotListed | Kind::OldVersion | Kind::NoAddress | Kind::NotPublic | Kind::Here | Kind::Silent | Kind::NotTls | Kind::OtherName => "Connection: close\r\n",
    };
    out.write_all(format!("HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n{more}\r\n{body}", no.status(), body.len()).as_bytes())
}

/// One connection of an app: its request, the answer, then the bytes both ways until one side ends.
pub fn serve(stream: &UnixStream, guest: &Guest, desk: &Desk) {
    if stream.set_read_timeout(Some(HEAD_WAIT)).and_then(|()| stream.set_write_timeout(Some(WRITE_WAIT))).is_err() {
        return;
    }
    let mut reader = BufReader::new(stream);
    for _ in 0..MOST_ASKED {
        // An app that says nothing, or that is gone, is nothing to tell.
        let Ok(heard) = hear(&mut reader, MOST_HEAD, Instant::now() + HEAD_WAIT, is_head) else { return };
        let lines = match heard {
            Heard::Said(head) => lines_of(&head),
            Heard::TooLong => {
                // drop: the app gets the reason when it is still there, and the connection closes either way
                let _ = answer(stream, &No::NotUnderstood);
                return;
            }
            Heard::Gone => return,
        };
        let Some(version) = version_of(&lines, &desk.login) else {
            if answer(stream, &No::SignIn).is_err() {
                return;
            }
            continue;
        };
        match guest.enter(stream) {
            Entered::In => {}
            Entered::Full => return,
        }
        match way(&lines, version, desk) {
            Ok((name, host)) => {
                let mut out = stream;
                if out.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").is_err() {
                    return;
                }
                // The app may have sent the beginning of its TLS behind its request without waiting. From here on it hears no reason, only the end.
                let no = match hello_for(stream, reader.buffer(), &name) {
                    Ok(first) => {
                        if (&host).write_all(&first).is_ok() {
                            pass(stream, &host);
                        }
                        return;
                    }
                    Err(NoHello::Gone) => return,
                    Err(NoHello::NotTls) => No::NotTls,
                    Err(NoHello::OtherName { name }) => No::OtherName(name),
                };
                (desk.refused)(&Refused { version, host: name, no });
            }
            Err((host, no)) => {
                (desk.refused)(&Refused { version, host, no: no.clone() });
                // drop: as above, the connection closes either way
                let _ = answer(stream, &no);
            }
        }
        return;
    }
}

#[cfg(test)]
#[path = "hosts_test.rs"]
mod tests;
