//! `azproxy deploy FOLDER --site HOST --key-env NAME`: the computer that has a deploy key, a CI job for one. It needs no account on a server and no
//! key of the owner: it asks the servers of the site which number is next, packages the folder, signs the package with the deploy key and
//! uploads it over HTTPS to every address that the name of the site has.
//!
//! The certificate of the server is checked by the roots that browsers trust, and by the name of the site, whatever address is asked. Plain HTTP
//! is for a proxy on this computer only.

use std::{
    fs,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    path::Path,
    sync::Arc,
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    pack::FixedLedger,
    text::{hex, unhex},
};
use azlin_mesh::answer::Cause as _;
use azlin_tls::trust::Blocked;
use azul_crypto::Rng;
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{json, Value};

use super::{
    list::May,
    take::{Done, Shown, NUMBER_ROOM},
    ticket::{self, Do, Link, Ticket},
    Secret, PATH,
};
use crate::{
    args::Parsed,
    cli::{home_of, say, Env},
    firstrun::{self, Silence, Stage},
    firstrun_order::{self, AppRow, AppStand, End},
    limits::Limits,
    outcome::{self, Answers, Cause, Left, Net, Reason, Sent},
    package::project::{self, Wanted},
    packager::{self, FolderRequest, PhpRequest},
    plan::{self, MAX_GRANT_SECONDS, MIN_GRANT_SECONDS},
    records::{Refusal, FINGERPRINT_DIGITS},
    service_state::Word,
};

/// The most addresses of a site that are asked.
const MOST_SERVERS: usize = 16;
const CONNECT: Duration = Duration::from_secs(10);
/// The longest a server is silent: it reads, checks and unpacks a large package in this time.
const SILENCE: Duration = Duration::from_secs(600);
/// The most bytes of an answer.
const MOST_ANSWER: u64 = 64 * 1024;
/// How often a number is asked for again when somebody else took it, and how often a server that is busy is asked.
const TRIES: usize = 4;
const BUSY_TRIES: usize = 12;
const BUSY_WAIT: Duration = Duration::from_secs(5);
/// How often the servers are asked how the setup goes.
const SETUP_WAIT: Duration = Duration::from_secs(3);
/// The highest number that a job gives a version. Numbers count up from 1; one that is far beyond comes from a server that is not right.
const MOST_NUMBER: u64 = 1_000_000_000_000;
/// The variables that name the commit of a CI job, when `--commit` does not.
static COMMIT_VARS: [&str; 4] = ["AZCI_COMMIT", "GITHUB_SHA", "FORGEJO_SHA", "CI_COMMIT_SHA"];

/// One server of the site, by its address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct At {
    pub address: SocketAddr,
    /// Plain HTTP: for an address of this computer only.
    pub plain: bool,
}

impl At {
    /// Reads `--at`: `ADDRESS`, `ADDRESS:PORT`, or `http://ADDRESS:PORT` for this computer.
    ///
    /// # Errors
    ///
    /// A usage failure for anything else.
    pub fn parse(text: &str) -> Result<At, Failure> {
        let bad = || Failure::usage(format!("deploy: --at {text:?}: write ADDRESS or ADDRESS:PORT of a server, or http://127.0.0.1:PORT for a proxy on this computer"));
        let (plain, rest) = match (text.strip_prefix("http://"), text.strip_prefix("https://")) {
            (Some(rest), _) => (true, rest),
            (None, Some(rest)) => (false, rest),
            (None, None) => (false, text),
        };
        let rest = rest.trim_end_matches('/');
        let port = if plain { 80 } else { 443 };
        let bare = rest.trim_start_matches('[').trim_end_matches(']');
        let address = rest.parse::<SocketAddr>().ok().or_else(|| bare.parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, port))).ok_or_else(bad)?;
        if plain && !address.ip().is_loopback() {
            return Err(Failure::usage("deploy: plain HTTP is for a proxy on this computer only: leave http:// out and the upload goes over HTTPS"));
        }
        Ok(At { address, plain })
    }

    /// Its name in the rows: the address, with a port that is not the one of the web.
    fn label(&self) -> String {
        if self.address.port() == 443 { self.address.ip().to_string() } else { self.address.to_string() }
    }
}

/// The addresses that the name of the site has.
fn addresses_of(site: &str) -> Result<Vec<At>, Failure> {
    let found = (site, 443).to_socket_addrs().map_err(|error| Failure::new(exit::TRY_LATER, "deploy-dns", format!("{site} has no address: {error}")))?;
    let mut all: Vec<At> = Vec::new();
    for address in found {
        let at = At { address, plain: false };
        if !all.contains(&at) && all.len() < MOST_SERVERS {
            all.push(at);
        }
    }
    if all.is_empty() {
        return Err(Failure::new(exit::TRY_LATER, "deploy-dns", format!("{site} has no address")));
    }
    Ok(all)
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// Whether this computer can send anything to the address at all: many runners of a CI have no IPv6. No packet goes out for the question.
fn has_way(address: &SocketAddr) -> bool {
    let any: IpAddr = if address.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
    UdpSocket::bind((any, 0)).and_then(|socket| socket.connect(address)).is_ok()
}

fn connect(site: &str, at: &At, roots: &Arc<RootCertStore>) -> Result<Box<dyn Stream>, No> {
    let socket = TcpStream::connect_timeout(&at.address, CONNECT)
        .map_err(|error| if has_way(&at.address) { No { why: Why::NotReached, message: format!("nothing answers there: {error}") } } else { No { why: Why::NoWay, message: format!("this computer has no way to it: {error}") } })?;
    shake(site, at, roots, socket).map_err(|message| No { why: Why::NotReached, message })
}

fn shake(site: &str, at: &At, roots: &Arc<RootCertStore>, socket: TcpStream) -> Result<Box<dyn Stream>, String> {
    socket.set_read_timeout(Some(SILENCE)).and_then(|()| socket.set_write_timeout(Some(SILENCE))).map_err(|error| error.to_string())?;
    let _ = socket.set_nodelay(true);
    if at.plain {
        return Ok(Box::new(socket));
    }
    let name = ServerName::try_from(site.to_string()).map_err(|_| format!("{site:?} is not a host name"))?;
    let blocked = Blocked::read_of_this_person()?;
    let config = ClientConfig::builder_with_provider(Arc::new(blocked.guard(azlin_tls::strict_provider())))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| error.to_string())?
        .with_root_certificates(Arc::clone(roots))
        .with_no_client_auth();
    let connection = ClientConnection::new(Arc::new(config), name).map_err(|error| error.to_string())?;
    Ok(Box::new(StreamOwned::new(connection, socket)))
}

