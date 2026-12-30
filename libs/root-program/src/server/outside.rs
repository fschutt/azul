//! What the program asks of computers elsewhere: the addresses of names, and whether a mail server answers.
//!
//! The answers are written by others, so root does not read them. A second process of this program does, with an account that systemd makes for that
//! moment and that owns nothing:
//!
//! ```text
//! azlin-root order                                       as root, with the order
//!   -> systemd-run --property=DynamicUser=yes ... -- /usr/local/bin/azlin-root outside
//!        {"knock":{"hosts":["mx01.example.net"],"port":25}}         its standard input
//!        {"knocked":[{"greeted":{"code":220}}]}                     its answer, which has only numbers and words of ours
//! ```

use std::{
    io::{self, Read as _, Write as _},
    net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs as _},
    process::ExitCode,
    time::{Duration, Instant},
};

use azlin_known::Read;
use azlin_orders::{program_path, server::kernel, OrderSet as _};
use azlin_run_program::Input;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::system::{as_nobody, Said, System};
use crate::{names::DnsName, watch::reputation::Knock, Order, Seen};

/// The word for `main` that starts the second process.
pub const WORD: &str = "outside";

const QUESTION_MOST: u64 = 64 << 10;
/// How long the second process may take.
const TIME: Duration = Duration::from_secs(80);
/// How long all names together may take. A name that was not asked by then is not known.
const NAMES_TIME: Duration = Duration::from_secs(60);
/// The block lists refuse a computer that asks too fast.
const BETWEEN_NAMES: Duration = Duration::from_secs(1);
/// The most addresses of one name.
const ADDRESSES_MOST: usize = 16;

/// How long one mail server may take.
#[derive(Clone, Copy)]
struct Times {
    connect: Duration,
    /// From the connection on. Most servers greet at once, and some wait a few seconds on purpose.
    greeting: Duration,
}

static TIMES: Times = Times { connect: Duration::from_secs(10), greeting: Duration::from_secs(6) };
/// Longer than any greeting.
const GREETING_MOST: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum Question {
    Addresses { names: Vec<DnsName> },
    Knock { hosts: Vec<DnsName>, port: u16 },
}

/// One entry for each name or host, in the order of the question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Answer {
    Addresses(Vec<Seen<Vec<Ipv4Addr>>>),
    Knocked(Vec<Knock>),
}

/// `None`: the second process did not run, or its answer cannot be read.
fn ask(system: &dyn System, question: &Question) -> Option<Answer> {
    let input = Input::Bytes(Zeroizing::new(serde_json::to_vec(question).ok()?));
    match as_nobody(system, &[&program_path(Order::NAME), WORD], input, TIME) {
        Said::Code { code: 0, printed } => serde_json::from_str(&printed).ok(),
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => None,
    }
}

/// The IPv4 addresses of each name.
pub(super) fn addresses(system: &dyn System, names: &[DnsName]) -> Vec<Seen<Vec<Ipv4Addr>>> {
    match ask(system, &Question::Addresses { names: names.to_vec() }) {
        Some(Answer::Addresses(found)) if found.len() == names.len() => found,
        Some(Answer::Addresses(_) | Answer::Knocked(_)) | None => vec![Seen::NotKnown; names.len()],
    }
}

