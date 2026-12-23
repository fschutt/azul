//! `azproxy deploy FOLDER --site HOST --key-env NAME`: the computer that has a deploy key, a CI job for one. It needs no account on a server and no
//! key of the owner: it asks the servers of the site which number is next, packages the folder, signs the package with the deploy key and
//! uploads it over HTTPS to every address that the name of the site has.
//!
//! The certificate of the server is checked by the roots that browsers trust, and by the name of the site, whatever address is asked. Plain HTTP
//! is for a proxy on this computer only.

use std::{
    fs,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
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
use azlin_tls::trust::Blocked;
use azul_crypto::Rng;
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{json, Value};

use super::{
    door::PATH,
    list::May,
    take::NUMBER_ROOM,
    ticket::{self, Do, Link, Ticket},
    Secret,
};
use crate::{
    args::Parsed,
    cli::{home_of, say, Env},
    limits::Limits,
    package::project::{self, Wanted},
    packager::{self, FolderRequest, PhpRequest},
    plan::{self, MAX_GRANT_SECONDS, MIN_GRANT_SECONDS},
    records::Refusal,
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

fn connect(site: &str, at: &At, roots: &Arc<RootCertStore>) -> Result<Box<dyn Stream>, String> {
    let socket = TcpStream::connect_timeout(&at.address, CONNECT).map_err(|error| format!("nothing answers there: {error}"))?;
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

/// Sends a ticket, and the package after it, to one server. Gives the status and the body of its answer.
fn post(site: &str, at: &At, roots: &Arc<RootCertStore>, ticket: &str, package: Option<&Path>) -> Result<(u16, Vec<u8>), String> {
    let mut file = match package {
        Some(path) => Some(fs::File::open(path).map_err(|error| error.to_string())?),
        None => None,
    };
    let bytes = match &file {
        Some(file) => file.metadata().map_err(|error| error.to_string())?.len(),
        None => 0,
    };
    let mut stream = connect(site, at, roots)?;
    let length = ticket.len() as u64 + 1 + bytes;
    let head = format!("POST {PATH} HTTP/1.1\r\nHost: {site}\r\nUser-Agent: azproxy\r\nContent-Type: application/octet-stream\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{ticket}\n");
    let mut send = || -> io::Result<()> {
        stream.write_all(head.as_bytes())?;
        if let Some(file) = &mut file {
            io::copy(&mut io::BufReader::with_capacity(64 * 1024, file).take(bytes), &mut stream)?;
        }
        stream.flush()
    };
    // A server that says no stops reading: what it said is read all the same.
    let sent = send();
    let mut answer = Vec::new();
    let read = stream.take(MOST_ANSWER).read_to_end(&mut answer);
    let broken = || match (&sent, &read) {
        (Err(error), _) | (Ok(()), Err(error)) => format!("the connection broke off: {error}"),
        _ => "the server gave no answer".to_string(),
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

/// Why a server did not go on: the code and the words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct No {
    pub code: String,
    pub message: String,
}

impl No {
    fn new(code: &str, message: impl Into<String>) -> No {
        No { code: code.to_string(), message: message.into() }
    }
}

fn understood(answer: Result<(u16, Vec<u8>), String>) -> Result<Value, No> {
    let (status, body) = answer.map_err(|why| No::new("deploy-connection", why))?;
    let value: Option<Value> = serde_json::from_slice(&body).ok();
    let text = |name: &str| value.as_ref().and_then(|value| value.get(name)).and_then(Value::as_str).map(|text| azlin_sdt::asks::written(&text.chars().take(2_000).collect::<String>()));
    match (status, &value) {
        (200, Some(value)) => Ok(value.clone()),
        (404, _) => Err(No::new("deploy-unknown", "the server does not take this deploy key: it is stopped, it is for another site, the program of the server is too old for deploy keys, or there were too many tries (wait a quarter of an hour)")),
        (503, None) => Err(No::new("deploy-busy", "the server is busy")),
        _ => Err(No { code: text("error").unwrap_or_else(|| "deploy-answer".to_string()), message: text("message").unwrap_or_else(|| format!("the server answered with the status {status}")) }),
    }
}

/// Asks again while the server is busy, for a minute.
fn patiently(mut ask: impl FnMut() -> Result<Value, No>) -> Result<Value, No> {
    for _ in 1..BUSY_TRIES {
        match ask() {
            Err(no) if no.code == "deploy-busy" => std::thread::sleep(BUSY_WAIT),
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
    may: May,
    next: u64,
    site_id: [u8; 16],
}

impl Answer {
    fn read(value: &Value) -> Result<Answer, No> {
        let may = value.get("may").and_then(Value::as_str).and_then(May::from_word);
        let next = value.get("next").and_then(Value::as_u64);
        let (Some(may), Some(next)) = (may, next) else { return Err(No::new("deploy-answer", "the server gave an answer that this program does not know: update azproxy")) };
        let site_id = value.get("site_id").and_then(Value::as_str).and_then(unhex::<16>).ok_or_else(|| No::new("deploy-nothing-let", "the site has no version yet: the owner puts the first one there (azproxy deploy FOLDER)"))?;
        Ok(Answer { may, next, site_id })
    }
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

/// The word of a server that took the version. Only the ones that this program knows: another one would be shown as it is.
fn did_of(value: &Value) -> Result<String, No> {
    let word = value.get("did").and_then(Value::as_str).unwrap_or("live");
    if DID.contains(&word) { Ok(word.to_string()) } else { Err(No::new("deploy-answer", "the server gave an answer that this program does not know: update azproxy")) }
}

/// The words of [`super::take::Done`].
static DID: [&str; 4] = ["live", "preview", "waits", "same"];

/// What became of an upload, by the words of the servers that took it: a server that had the version from another one already says "same".
fn done_by_most(words: &[&str]) -> Option<String> {
    let words: Vec<&str> = words.iter().map(|word| if *word == "same" { "live" } else { *word }).collect();
    by_most(&words).map(|word| (*word).to_string())
}

/// The servers whose number is near the one in the middle, and the others.
fn by_the_middle(numbers: Vec<(At, u64)>) -> (Vec<(At, u64)>, Vec<(At, u64)>) {
    let mut sorted: Vec<u64> = numbers.iter().map(|(_, next)| *next).collect();
    sorted.sort_unstable();
    let middle = sorted.get(sorted.len() / 2).copied().unwrap_or(1);
    numbers.into_iter().partition(|(_, next)| next.abs_diff(middle) <= NUMBER_ROOM && *next <= MOST_NUMBER)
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
    pub limits: &'a Limits,
    pub now: u64,
}

/// What became of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub did: String,
    pub version: u64,
    /// The link of a preview and its end.
    pub link: Option<(String, u64)>,
    pub servers: Vec<(SocketAddr, Result<String, No>)>,
    pub notes: Vec<String>,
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
            let answer = patiently(|| understood(post(self.site(), at, &self.roots, &text, None)));
            match answer.and_then(|value| Answer::read(&value)) {
                Ok(answer) => said.push((at.clone(), answer)),
                Err(no) => not.push((at.clone(), no)),
            }
        }
        if said.is_empty() {
            let words: Vec<String> = not.iter().map(|(at, no)| format!("{}: {}", at.address.ip(), no.message)).collect();
            // The word of a server that answered counts more than one that did not.
            let code = not.iter().map(|(_, no)| no.code.as_str()).find(|code| !matches!(*code, "deploy-connection" | "deploy-busy")).unwrap_or("deploy-connection");
            return Err(Failure::new(if code == "deploy-connection" { exit::TRY_LATER } else { exit::REFUSED }, code, format!("deploy: no server of {} goes on. {}", self.site(), words.join("; "))));
        }
        let agreed = agree(said).map_err(|words| self.differ(&words))?;
        not.extend(agreed.odd);
        Ok(Look { may: agreed.may, next: agreed.next, site_id: agreed.site_id, servers: agreed.servers, not })
    }

    fn differ(&self, words: &str) -> Failure {
        Failure::new(exit::REFUSED, ODD, format!("deploy: the servers of {} do not agree on {words}. Look at them first: azproxy site list", self.site()))
    }

    /// Packages the folder and uploads it to every server.
    ///
    /// # Errors
    ///
    /// When no server took it: the words of the first one; and the refusals of the packager.
    pub fn send(&self, home: &crate::home::Home, rng: &mut dyn Rng) -> Result<Sent, Failure> {
        let started = std::time::Instant::now();
        let clock = || self.now + started.elapsed().as_secs();
        let mut tries = 0;
        loop {
            tries += 1;
            let look = self.look(clock(), rng)?;
            let sent = self.send_as(&look, home, clock(), rng)?;
            // Of the servers that were asked to take it: more have to say yes than no. One that is off or busy says nothing, and gets the version
            // from another one.
            let asked = || sent.servers.iter().filter(|(address, _)| look.servers.iter().any(|at| at.address == *address));
            let took: Vec<String> = asked().filter(|(_, said)| said.is_ok()).map(|(address, _)| address.ip().to_string()).collect();
            let refused = asked().filter_map(|(_, said)| said.as_ref().err()).filter(|no| !matches!(no.code.as_str(), "deploy-connection" | "deploy-busy")).count();
            if took.len() > refused {
                return Ok(sent);
            }
            // Somebody else took the number meanwhile: the next one.
            let number = asked().filter_map(|(_, said)| said.as_ref().err()).any(|no| ["deploy-number-taken", "deploy-behind", "deploy-number"].iter().any(|code| no.code == *code || no.message.contains(code)));
            if tries < TRIES && (took.is_empty() || number) && self.look(clock(), rng)?.next > look.next {
                continue;
            }
            let words: Vec<String> = sent.servers.iter().filter_map(|(address, said)| said.as_ref().err().map(|no| format!("{}: {}", address.ip(), no.message))).collect();
            let code = sent.servers.iter().filter_map(|(_, said)| said.as_ref().err()).map(|no| no.code.as_str()).find(|code| *code != "deploy-connection").unwrap_or("deploy-connection");
            let who = if took.is_empty() { format!("{} did not take the version", self.site()) } else { format!("only {} took the version of {}, and as many of its servers or more refused it", took.join(", "), self.site()) };
            return Err(Failure::new(if matches!(code, "deploy-connection" | "deploy-busy") { exit::TRY_LATER } else { exit::REFUSED }, code, format!("deploy: {who}. {}", words.join("; "))));
        }
    }

    fn send_as(&self, look: &Look, home: &crate::home::Home, now: u64, rng: &mut dyn Rng) -> Result<Sent, Failure> {
        let what = self.what.unwrap_or_else(|| look.may.most());
        if !look.may.allows(what) {
            return Err(Failure::new(exit::REFUSED, "deploy-may-not", format!("deploy: this deploy key may {}, not {}", look.may.word(), what.word())));
        }
        let folder = home.dir().join("uploads");
        perm::make_private_dir(&folder)?;
        let path = folder.join(format!("{}-{}.sdt", self.site(), hex(&nonce(rng)?)));
        let request = FolderRequest { folder: self.folder, out: &path, version: Some(look.next), allow: self.allow, now, valid_days: None, php: PhpRequest { runtime: None, public: self.secret_ok, agreed: None } };
        let keys = self.secret.keys().map_err(refused)?;
        // The number is the one that the servers said, whatever a computer that is thrown away after the job remembers.
        let built = packager::package_with(home, &request, &self.limits.sdt, &keys, &mut FixedLedger { site_id: look.site_id, highest: None }, rng);
        let sent = built.and_then(|built| self.upload(look, what, &path, &built, now, rng));
        let _ = fs::remove_file(&path);
        sent
    }

    fn upload(&self, look: &Look, what: Do, path: &Path, built: &packager::Built, now: u64, rng: &mut dyn Rng) -> Result<Sent, Failure> {
        let token = crate::random::hex_token(rng, 16)?;
        let until = now + self.minutes * 60;
        let link = (what == Do::Preview).then(|| Link { token: plan::token_hash(self.site(), &token), until });
        let bytes = fs::metadata(path).map_err(|error| Failure::io(&path.display().to_string(), &error))?.len();
        let ticket = Ticket { site: self.site().to_string(), what, build: built.made.build_id, version: built.made.version, bytes, issued: now, nonce: nonce(rng)?, link: link.clone(), commit: self.commit.clone() };
        let text = ticket::sign(&ticket, self.secret, rng).map_err(refused)?;
        let mut servers: Vec<(SocketAddr, Result<String, No>)> = look.not.iter().map(|(at, no)| (at.address, Err(no.clone()))).collect();
        for at in &look.servers {
            let said = patiently(|| understood(post(self.site(), at, &self.roots, &text, Some(path)))).and_then(|value| did_of(&value));
            servers.push((at.address, said));
        }
        let words: Vec<&str> = servers.iter().filter_map(|(_, said)| said.as_deref().ok()).collect();
        let did = if words.is_empty() { String::new() } else { done_by_most(&words).ok_or_else(|| self.differ(&format!("what became of version {}: {}", ticket.version, words.join(", "))))? };
        Ok(Sent { did, version: ticket.version, link: link.map(|_| (format!("https://{}/?azp-preview={token}", self.site()), until)), servers, notes: built.notes.clone() })
    }
}

/// The commit of a job: `--commit`, else what the CI says.
fn commit_of(parsed: &Parsed, env: &Env) -> Result<String, Failure> {
    if let Some(commit) = parsed.value("commit") {
        return if ticket::valid_commit(commit) { Ok(commit.to_string()) } else { Err(Failure::usage(format!("deploy: --commit is at most {} letters, digits, dots, dashes and slashes", ticket::MAX_COMMIT))) };
    }
    Ok(COMMIT_VARS.iter().filter_map(|name| env.vars.get(name)).find(|commit| !commit.is_empty() && ticket::valid_commit(commit)).unwrap_or_default())
}

/// The flags of `deploy` that are for the owner's computer and not for a deploy key.
static NOT_WITH_KEY: [&str; 9] = ["network", "proxy", "root", "percent", "version", "valid-days", "acme", "php-runtime", "public-code"];

/// Runs `azproxy deploy FOLDER` with a deploy key. With `--json` a failure is on the output too, with its code: a program tells a key that has
/// ended (`deploy-ended`) from one of another site (`deploy-other-site`) by it.
///
/// # Errors
///
/// A usage failure for flags that do not go with a key, `deploy-other-site`, and the failures of [`Job::send`].
pub fn run(secret: &Secret, parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let done = deploy(secret, parsed, env, out, err);
    if let (Err(failure), true) = (&done, parsed.has("json")) {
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
        given => given.iter().map(|text| At::parse(text)).collect::<Result<_, _>>()?,
    };
    let wanted = Wanted::of(parsed, "deploy", Some(&secret.site))?;
    let mut rng = azul_crypto::rng::OsRng;
    project::ready(folder, &wanted, &limits.sdt, &mut rng, err)?;
    let job = Job { secret, folder, what, minutes, commit, servers, roots: Arc::new(crate::certlook::browser_roots()), allow: &allow, secret_ok: &secret_ok, limits: &limits, now: env.now };
    let sent = job.send(&home_of(env)?, &mut rng)?;
    for note in &sent.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    for (address, said) in &sent.servers {
        if let Err(no) = said {
            let _ = writeln!(err, "azproxy: {} did not take it: {}. It gets the version from another server of the site", address.ip(), no.message);
        }
    }
    if parsed.has("json") {
        let servers: Vec<Value> = sent.servers.iter().map(|(address, said)| match said {
            Ok(did) => json!({"address": address.to_string(), "did": did}),
            Err(no) => json!({"address": address.to_string(), "error": no.code, "message": no.message}),
        }).collect();
        say(out, &format!("{}\n", json!({"site": secret.site, "did": sent.did, "version": sent.version, "link": sent.link.as_ref().map(|(link, _)| link), "until": sent.link.as_ref().map(|(_, until)| until), "servers": servers})))?;
        return Ok(exit::OK);
    }
    let took = sent.servers.iter().filter(|(_, said)| said.is_ok()).count();
    let on = format!("{took} server{}", if took == 1 { "" } else { "s" });
    let version = sent.version;
    let line = match sent.did.as_str() {
        "preview" => format!("version {version} of {} is a preview, on {on}\n", secret.site),
        "waits" => format!("version {version} of {} waits until a person lets it live, on {on}\n", secret.site),
        _ => format!("version {version} of {} is live, on {on}\n", secret.site),
    };
    say(out, &line)?;
    if let Some((link, until)) = &sent.link {
        say(out, &format!("{link}\nuntil {}\n", crate::http::http_date(*until)))?;
    }
    Ok(exit::OK)
}

#[cfg(all(test, unix))]
#[path = "send_test.rs"]
mod tests;