/// What comes after a ticket.
#[derive(Clone, Copy)]
enum Load<'a> {
    Nothing,
    File(&'a Path),
    Bytes(&'a [u8]),
}

/// Sends a ticket, and what comes after it, to one server. Gives the status and the body of its answer.
fn post(site: &str, at: &At, roots: &Arc<RootCertStore>, ticket: &str, load: Load<'_>) -> Result<(u16, Vec<u8>), No> {
    let unsent = |why: String| No { why: Why::NotReached, message: why };
    let mut file = match load {
        Load::File(path) => Some(fs::File::open(path).map_err(|error| unsent(error.to_string()))?),
        Load::Nothing | Load::Bytes(_) => None,
    };
    let bytes = match (&file, load) {
        (Some(file), _) => file.metadata().map_err(|error| unsent(error.to_string()))?.len(),
        (None, Load::Bytes(bytes)) => bytes.len() as u64,
        (None, Load::Nothing | Load::File(_)) => 0,
    };
    let mut stream = connect(site, at, roots)?;
    let length = ticket.len() as u64 + 1 + bytes;
    let head = format!("POST {PATH} HTTP/1.1\r\nHost: {site}\r\nUser-Agent: azproxy\r\nContent-Type: application/octet-stream\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{ticket}\n");
    let mut send = || -> io::Result<()> {
        stream.write_all(head.as_bytes())?;
        if let Some(file) = &mut file {
            io::copy(&mut io::BufReader::with_capacity(64 * 1024, file).take(bytes), &mut stream)?;
        }
        if let Load::Bytes(bytes) = load {
            stream.write_all(bytes)?;
        }
        stream.flush()
    };
    // A server that says no stops reading: what it said is read all the same.
    let sent = send();
    let mut answer = Vec::new();
    let read = stream.take(MOST_ANSWER).read_to_end(&mut answer);
    let broken = || {
        let message = match (&sent, &read) {
            (Err(error), _) | (Ok(()), Err(error)) => format!("the connection broke off: {error}"),
            (Ok(()), Ok(_)) => "the server gave no answer".to_string(),
        };
        No { why: Why::BrokeOff, message }
    };
    parse_answer(&answer).ok_or_else(broken)
}

/// The status and the whole body of an answer.
fn parse_answer(bytes: &[u8]) -> Option<(u16, Vec<u8>)> {
    let end = bytes.windows(4).position(|four| four == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&bytes[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next()?.strip_prefix("HTTP/1.1 ")?.get(..3)?.parse().ok()?;
    let length: usize = lines.find_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")).map(|(_, value)| value.trim().to_string()))?.parse().ok()?;
    Some((status, bytes.get(end + 4..(end + 4).checked_add(length)?)?.to_vec()))
}

/// What kept a server from going on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// No connection was made: nothing of the package is there.
    NotReached,
    /// This computer cannot reach the address, whatever the server does: a computer without IPv6.
    NoWay,
    /// The connection ended before the answer: the package may be there.
    BrokeOff,
    Busy,
    /// The server said no, with this code; or this program did not go on with it.
    Refused(String),
}

/// Why a server did not go on, and the words for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct No {
    pub why: Why,
    pub message: String,
}

impl No {
    fn new(code: &str, message: impl Into<String>) -> No {
        No { why: Why::Refused(code.to_string()), message: message.into() }
    }

    #[must_use]
    pub fn code(&self) -> &str {
        match &self.why {
            Why::NotReached | Why::NoWay | Why::BrokeOff => "deploy-connection",
            Why::Busy => "deploy-busy",
            Why::Refused(code) => code,
        }
    }

    /// Whether the server said no. One that is off or busy said nothing, and gets the version from another one.
    const fn is_refusal(&self) -> bool {
        match self.why {
            Why::Refused(_) => true,
            Why::NotReached | Why::NoWay | Why::BrokeOff | Why::Busy => false,
        }
    }

    /// The row of the server.
    fn row(&self) -> Row {
        let reason = |cause: Cause| Reason::new(cause, self.message.clone());
        match &self.why {
            Why::NotReached | Why::NoWay => outcome::Answer::NoAnswer { sent: Sent::No, reason: reason(Cause::Net(Net::Unreachable)) },
            Why::BrokeOff => outcome::Answer::NoAnswer { sent: Sent::Maybe, reason: reason(Cause::Net(Net::LinkLost)) },
            // It took nothing. It gets the version from another server when it has time.
            Why::Busy => outcome::Answer::NoAnswer { sent: Sent::No, reason: reason(Cause::Busy) },
            Why::Refused(code) => outcome::Answer::Refused(reason(Cause::of_code(code))),
        }
    }
}

/// What one server did with the version.
type Row = outcome::Answer<Done>;

fn understood(answer: Result<(u16, Vec<u8>), No>) -> Result<Value, No> {
    let (status, body) = answer?;
    let value: Option<Value> = serde_json::from_slice(&body).ok();
    let text = |name: &str| value.as_ref().and_then(|value| value.get(name)).and_then(Value::as_str).map(|text| azlin_sdt::asks::written(&text.chars().take(2_000).collect::<String>()));
    match (status, &value) {
        (200, Some(value)) => Ok(value.clone()),
        (404, _) => Err(No::new("deploy-unknown", "the server does not take this deploy key: it is stopped, it is for another site, the program of the server is too old for deploy keys, or there were too many tries (wait a quarter of an hour)")),
        (503, None) => Err(No { why: Why::Busy, message: "the server is busy".to_string() }),
        // The words of something before the server, which did not wait for its answer: the package may be there.
        (502 | 504 | 520..=524, None) => Err(No { why: Why::BrokeOff, message: format!("something before the server gave up waiting for it (status {status})") }),
        _ => Err(No { why: text("error").map_or_else(|| Why::Refused("deploy-answer".to_string()), |code| if code == "deploy-busy" { Why::Busy } else { Why::Refused(code) }), message: text("message").unwrap_or_else(|| format!("the server answered with the status {status}")) }),
    }
}

/// Asks again while the server is busy, for a minute.
fn patiently(mut ask: impl FnMut() -> Result<Value, No>) -> Result<Value, No> {
    for _ in 1..BUSY_TRIES {
        match ask() {
            Err(No { why: Why::Busy, .. }) => std::thread::sleep(BUSY_WAIT),
            said => return said,
        }
    }
    ask()
}

/// What the servers of a site said about the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub may: May,
    pub next: u64,
    pub site_id: [u8; 16],
    /// The servers that take the key.
    pub servers: Vec<At>,
    /// The ones that do not, and why.
    pub not: Vec<(At, No)>,
    /// The addresses that this computer has no way to: another address answered, and most often it is one of the same server.
    pub no_way: Vec<At>,
}