/// Calls each host at `port` and waits for its greeting. No word is sent. `None`: nobody was called, or nobody knows what they said.
pub(super) fn knock(system: &dyn System, hosts: &[DnsName], port: u16) -> Option<Vec<Knock>> {
    match ask(system, &Question::Knock { hosts: hosts.to_vec(), port }) {
        Some(Answer::Knocked(knocked)) if knocked.len() == hosts.len() => Some(knocked),
        Some(Answer::Addresses(_) | Answer::Knocked(_)) | None => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the second process

/// The `main` of the second process. It does nothing as root.
#[must_use]
pub fn main() -> ExitCode {
    if kernel::user() == 0 {
        eprintln!("this part of the program does not run as root");
        return ExitCode::from(2);
    }
    let mut text = Vec::new();
    let read = io::stdin().take(QUESTION_MOST).read_to_end(&mut text);
    let question = match (read, serde_json::from_slice(&text)) {
        (Ok(_), Ok(question)) => question,
        (Err(_), _) | (_, Err(_)) => return ExitCode::from(2),
    };
    let answer = match question {
        Question::Addresses { names } => Answer::Addresses(in_turn(&names, &kernel::addresses_of, &std::thread::sleep)),
        Question::Knock { hosts, port } => Answer::Knocked(all_at_once(&hosts, port)),
    };
    match serde_json::to_vec(&answer).map(|answer| io::stdout().write_all(&answer)) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(_)) | Err(_) => ExitCode::FAILURE,
    }
}

fn in_turn(names: &[DnsName], look: &dyn Fn(&str) -> Read<Vec<Ipv4Addr>>, wait: &dyn Fn(Duration)) -> Vec<Seen<Vec<Ipv4Addr>>> {
    let until = Instant::now() + NAMES_TIME;
    let one = |(at, name): (usize, &DnsName)| {
        if at > 0 {
            wait(BETWEEN_NAMES);
        }
        if Instant::now() >= until {
            return Seen::NotKnown;
        }
        match look(name.as_str()) {
            Read::Known(mut addresses) => {
                addresses.truncate(ADDRESSES_MOST);
                Seen::Known(addresses)
            }
            Read::NotThere => Seen::Known(Vec::new()),
            Read::NotKnown(_) => Seen::NotKnown,
        }
    };
    names.iter().enumerate().map(one).collect()
}

fn all_at_once(hosts: &[DnsName], port: u16) -> Vec<Knock> {
    let one = |host: &DnsName| match (host.as_str(), port).to_socket_addrs() {
        Ok(places) => call(places.collect(), TIMES),
        Err(_) => Knock::NoName,
    };
    std::thread::scope(|scope| {
        let calls: Vec<_> = hosts.iter().map(|host| scope.spawn(move || one(host))).collect();
        calls.into_iter().map(|call| call.join().unwrap_or(Knock::Failed)).collect()
    })
}

/// Calls the addresses of one host until one takes the connection. The ones of IPv4 come first, because not every server has a way out over IPv6.
fn call(mut places: Vec<SocketAddr>, times: Times) -> Knock {
    places.sort_by_key(SocketAddr::is_ipv6);
    let until = Instant::now() + times.connect;
    let mut came = Knock::NoName;
    for place in places {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Knock::TimedOut;
        }
        let not = match TcpStream::connect_timeout(&place, left) {
            Ok(stream) => return greeting(&stream, times.greeting),
            Err(error) => match error.kind() {
                io::ErrorKind::ConnectionRefused => Knock::Refused,
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Knock::TimedOut,
                _ => Knock::Failed,
            },
        };
        // an address without a way there says less than one that refused
        came = match came {
            Knock::NoName | Knock::Failed => not,
            Knock::Greeted { .. } | Knock::Refused | Knock::TimedOut | Knock::Silent => came,
        };
    }
    came
}

/// Reads the first line that the other side says.
fn greeting(mut stream: &TcpStream, time: Duration) -> Knock {
    let until = Instant::now() + time;
    let (mut said, mut some) = (Vec::new(), [0_u8; 256]);
    while !said.contains(&b'\n') && said.len() < GREETING_MOST {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return Knock::Silent;
        }
        match stream.read(&mut some) {
            Ok(0) | Err(_) => return Knock::Silent,
            Ok(count) => said.extend_from_slice(&some[..count]),
        }
    }
    let code = said.get(..3).and_then(|three| std::str::from_utf8(three).ok()).and_then(|three| three.parse().ok());
    match code {
        Some(code) if (100..=599).contains(&code) => Knock::Greeted { code },
        Some(_) | None => Knock::Failed,
    }
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod outside_test;