/// What more than half of `said` say; `None` when there is no such word. One server that was taken over decides nothing by it, wherever it stands.
fn by_most<T: PartialEq>(said: &[T]) -> Option<&T> {
    said.iter().find(|one| said.iter().filter(|other| other == one).count() * 2 > said.len())
}

/// The code of an answer that is not the one of the other servers.
static ODD: &str = "deploy-odd-answer";

/// What a server says to a look.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Answer {
    /// The server by its fingerprint.
    server: String,
    may: May,
    next: u64,
    site_id: [u8; 16],
}

impl Answer {
    fn read(value: &Value) -> Result<Answer, No> {
        let may = value.get("may").and_then(Value::as_str).and_then(May::from_word);
        let next = value.get("next").and_then(Value::as_u64);
        let server = value.get("server").and_then(Value::as_str).filter(|id| id.len() == FINGERPRINT_DIGITS && id.bytes().all(|b| b.is_ascii_hexdigit()));
        let (Some(server), Some(may), Some(next)) = (server, may, next) else { return Err(No::new("deploy-answer", "the server gave an answer that this program does not know: update azproxy")) };
        let site_id = value.get("site_id").and_then(Value::as_str).and_then(unhex::<16>).ok_or_else(|| No::new("deploy-nothing-let", "the site has no version yet: the owner puts the first one there (azproxy deploy FOLDER)"))?;
        Ok(Answer { server: server.to_string(), may, next, site_id })
    }
}

/// The first address of each server: one server often has an IPv4 and an IPv6 address, has one vote, and takes a ticket once. It says the same at
/// both. When two answers differ, or come from two addresses of the same kind, they count as two servers, whatever id they carry: one that was
/// taken over and says what another one said takes neither its vote nor its upload.
fn by_server(said: Vec<(At, Answer)>) -> Vec<(At, Answer)> {
    let mut servers: Vec<(At, Answer, bool)> = Vec::new();
    for (at, answer) in said {
        // Whether the address of the other kind was found is kept: a third address with the answer is another server.
        let same = servers.iter_mut().find(|(first, other, both)| !*both && *other == answer && first.address.is_ipv4() != at.address.is_ipv4());
        match same {
            Some((_, _, both)) => *both = true,
            None => servers.push((at, answer, false)),
        }
    }
    servers.into_iter().map(|(at, answer, _)| (at, answer)).collect()
}

/// What most of the servers say, and the ones that say something else.
#[derive(Debug, PartialEq)]
struct Agreed {
    may: May,
    next: u64,
    site_id: [u8; 16],
    servers: Vec<At>,
    odd: Vec<(At, No)>,
}

/// One server that was taken over decides nothing, wherever it stands: not which site it is, which would leave all others out; not what the key
/// may, which would make a preview of a version that should go live; and not the number, which would keep the version from the others or use the
/// numbers up. The error says on what there is no majority, and who said what.
fn agree(said: Vec<(At, Answer)>) -> Result<Agreed, String> {
    let list = |said: &[(At, Answer)], word: &dyn Fn(&Answer) -> String| said.iter().map(|(at, answer)| format!("{} says {}", at.address.ip(), word(answer))).collect::<Vec<_>>().join(", ");
    let ids: Vec<[u8; 16]> = said.iter().map(|(_, answer)| answer.site_id).collect();
    let site_id = *by_most(&ids).ok_or_else(|| format!("which site this is: {}", list(&said, &|answer| hex(&answer.site_id))))?;
    let (said, others): (Vec<_>, Vec<_>) = said.into_iter().partition(|(_, answer)| answer.site_id == site_id);
    let mut odd: Vec<(At, No)> = others.into_iter().map(|(at, _)| (at, No::new(ODD, "it has another site under this name than most of the others"))).collect();
    let rights: Vec<May> = said.iter().map(|(_, answer)| answer.may).collect();
    let may = *by_most(&rights).ok_or_else(|| format!("what the key may: {}", list(&said, &|answer| answer.may.word().to_string())))?;
    let (said, others): (Vec<_>, Vec<_>) = said.into_iter().partition(|(_, answer)| answer.may == may);
    odd.extend(others.into_iter().map(|(at, answer)| (at, No::new(ODD, format!("it says that the key may {}, and most of the others say {}", answer.may.word(), may.word())))));
    let words = list(&said, &|answer| answer.next.to_string());
    let (near, far) = by_the_middle(said.into_iter().map(|(at, answer)| (at, answer.next)).collect());
    if near.len() <= far.len() {
        return Err(format!("the number of the next version: {words}"));
    }
    odd.extend(far.into_iter().map(|(at, next)| (at, No::new(ODD, format!("it says that the next version has the number {next}, and most of the others do not")))));
    let next = near.iter().map(|(_, next)| *next).max().unwrap_or(1);
    Ok(Agreed { may, next, site_id, servers: near.into_iter().map(|(at, _)| at).collect(), odd })
}

/// The row of a server that answered to the package. Taken is not live: the server says whether its visitors get the version. A word that this
/// program does not know is no yes.
fn row_of(value: &Value) -> Row {
    let word = |name: &str| value.get(name).and_then(Value::as_str);
    let unread = || Reason::new(Cause::Net(Net::Unreadable), "the server gave an answer that this program does not know: update azproxy");
    let Some(did) = word("did").and_then(Done::of_word) else { return outcome::Answer::NotKnown(unread()) };
    let left = match word("answers").and_then(Shown::of_word) {
        Some(Shown::Now) => return outcome::Answer::Done(did),
        Some(Shown::Prepares) => Left::Open(Reason::new(Cause::Preparing, "it took the version, makes its pages and then goes live with it")),
        Some(Shown::Soon) => Left::Open(Reason::new(Cause::NotYet, "it took the version and still gives the one before")),
        Some(Shown::NoServer) => Left::Undone(Reason::new(Cause::NoServer, "it took the version, and azproxy does not run for the site there")),
        None => Left::Open(unread()),
    };
    outcome::Answer::Partly { did, left: vec![left] }
}

/// What a server did, when it took the package.
fn did(row: &Row) -> Option<Done> {
    match row {
        outcome::Answer::Done(did) | outcome::Answer::Partly { did, .. } => Some(*did),
        outcome::Answer::Refused(_) | outcome::Answer::Failed(_) | outcome::Answer::NoAnswer { .. } | outcome::Answer::NotKnown(_) | outcome::Answer::NotAsked(_) => None,
    }
}

/// The reason of a server that did not take the package.
fn no_of(row: &Row) -> Option<&Reason> {
    match row {
        outcome::Answer::Done(_) | outcome::Answer::Partly { .. } => None,
        outcome::Answer::Refused(reason) | outcome::Answer::Failed(reason) | outcome::Answer::NoAnswer { reason, .. } | outcome::Answer::NotKnown(reason) | outcome::Answer::NotAsked(reason) => Some(reason),
    }
}

/// The reason of a server that said no, or something that this program does not know. One that is off or busy said nothing.
fn refusal_of(row: &Row) -> Option<&Reason> {
    match row {
        outcome::Answer::Refused(reason) | outcome::Answer::Failed(reason) | outcome::Answer::NotKnown(reason) => Some(reason),
        outcome::Answer::Done(_) | outcome::Answer::Partly { .. } | outcome::Answer::NoAnswer { .. } | outcome::Answer::NotAsked(_) => None,
    }
}

/// What became of an upload, by the words of the servers that took it: a server that had the version from another one already says "same".
fn done_by_most(all: &[Done]) -> Option<Done> {
    let all: Vec<Done> = all.iter().map(|done| if *done == Done::Same { Done::Live } else { *done }).collect();
    by_most(&all).copied()
}

/// The servers whose number is near the one in the middle, and the others.
fn by_the_middle(numbers: Vec<(At, u64)>) -> (Vec<(At, u64)>, Vec<(At, u64)>) {
    let mut sorted: Vec<u64> = numbers.iter().map(|(_, next)| *next).collect();
    sorted.sort_unstable();
    let middle = sorted.get(sorted.len() / 2).copied().unwrap_or(1);
    numbers.into_iter().partition(|(_, next)| next.abs_diff(middle) <= NUMBER_ROOM && *next <= MOST_NUMBER)
}

/// Where the PHP of a site with `"runs": "browser"` runs, when a program deploys it.
#[derive(Clone, Debug)]
pub enum Php<'a> {
    /// Nobody said that every visitor may read it.
    OnTheServer,
    /// The owner did, for the list with this code. With another list the deploy stops and shows it.
    InTheBrowser { code: &'a str, runtime: packager::Runtime },
}

impl<'a> Php<'a> {
    fn request(&self, public: &'a [String]) -> PhpRequest<'a> {
        match self {
            Php::OnTheServer => PhpRequest { runtime: packager::Runtime::NobodyToAsk, public, agreed: None },
            Php::InTheBrowser { code, runtime } => PhpRequest { runtime: runtime.clone(), public, agreed: Some(code) },
        }
    }
}

/// What is uploaded, and how.
#[derive(Clone, Debug)]
pub struct Job<'a> {
    pub secret: &'a Secret,
    pub folder: &'a Path,
    /// `None`: the most that the key may.
    pub what: Option<Do>,
    /// How long the link of a preview is good.
    pub minutes: u64,
    pub commit: String,
    pub servers: Vec<At>,
    pub roots: Arc<RootCertStore>,
    pub allow: &'a [String],
    pub secret_ok: &'a [String],
    /// What the owner said to the list of the PHP that every visitor can read (`--public-code`), and where its runtime comes from then.
    pub php: Php<'a>,
    pub limits: &'a Limits,
    pub now: u64,
}

/// What became of it, by the word of most servers.
#[derive(Debug)]
pub struct Outcome {
    pub did: Done,
    pub version: u64,
    /// The link of a preview and its end.
    pub link: Option<(String, u64)>,
    /// A row for each server of the site, by its address.
    pub servers: Answers<Done>,
    pub notes: Vec<String>,
}

/// One upload to the servers that take the key.
struct Round {
    /// `None` when no server took it.
    did: Option<Done>,
    version: u64,
    link: Option<(String, u64)>,
    asked: Vec<(At, Row)>,
    notes: Vec<String>,
}

fn refused(refusal: Refusal) -> Failure {
    Failure::new(exit::REFUSED, refusal.code, refusal.text)
}

fn nonce(rng: &mut dyn Rng) -> Result<[u8; 16], Failure> {
    let mut nonce = [0u8; 16];
    rng.fill(&mut nonce).map_err(|_| Failure::new(exit::FAILED, "entropy", "the random source failed"))?;
    Ok(nonce)
}

impl Job<'_> {
    fn site(&self) -> &str {
        &self.secret.site
    }

    /// Asks every server which number is next.
    ///
    /// # Errors
    ///
    /// When no server takes the key: the words of the first one.
    pub fn look(&self, now: u64, rng: &mut dyn Rng) -> Result<Look, Failure> {
        let mut not = Vec::new();
        let mut said: Vec<(At, Answer)> = Vec::new();
        for at in &self.servers {
            let text = ticket::sign(&Ticket::look(self.site(), now, nonce(rng)?), self.secret, rng).map_err(refused)?;
            let answer = patiently(|| understood(post(self.site(), at, &self.roots, &text, Load::Nothing)));
            match answer.and_then(|value| Answer::read(&value)) {
                Ok(answer) => said.push((at.clone(), answer)),
                Err(no) => not.push((at.clone(), no)),
            }
        }
        if said.is_empty() {
            let words: Vec<String> = not.iter().map(|(at, no)| format!("{}: {}", at.address.ip(), no.message)).collect();
            // The word of a server that answered counts more than one that did not.
            let (status, code) = not.iter().find(|(_, no)| no.is_refusal()).map_or((exit::TRY_LATER, "deploy-connection"), |(_, no)| (exit::REFUSED, no.code()));
            return Err(Failure::new(status, code, format!("deploy: no server of {} goes on. {}", self.site(), words.join("; "))));
        }
        let agreed = agree(by_server(said)).map_err(|words| self.differ(&words))?;
        let (no_way, mut not): (Vec<_>, Vec<_>) = not.into_iter().partition(|(_, no)| no.why == Why::NoWay);
        not.extend(agreed.odd);
        Ok(Look { may: agreed.may, next: agreed.next, site_id: agreed.site_id, servers: agreed.servers, not, no_way: no_way.into_iter().map(|(at, _)| at).collect() })
    }

    fn differ(&self, words: &str) -> Failure {
        Failure::new(exit::REFUSED, ODD, format!("deploy: the servers of {} do not agree on {words}. Look at them first: azproxy site list", self.site()))
    }

    /// Packages the folder and uploads it to every server.
    ///
    /// # Errors
    ///
    /// When no server took it: the words of the first one; and the refusals of the packager.
    pub fn send(&self, home: &crate::home::Home, rng: &mut dyn Rng) -> Result<Outcome, Failure> {
        let started = std::time::Instant::now();
        let clock = || self.now + started.elapsed().as_secs();
        let mut tries = 0;
        loop {
            tries += 1;
            let look = self.look(clock(), rng)?;
            let round = self.send_as(&look, home, clock(), rng)?;
            // Of the servers that were asked to take it: more have to say yes than no, or the next number is tried. One that is off or busy says
            // nothing, and gets the version from another one.
            let took: Vec<String> = round.asked.iter().filter(|(_, row)| did(row).is_some()).map(|(at, _)| at.label()).collect();
            let refused = || round.asked.iter().filter_map(|(_, row)| refusal_of(row));
            // Somebody else took the number meanwhile: the next one.
            let number = refused().any(|no| ["deploy-number-taken", "deploy-behind", "deploy-number"].iter().any(|code| no.why.word() == *code || no.text.contains(code)));
            // One that broke off may have the version: it does not get it a second time under another number.
            let maybe = round.asked.iter().any(|(_, row)| matches!(row, outcome::Answer::NoAnswer { sent: Sent::Maybe, .. }));
            let again = took.len() <= refused().count() && (number || (took.is_empty() && !maybe));
            if tries < TRIES && again && self.look(clock(), rng)?.next > look.next {
                continue;
            }
            // It is on a server: the rows say on which ones, and that the others refused it.
            if let Some(did) = round.did {
                let labels: Vec<String> = look.not.iter().map(|(at, _)| at).chain(round.asked.iter().map(|(at, _)| at)).map(At::label).collect();
                let mut rows = look.not.iter().map(|(_, no)| no.row()).chain(round.asked.iter().map(|(_, row)| row.clone()));
                let servers = Answers::ask(&labels, |_| rows.next().unwrap_or_else(|| outcome::Answer::NotAsked(Reason::new(Cause::NotForIt, "it was not asked"))));
                let no_way = look.no_way.iter().map(|at| format!("{} was not asked: this computer has no way to it", at.label()));
                return Ok(Outcome { did, version: round.version, link: round.link, servers, notes: no_way.chain(round.notes).collect() });
            }
            let not = look.not.iter().map(|(at, no)| format!("{}: {}", at.address.ip(), no.message));
            let words: Vec<String> = not.chain(round.asked.iter().filter_map(|(at, row)| Some(format!("{}: {}", at.address.ip(), no_of(row)?.text)))).collect();
            // The word of a server that said no counts more than one that said nothing.
            let (status, code) = refused().next().map(|no| no.why.word()).or_else(|| look.not.iter().find(|(_, no)| no.is_refusal()).map(|(_, no)| no.code())).map_or((exit::TRY_LATER, "deploy-connection"), |code| (exit::REFUSED, code));
            let who = if maybe { format!("it is not known whether {} took version {}", self.site(), round.version) } else { format!("{} did not take the version", self.site()) };
            return Err(Failure::new(status, code, format!("deploy: {who}. {}", words.join("; "))));
        }
    }

    fn send_as(&self, look: &Look, home: &crate::home::Home, now: u64, rng: &mut dyn Rng) -> Result<Round, Failure> {
        let what = self.what.unwrap_or_else(|| look.may.most());
        if !look.may.allows(what) {
            return Err(Failure::new(exit::REFUSED, "deploy-may-not", format!("deploy: this deploy key may {}, not {}", look.may.word(), what.word())));
        }
        let folder = home.dir().join("uploads");
        perm::make_private_dir(&folder)?;
        let path = folder.join(format!("{}-{}.sdt", self.site(), hex(&nonce(rng)?)));
        let request = FolderRequest { folder: self.folder, out: &path, version: Some(look.next), allow: self.allow, now, valid_days: None, php: self.php.request(self.secret_ok) };
        let keys = self.secret.keys().map_err(refused)?;
        // The number is the one that the servers said, whatever a computer that is thrown away after the job remembers.
        let built = packager::package_with(home, &request, &self.limits.sdt, &keys, &mut FixedLedger { site_id: look.site_id, highest: None }, rng);
        let sent = built.and_then(|built| self.upload(look, what, &path, &built, now, rng));
        let _ = fs::remove_file(&path);
        sent
    }

    fn upload(&self, look: &Look, what: Do, path: &Path, built: &packager::Built, now: u64, rng: &mut dyn Rng) -> Result<Round, Failure> {
        let token = crate::random::hex_token(rng, 16)?;
        let until = now + self.minutes * 60;
        let link = (what == Do::Preview).then(|| Link { token: plan::token_hash(self.site(), &token), until });
        let bytes = fs::metadata(path).map_err(|error| Failure::io(&path.display().to_string(), &error))?.len();
        let ticket = Ticket { site: self.site().to_string(), what, build: built.made.build_id, version: built.made.version, bytes, issued: now, nonce: nonce(rng)?, link: link.clone(), commit: self.commit.clone() };
        let text = ticket::sign(&ticket, self.secret, rng).map_err(refused)?;
        let upload = |at: &At| match patiently(|| understood(post(self.site(), at, &self.roots, &text, Load::File(path)))) {
            Ok(value) => row_of(&value),
            Err(no) => no.row(),
        };
        let asked: Vec<(At, Row)> = look.servers.iter().map(|at| (at.clone(), upload(at))).collect();
        let took: Vec<Done> = asked.iter().filter_map(|(_, row)| did(row)).collect();
        let words = || took.iter().map(|done| done.word()).collect::<Vec<_>>().join(", ");
        // The version is there, so this is no refusal.
        let did = if took.is_empty() { None } else { Some(done_by_most(&took).ok_or_else(|| Failure { exit: exit::FAILED, ..self.differ(&format!("what became of version {}: {}", ticket.version, words())) })?) };
        Ok(Round { did, version: ticket.version, link: link.map(|_| (format!("https://{}/?azp-preview={token}", self.site()), until)), asked, notes: built.notes.iter().cloned().chain(built.made.warnings.iter().map(|warning| format!("warning: {warning}"))).collect() })
    }
}

impl Job<'_> {
    /// Sends the order for the setup to the servers that took the version, and waits until it is over.
    fn set_up(&self, order: &firstrun_order::Prepared, version: u64, took: &[&At], rng: &mut dyn Rng) -> Result<End, Failure> {
        let started = std::time::Instant::now();
        let clock = || self.now + started.elapsed().as_secs();
        let body = order.wish.to_json();
        let ticket = Ticket { site: self.site().to_string(), what: Do::Setup, build: azul_crypto::hash::blake3_256(body.as_bytes()), version, bytes: body.len() as u64, issued: clock(), nonce: order.id, link: None, commit: self.commit.clone() };
        let text = ticket::sign(&ticket, self.secret, rng).map_err(refused)?;
        let mut heard = 0;
        let mut why = String::new();
        for at in took {
            match patiently(|| understood(post(self.site(), at, &self.roots, &text, Load::Bytes(body.as_bytes())))) {
                Ok(_) => heard += 1,
                // It may have the order: what it says about it is waited for.
                Err(no) if no.why == Why::BrokeOff => heard += 1,
                Err(no) => why = no.message,
            }
        }
        if heard == 0 {
            return Ok(End::new(Stage::NoAnswer(Silence::NotSent), why));
        }
        let id = hex(&order.id);
        loop {
            let mut told = Vec::new();
            for at in took {
                let look = ticket::sign(&Ticket::look(self.site(), clock(), nonce(rng)?), self.secret, rng).map_err(refused)?;
                let Ok(said) = understood(post(self.site(), at, &self.roots, &look, Load::Nothing)) else { continue };
                if let Some(outcome) = said.get("setup").and_then(firstrun::Outcome::from_json).filter(|outcome| outcome.id == id) {
                    // The words are the server's: nothing in them steers the terminal of the job.
                    let outcome = firstrun::Outcome { said: azlin_sdt::asks::written(&outcome.said), ..outcome };
                    told.push((outcome, said.get("app").and_then(Value::as_str) == Some("ready")));
                }
            }
            let waited = started.elapsed().as_secs();
            if let Some(end) = firstrun_order::end_of_told(&told, waited) {
                return Ok(end);
            }
            if waited >= order.seconds {
                let told: Vec<firstrun::Outcome> = told.into_iter().map(|(outcome, _)| outcome).collect();
                return Ok(firstrun_order::end_in_time(&told));
            }
            std::thread::sleep(SETUP_WAIT);
        }
    }
}

impl Job<'_> {
    /// Asks the servers that took `version`, whose app has a setup step, whether the app answers or waits for its setup.
    fn stand(&self, version: u64, took: &[&At], rng: &mut dyn Rng) -> Result<AppStand, Failure> {
        let started = std::time::Instant::now();
        let mut trouble = None;
        let mut ask = || {
            let mut rows = Vec::new();
            for at in took {
                let look = nonce(rng).and_then(|nonce| ticket::sign(&Ticket::look(self.site(), self.now + started.elapsed().as_secs(), nonce), self.secret, rng).map_err(refused));
                match look {
                    Ok(look) => rows.extend(understood(post(self.site(), at, &self.roots, &look, Load::Nothing)).ok().and_then(|said| app_row(&said))),
                    Err(failure) => trouble = Some(failure),
                }
            }
            rows
        };
        let stand = firstrun_order::stand(&mut ask, Some(version), &mut firstrun_order::pause_from(started));
        trouble.map_or(Ok(stand), Err)
    }
}

/// What a server says about the live app of the site. One of an earlier version names no number of it: it says nothing then.
fn app_row(said: &Value) -> Option<AppRow> {
    let word = Word::from_text(said.get("app")?.as_str()?)?;
    let order = said.get("setup").filter(|order| !order.is_null()).map(|order| firstrun::Outcome::from_json(order).map_or(Stage::NotKnown, |outcome| outcome.state));
    Some(AppRow { version: said.get("app_version")?.as_u64()?, word, order })
}

/// The commit of a job: `--commit`, else what the CI says.
fn commit_of(parsed: &Parsed, env: &Env) -> Result<String, Failure> {
    if let Some(commit) = parsed.value("commit") {
        return if ticket::valid_commit(commit) { Ok(commit.to_string()) } else { Err(Failure::usage(format!("deploy: --commit is at most {} letters, digits, dots, dashes and slashes", ticket::MAX_COMMIT))) };
    }
    Ok(COMMIT_VARS.iter().filter_map(|name| env.vars.get(name)).find(|commit| !commit.is_empty() && ticket::valid_commit(commit)).unwrap_or_default())
}

/// The flags of `deploy` that are for the owner's computer and not for a deploy key.
static NOT_WITH_KEY: [&str; 9] = ["setup-later", "network", "proxy", "root", "percent", "version", "valid-days", "acme", "php-runtime"];

/// Runs `azproxy deploy FOLDER` with a deploy key. With `--json` a failure is on the output too, with its code: a program tells a key that has
/// ended (`deploy-ended`) from one of another site (`deploy-other-site`) by it.
///
/// # Errors
///
/// A usage failure for flags that do not go with a key, `deploy-other-site`, and the failures of [`Job::send`].
pub fn run(secret: &Secret, parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let done = deploy(secret, parsed, env, out, err);
    if let (Err(failure), true) = (&done, parsed.has("json")) {
        // One line, here and at the end of the deploy: a job reads the last line of its log.
        say(out, &format!("{}\n", json!({"site": secret.site, "error": failure.code, "message": failure.message})))?;
    }
    done
}

fn deploy(secret: &Secret, parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if let Some(flag) = NOT_WITH_KEY.iter().find(|flag| parsed.has(flag)) {
        return Err(Failure::usage(format!("deploy: --{flag} is for the computer of the owner and does not go with a deploy key")));
    }
    let folder = parsed.positionals.first().ok_or_else(|| Failure::usage("deploy: a deploy key needs the FOLDER to deploy"))?;
    let folder = Path::new(folder);
    if !folder.is_dir() {
        return Err(Failure::usage(format!("deploy: {} is no folder: a deploy key signs what it uploads, so it packages the folder itself", folder.display())));
    }
    if let Some(site) = parsed.value("site").filter(|site| *site != secret.site) {
        return Err(Failure::new(exit::REFUSED, "deploy-other-site", format!("deploy: this deploy key is for {}, not for {site}", secret.site)));
    }
    let what = match (parsed.has("preview"), parsed.has("ask")) {
        (true, true) => return Err(Failure::usage("deploy: give --preview or --ask, not both")),
        (true, false) => Some(Do::Preview),
        (false, true) => Some(Do::Ask),
        (false, false) => None,
    };
    let (least, most) = (MIN_GRANT_SECONDS / 60, MAX_GRANT_SECONDS / 60);
    let minutes = match parsed.value("minutes") {
        Some(text) => text.parse::<u64>().ok().filter(|minutes| (least..=most).contains(minutes)).ok_or_else(|| Failure::usage(format!("deploy: --minutes is a whole number from {least} to {most} (7 days)")))?,
        None => most,
    };
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let words = |flag: &str| parsed.values(flag).iter().map(|word| (*word).to_string()).collect::<Vec<_>>();
    if parsed.has("allow-found") {
        return Err(Failure::usage("deploy: a job with a deploy key names no secrets by itself: run azproxy package FOLDER FILE.sdt --allow-found once on your computer, and put the azproxy.json into the repository"));
    }
    let (allow, secret_ok) = (words("allow"), words("secret-ok"));
    let commit = commit_of(parsed, env)?;
    let servers = match parsed.values("at").as_slice() {
        [] => addresses_of(&secret.site)?,
        given => {
            let mut all: Vec<At> = Vec::new();
            for at in given.iter().map(|text| At::parse(text)) {
                let at = at?;
                if !all.contains(&at) {
                    all.push(at);
                }
            }
            all
        }
    };
    let wanted = Wanted::of(parsed, "deploy", Some(&secret.site))?;
    let mut rng = azul_crypto::rng::OsRng;
    project::ready(folder, &wanted, &limits.sdt, &mut rng, err)?;
    let step = azlin_sdt::sitefile::read(folder, env!("CARGO_PKG_VERSION"), &limits.sdt).map_err(|error| packager::failure(&error))?.meta.run.and_then(|run| run.setup);
    let setup = match parsed.value("setup") {
        Some(_) if what.is_some() => return Err(Failure::usage("deploy: --setup goes with a version that is live at once, not with --preview or --ask")),
        Some(file) => {
            let step = step.as_ref().ok_or_else(|| Failure::usage(format!("deploy: {} has no setup step (run.setup in azproxy.json), so --setup has nothing to do", folder.display())))?;
            if parsed.has("generate-password") && !parsed.has("password-file") && parsed.has("json") {
                return Err(Failure::usage("deploy: with --json the password of --generate-password goes to a file: --password-file PATH"));
            }
            Some(firstrun_order::setup(parsed, env, file, Some(step), err)?)
        }
        None => match firstrun_order::FLAGS.iter().find(|flag| parsed.has(flag)) {
            Some(flag) => return Err(Failure::usage(format!("deploy: --{flag} goes with --setup FILE"))),
            None => None,
        },
    };
    let home = home_of(env)?;
    let php = parsed.value("public-code").map_or(Php::OnTheServer, |code| Php::InTheBrowser { code, runtime: packager::Runtime::of(None, &home, env) });
    let job = Job { secret, folder, what, minutes, commit, servers, roots: Arc::new(crate::certlook::browser_roots()), allow: &allow, secret_ok: &secret_ok, php, limits: &limits, now: env.now };
    let sent = job.send(&home, &mut rng)?;
    for note in &sent.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    outcome::say_troubles(&sent.servers, err);
    // The servers that have the version: the setup is for them.
    let has_it = |at: &At| sent.servers.rows().iter().any(|(label, row)| *label == at.label() && did(row).is_some());
    let took: Vec<&At> = job.servers.iter().filter(|at| has_it(at)).collect();
    let is_live = match sent.did {
        Done::Live | Done::Same => true,
        Done::Preview | Done::Waits => false,
    };
    // A version whose app has a setup step is live for visitors when the app answers, and not before.
    let stand = if setup.is_none() && step.is_some() && is_live { Some(job.stand(sent.version, &took, &mut azul_crypto::rng::OsRng)?) } else { None };
    let mut end = None;
    if let Some(order) = &setup {
        if !is_live {
            return Err(Failure::new(exit::REFUSED, "deploy-setup", format!("deploy: version {} of {} is not live, so its setup was not ordered", sent.version, secret.site)));
        }
        order.keep()?;
        end = Some(job.set_up(order, sent.version, &took, &mut azul_crypto::rng::OsRng)?);
    }
    let mut closed = stand.map_or(exit::OK, AppStand::exit);
    if let Some(sentence) = stand.and_then(|stand| stand.sentence(&secret.site, sent.version)) {
        let to: &mut dyn Write = if parsed.has("json") { err } else { out };
        to.write_all(sentence.as_bytes()).map_err(|error| Failure::io("the output", &error))?;
    }
    if let (Some(order), Some(end)) = (&setup, &end) {
        let mut text = Vec::new();
        closed = order.report(&secret.site, end, false, &mut text)?;
        // With --json the output is one object, and the words of the setup go beside it.
        let to: &mut dyn Write = if parsed.has("json") { err } else { out };
        to.write_all(&text).map_err(|error| Failure::io("the output", &error))?;
    }
    // A site that is closed is not live, whatever its servers took; one that is open does not hide a server that did not take it.
    let status = if closed == exit::OK { sent.servers.end().code() } else { closed };
    if parsed.has("json") {
        let mut shown = outcome::to_value_with(&sent.servers, |did| json!(did.word()));
        let of_setup = end.as_ref().map(|end| end.stage).or_else(|| stand.map(AppStand::stage)).map(Stage::word);
        for (field, value) in [("site", json!(secret.site)), ("did", json!(sent.did.word())), ("version", json!(sent.version)), ("link", json!(sent.link.as_ref().map(|(link, _)| link))), ("until", json!(sent.link.as_ref().map(|(_, until)| until))), ("setup", json!(of_setup))] {
            shown[field] = value;
        }
        say(out, &format!("{shown}\n"))?;
        return Ok(status);
    }
    if closed != exit::OK {
        return Ok(closed);
    }
    let version = sent.version;
    let what = match sent.did {
        Done::Preview => format!("version {version} of {} is a preview", secret.site),
        Done::Waits => format!("version {version} of {} waits until a person lets it live", secret.site),
        Done::Live | Done::Same => format!("version {version} of {} is live", secret.site),
    };
    say(out, &format!("{}\n", outcome::sentence(&sent.servers, &what, "one that was off or busy gets the version from another server of the site")))?;
    if let Some((link, until)) = &sent.link {
        say(out, &format!("{link}\nuntil {}\n", crate::http::http_date(*until)))?;
    }
    Ok(status)
}

#[cfg(all(test, unix))]
#[path = "send_test.rs"]
mod tests;
