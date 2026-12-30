//! The way in of the deploy keys: `POST /.well-known/azproxy-deploy` on every site of the proxy. The body is the ticket ([`super::ticket`]), an
//! empty line, and the bytes of the package.
//!
//! **Before the signature of a listed key is checked** every request gets the same answer: 404, as for a page that is not there, on a site with
//! keys and on one without, for a ticket that is wrong and for an address that tried too often. Nothing is written then, and at most
//! [`super::ticket::MAX_BYTES`] and a line are read, in the time that a request head has. A signature is only checked when the list of the site
//! names the key, whose id nobody can guess, and at most so often for one address ([`UPLOAD`]) in a quarter of an hour. At most [`MOST_UNPROVEN`] tickets are read at the same moment, two of
//! one address, so that nobody who sends slowly takes the places of the visitors; one more gets a 503, on every site too. And the 404 for a
//! ticket that was read goes out [`QUIET`] after it came, whatever was looked up for it: the time says no more than the words.
//!
//! **After it** the answers are JSON and say what is wrong: whoever holds the key may know. The size, the share of the day, the number and the
//! ticket itself are checked before the first byte of the package is written; one upload of a key runs at a time, [`MOST_OF_SITE`] of a site
//! and [`MOST_AT_ONCE`] of the proxy, so a key that was stolen does not keep the others waiting. The bytes go to a file in `incoming/` and are
//! checked there as every package is.
//!
//! **After a start** the door opens when another server has said for every site what it knows of its keys ([`Uploads::heard`]): a key that the owner
//! stopped while this server was off is over before anybody can use it here. Until then everybody hears the 503. When no other server of a site
//! can be reached for [`LONGEST_SILENCE`] seconds, the door opens with the lists that are here, and the log says so.
//!
//! A ticket names its site and no server: a job sends the same one to every server of the site, and the servers hand it to each other.

use std::{
    collections::BTreeSet,
    fs,
    io::{Cursor, Write},
    net::IpAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, OnceLock, PoisonError,
    },
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::text::hex;
use azrun::http as raw;
use serde_json::{json, Value};

use super::{
    list,
    take::{self, Done, Shown, Use, NUMBER_ROOM},
    ticket::{self, Do, Signed, FRESH_SECONDS},
    PATH,
};
use crate::{
    firstrun::{self, Outcome},
    http::{self, Response},
    limits::Limits,
    server::{response_seconds, Mode as Listener, Wire},
    service_state::{Services, Word},
    serving,
    site::Live,
    sites::Sites,
    store::Store,
    visitor::throttle::{Action, Throttle},
};

/// The signatures of listed keys that did not hold, of one address: at one site, and at all. Good ones are not counted, so whoever deploys often
/// is not held up; behind a balancer that hides the visitors all of them are one address.
pub static UPLOAD: Action = Action { word: "deploy", pair: 100, address: 200, account: u32::MAX };
/// The uploads that run at the same moment: of the whole proxy, and of one site.
pub const MOST_AT_ONCE: usize = 4;
pub const MOST_OF_SITE: usize = 3;
/// The tickets that are read at the same moment before anybody has proven anything: of all addresses, and of one.
pub const MOST_UNPROVEN: usize = 64;
const MOST_OF_ADDRESS: usize = 4;
/// The most bytes of a package. A visitor of the internet sends it, before its publisher is known.
const MOST_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// The seconds that a ticket has to come: it is a few kilobytes in one piece. A place that somebody holds with nothing is free again soon.
const TICKET_SECONDS: u64 = 4;
/// When a stranger hears that there is nothing, counted from the end of his ticket: longer than the look at the list and the check of a
/// signature take.
pub const QUIET: Duration = Duration::from_millis(25);
/// The longest an upload may take, whatever its size.
const LONGEST: Duration = Duration::from_secs(3_600);
/// How long an answer waits for the pages that the server makes before it goes live with a version. The other side is patient for longer.
const MAKES_PAGES: Duration = Duration::from_secs(crate::shows::MOST_WAIT.as_secs() + 20);
/// The seconds that the door stays shut after a start when no other server answers.
pub const LONGEST_SILENCE: u64 = 600;
/// The most lines for the log that wait.
const MOST_NOTES: usize = 64;

/// What the way in needs to know of the proxy, and what runs.
#[derive(Debug, Default)]
pub struct Uploads {
    proxy: OnceLock<Store>,
    throttle: Mutex<Throttle>,
    /// The sites and the keys that take one now.
    running: Mutex<BTreeSet<(String, [u8; 32])>>,
    /// The addresses whose tickets are read now.
    unproven: Mutex<Vec<Option<IpAddr>>>,
    notes: Mutex<Vec<String>>,
    /// Whether the door is shut since the start.
    deaf: AtomicBool,
    /// Why: the sites whose other servers have not said anything since the start.
    unheard: Mutex<BTreeSet<String>>,
    /// When it was shut.
    shut_at: Mutex<Option<Instant>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place of an upload; it is free again when this is dropped.
struct Running<'a> {
    uploads: &'a Uploads,
    of: (String, [u8; 32]),
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        locked(&self.uploads.running).remove(&self.of);
    }
}

/// The place of a ticket that is read.
struct Reading<'a> {
    uploads: &'a Uploads,
    address: Option<IpAddr>,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        let mut unproven = locked(&self.uploads.unproven);
        if let Some(at) = unproven.iter().position(|address| *address == self.address) {
            unproven.swap_remove(at);
        }
    }
}

impl Uploads {
    /// Says which proxy it is; the first call counts. Before it no upload is taken.
    pub fn open(&self, proxy: Store) {
        let _ = self.proxy.set(proxy);
    }

    /// Keeps the door shut until [`Uploads::heard`] has named every site whose keys other servers have as well: for a proxy that starts.
    pub fn wait_for_the_others(&self, now: u64) {
        let Some(proxy) = self.proxy.get() else { return };
        let own = crate::control::proxy_fingerprint(proxy).unwrap_or_default();
        let shared = |host: &String| proxy.site(host).ok().and_then(|site| list::held(&site, now).ok().flatten()).is_some_and(|keys| !keys.keys.is_empty() && keys.servers.iter().any(|server| *server != own));
        let sites: BTreeSet<String> = proxy.site_names().into_iter().filter(shared).collect();
        *locked(&self.shut_at) = Some(Instant::now());
        self.deaf.store(!sites.is_empty(), Ordering::SeqCst);
        *locked(&self.unheard) = sites;
    }

    /// Another server said what it knows of the keys of `sites`. A line for the log when the door opens although nobody spoke of a site.
    pub fn heard(&self, sites: &[String]) -> Option<String> {
        if !self.deaf.load(Ordering::SeqCst) {
            return None;
        }
        let mut unheard = locked(&self.unheard);
        for site in sites {
            unheard.remove(site);
        }
        let waited = locked(&self.shut_at).is_none_or(|since| since.elapsed().as_secs() >= LONGEST_SILENCE);
        if !unheard.is_empty() && !waited {
            return None;
        }
        self.deaf.store(false, Ordering::SeqCst);
        let silent: Vec<String> = std::mem::take(&mut *unheard).into_iter().collect();
        (!silent.is_empty()).then(|| format!("no other server of {} has answered for {} minutes: its deploy keys count as they are here. One that was stopped meanwhile works on this server until another one answers", silent.join(", "), LONGEST_SILENCE / 60))
    }

    /// The lines for the log since the last call.
    #[must_use]
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *locked(&self.notes))
    }

    fn note(&self, line: String) {
        let mut notes = locked(&self.notes);
        if notes.len() < MOST_NOTES {
            notes.push(line);
        }
    }

    fn start(&self, site: &str, key: &[u8; 32]) -> Option<Running<'_>> {
        let of = (site.to_string(), *key);
        let mut running = locked(&self.running);
        if running.len() >= MOST_AT_ONCE || running.iter().filter(|(other, _)| other == site).count() >= MOST_OF_SITE || !running.insert(of.clone()) {
            return None;
        }
        drop(running);
        Some(Running { uploads: self, of })
    }

    fn read(&self, address: Option<IpAddr>) -> Option<Reading<'_>> {
        let address = address.map(crate::address::address_key);
        let mut unproven = locked(&self.unproven);
        if unproven.len() >= MOST_UNPROVEN || (address.is_some() && unproven.iter().filter(|other| **other == address).count() >= MOST_OF_ADDRESS) {
            return None;
        }
        unproven.push(address);
        drop(unproven);
        Some(Reading { uploads: self, address })
    }
}

/// Where a request came in.
pub(crate) struct Door<'a> {
    pub listener: &'a Listener,
    pub sites: &'a Sites,
    pub server_name: Option<&'a str>,
    pub address: Option<IpAddr>,
    pub limits: &'a Limits,
    pub now: u64,
}

/// What a stranger hears.
fn nothing(now: u64) -> Response {
    http::plain(404, "not found", now)
}

fn answer(status: u16, value: &Value, now: u64) -> Response {
    let mut response = http::bytes(status, value.to_string().into_bytes(), now);
    for (name, value) in &mut response.headers {
        if *name == "Content-Type" {
            "application/json".clone_into(value);
        }
    }
    response
}

/// What everybody hears while too many tickets are read.
fn busy(now: u64) -> Response {
    let mut response = http::plain(503, "busy", now);
    response.headers.push(("Retry-After", "5".to_string()));
    response
}

/// What the holder of a key hears when it does not go on.
fn no(status: u16, code: &str, message: &str, now: u64) -> Response {
    answer(status, &json!({"error": code, "message": message}), now)
}

fn failed(failure: &Failure, now: u64) -> Response {
    match failure.exit {
        exit::REFUSED if matches!(failure.code.as_str(), "deploy-day" | "deploy-again") => no(429, &failure.code, &failure.message, now),
        exit::REFUSED if failure.code == super::room::NO_ROOM => no(503, &failure.code, &failure.message, now),
        exit::REFUSED => no(403, &failure.code, &failure.message, now),
        // The words of the disk name folders of the server.
        _ => no(503, "deploy-server", "the server could not take the upload: its log says why", now),
    }
}

/// Answers a request for the address of the uploads; `None` for every other request. The connection ends after it. `rest` holds what the client
/// sent after the head.
pub(crate) fn own(head: &[u8], rest: &mut Vec<u8>, wire: &mut Wire, door: &Door<'_>) -> Option<Response> {
    let first = head.split(|byte| *byte == b'\n').next().unwrap_or_default();
    if !first.windows(PATH.len()).any(|part| part == PATH.as_bytes()) {
        return None;
    }
    let now = door.now;
    let mut text = head.to_vec();
    text.extend_from_slice(b"\r\n\r\n");
    let request = raw::read_request(&mut Cursor::new(text), head.len().saturating_add(4)).ok()?;
    let mut hosts = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("host"));
    let (Some((_, authority)), None) = (hosts.next(), hosts.next()) else { return None };
    let probe = http::parse(format!("GET {} HTTP/1.1\r\nHost: {authority}", request.target).as_bytes()).ok()?;
    let host = probe.host.as_deref()?;
    let here = match door.listener {
        Listener::Redirect { .. } => false,
        Listener::Tls { .. } => door.server_name == Some(host),
        Listener::Plain => true,
    };
    if probe.path != PATH || !here || door.sites.get(host).is_none() {
        return None;
    }
    let uploads = door.sites.uploads();
    if uploads.deaf.load(Ordering::SeqCst) {
        return Some(busy(now));
    }
    let ("POST", Some(proxy)) = (request.method.as_str(), uploads.proxy.get()) else {
        let mut response = nothing(now);
        response.send_body = request.method != "HEAD";
        return Some(response);
    };
    let Some(length) = length_of(&request) else { return Some(nothing(now)) };
    let Some(reading) = uploads.read(door.address) else { return Some(busy(now)) };
    let Some((signed, begun)) = ticket_of(rest, wire, length, door.limits.read_seconds.min(TICKET_SECONDS)) else { return Some(nothing(now)) };
    let came = Instant::now();
    let holds = || {
        let Ok(tried) = locked(&uploads.throttle).enter(&UPLOAD, host, door.address, None, now) else { return false };
        let good = signed.holds();
        if good {
            locked(&uploads.throttle).succeeded(&tried);
        }
        good
    };
    let known = proxy.site(host).ok().filter(|site| signed.ticket.site == host && is_listed(site, &signed, now) && holds());
    let Some(site) = known else {
        std::thread::sleep(QUIET.saturating_sub(came.elapsed()));
        return Some(nothing(now));
    };
    drop(reading);
    let upload = Upload { uploads, site: &site, signed: &signed, door, length: length.saturating_sub(signed.text.len() as u64 + 1), begun };
    Some(upload.run(wire).unwrap_or_else(|failure| {
        // A disk that is full is the owner's to know of, and not only the one of the key.
        if failure.exit != exit::REFUSED || failure.code == super::room::NO_ROOM {
            uploads.note(format!("{host}: an upload of {} failed: {}", take::who_signed(&site, &signed, now), failure.message));
        }
        failed(&failure, now)
    }))
}

/// The one length that the request names.
fn length_of(request: &raw::Request) -> Option<u64> {
    let mut lengths = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let (Some((_, length)), None, None) = (lengths.next(), lengths.next(), request.header("Transfer-Encoding")) else { return None };
    let length = length.trim();
    (!length.is_empty() && length.bytes().all(|b| b.is_ascii_digit())).then(|| length.parse().ok()).flatten()
}

/// Reads the ticket at the start of the body, and gives it with the bytes that came after it.
fn ticket_of(rest: &mut Vec<u8>, wire: &mut Wire, length: u64, seconds: u64) -> Option<(Signed, Vec<u8>)> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let most = usize::try_from(length).unwrap_or(usize::MAX).min(ticket::MAX_BYTES + 1);
    let mut body = std::mem::take(rest);
    let mut chunk = [0u8; 4096];
    let mut from = 0usize;
    let end = loop {
        let seen = body.len().min(most);
        if let Some(at) = body[from..seen].windows(2).position(|two| two == b"\n\n") {
            break from + at + 1;
        }
        if seen == most {
            return None;
        }
        from = seen.saturating_sub(1);
        match wire.read_by(&mut chunk, deadline) {
            Ok(0) | Err(_) => return None,
            Ok(count) => body.extend_from_slice(&chunk[..count]),
        }
    };
    let begun = body.split_off(end + 1);
    body.truncate(end);
    ticket::read(&String::from_utf8(body).ok()?).ok().map(|signed| (signed, begun))
}

/// Whether the list of the site names the key. The list was checked when it was taken and is checked again before anything is done with it; a
/// stranger costs no signature check.
fn is_listed(site: &Store, signed: &Signed, now: u64) -> bool {
    let id = format!("\"id\":\"{}\"", hex(&signed.key));
    list::held_text(site).ok().flatten().is_some_and(|text| text.contains(&id)) && list::held(site, now).ok().flatten().is_some_and(|keys| keys.key(&signed.key).is_some())
}

/// An upload whose ticket is good.
struct Upload<'a> {
    uploads: &'a Uploads,
    site: &'a Store,
    signed: &'a Signed,
    door: &'a Door<'a>,
    /// The bytes that the request says come after the ticket.
    length: u64,
    /// The ones that came with it.
    begun: Vec<u8>,
}

/// The file of an upload; it is gone when this is dropped.
struct Incoming(PathBuf);

impl Drop for Incoming {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Upload<'_> {
    fn run(self, wire: &mut Wire) -> Result<Response, Failure> {
        let (now, ticket) = (self.door.now, &self.signed.ticket);
        let refuse = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
        if ticket.issued.abs_diff(now) > FRESH_SECONDS {
            return Err(refuse("deploy-clock", format!("the ticket was made at {} and it is {} here: one of the two clocks is wrong", http::http_date(ticket.issued), http::http_date(now))));
        }
        let keys = list::held(self.site, now)?.ok_or_else(|| refuse("deploy-stopped", "this site has no deploy keys".to_string()))?;
        let key = take::key_of(&keys, self.signed)?.clone();
        if self.length != ticket.bytes {
            return Err(refuse("deploy-length", format!("the ticket is for {} bytes and the request has {}", ticket.bytes, self.length)));
        }
        let live = self.site.current()?.and_then(|dir| Live::read(&dir).ok());
        let next = take::next_version(self.site)?;
        if ticket.what == Do::Look {
            let services = Services::load(self.site, now);
            // The words of a step can name the admins: they are for a key that may order the setup.
            let setup = services.setup.map(|last| if key.may.allows(Do::Setup) { last } else { Outcome { said: String::new(), ..last } });
            return Ok(answer(
                200,
                &json!({
                    "v": 1, "server": crate::control::proxy_fingerprint(&Store::new(self.site.proxy_root()))?, "site": keys.site, "key": key.name, "may": key.may.word(), "until": key.until, "next": next,
                    "site_id": live.as_ref().map(|live| hex(&live.site_id)), "live": live.as_ref().map(|live| live.version),
                    "app": services.app.as_ref().map(|app| app.word.text()), "app_version": services.app.as_ref().map(|app| app.version), "setup": setup.as_ref().map(Outcome::to_json),
                }),
                now,
            ));
        }
        if ticket.what == Do::Setup {
            return self.set_up(wire, &key);
        }
        let most = self.door.limits.sdt.container_bytes.min(MOST_FILE_BYTES);
        if ticket.bytes > most {
            return Err(refuse("deploy-size", format!("the package is {} bytes and this server takes {most} from a deploy key", ticket.bytes)));
        }
        if ticket.version > next.saturating_add(NUMBER_ROOM) {
            return Err(refuse("deploy-number", format!("the version has the number {} and the next one is {next}", ticket.version)));
        }
        let Some(running) = self.uploads.start(&keys.site, &key.id) else {
            let mut response = no(503, "deploy-busy", "another upload runs: try again in a moment", now);
            response.headers.push(("Retry-After", "10".to_string()));
            return Ok(response);
        };
        super::room::check(self.site, ticket.bytes, self.door.limits)?;
        take::book(self.site, &key, Use { at: now, key: key.id, nonce: ticket.nonce, what: ticket.what, bytes: ticket.bytes, version: ticket.version, commit: ticket.commit.clone(), from: self.door.address })?;
        self.site.ensure()?;
        let file = Incoming(self.site.incoming_dir().join(format!("upload-{}.sdt", hex(&ticket.nonce))));
        if !self.receive(wire, &file)? {
            return Ok(no(408, "deploy-cut", "the package did not come whole", now));
        }
        let done = take::take_in(self.site, self.door.limits, now, &file.0, self.signed)?;
        drop(file);
        // The version is there: while this answer waits for its pages, others may upload.
        drop(running);
        Ok(answer(200, &self.said(done, next), now))
    }

    /// Takes the order for the setup of the site, and seals it at once: it is in no file as it came. It changes nothing on a site that is set
    /// up, and it does not take the place of an order that waits: that one may be the owner's.
    fn set_up(&self, wire: &mut Wire, key: &list::Key) -> Result<Response, Failure> {
        let (now, ticket) = (self.door.now, &self.signed.ticket);
        let refuse = |code: &'static str, words: &str| Failure::new(exit::REFUSED, code, words);
        if ticket.bytes > firstrun::MOST_PLAIN as u64 {
            return Err(refuse("deploy-size", "the order for the setup is too long"));
        }
        let services = Services::load(self.site, now);
        if services.setup.as_ref().is_some_and(|order| !order.state.is_over()) {
            return Err(refuse("deploy-setup", "an order for this site waits already or runs now"));
        }
        if services.app.as_ref().is_some_and(|app| app.word == Word::Ready) {
            return Err(refuse("deploy-setup", "the site is set up already"));
        }
        take::book(self.site, key, Use { at: now, key: key.id, nonce: ticket.nonce, what: ticket.what, bytes: ticket.bytes, version: ticket.version, commit: ticket.commit.clone(), from: self.door.address })?;
        let wanted = usize::try_from(ticket.bytes).unwrap_or(usize::MAX);
        let mut body = zeroize::Zeroizing::new(Vec::with_capacity(wanted));
        body.extend_from_slice(&self.begun[..self.begun.len().min(wanted)]);
        let deadline = Instant::now() + Duration::from_secs(TICKET_SECONDS);
        let mut chunk = zeroize::Zeroizing::new([0u8; 1024]);
        while body.len() < wanted {
            let most = (wanted - body.len()).min(chunk.len());
            match wire.read_by(&mut chunk[..most], deadline) {
                Ok(0) | Err(_) => return Ok(no(408, "deploy-cut", "the order did not come whole", now)),
                Ok(count) => body.extend_from_slice(&chunk[..count]),
            }
        }
        if azul_crypto::hash::blake3_256(&body) != ticket.build {
            return Err(refuse("deploy-ticket", "the order is not the one that the ticket names"));
        }
        let wish = firstrun::Wish::from_json(&body).ok_or_else(|| refuse("deploy-ticket", "the order cannot be read"))?;
        // Every server of the site gets the same ticket, so the order has one number on all of them.
        let sealed = firstrun::seal(&self.site.bridge_public()?, &ticket.site, azrun::words::Do::Setup, ticket.nonce, &wish, &mut azul_crypto::rng::OsRng)?;
        self.uploads.note(format!("{}: the deploy key {} ordered the setup of the site", ticket.site, key.name));
        firstrun::take(self.site, &ticket.site, &sealed, firstrun::Giver::Key, ticket.issued, now)?;
        Ok(answer(200, &json!({"v": 1, "did": "setup", "id": hex(&ticket.nonce)}), now))
    }

    /// Writes the package to `file`; `false` when it did not come whole.
    fn receive(&self, wire: &mut Wire, file: &Incoming) -> Result<bool, Failure> {
        let io = |error: std::io::Error| Failure::io(&file.0.display().to_string(), &error);
        let ticket = &self.signed.ticket;
        let mut to = azul_storage::durable::open_private(&file.0, fs::OpenOptions::new().create_new(true).write(true)).map_err(io)?;
        let begun = &self.begun[..self.begun.len().min(usize::try_from(ticket.bytes).unwrap_or(usize::MAX))];
        to.write_all(begun).map_err(io)?;
        let mut left = ticket.bytes - begun.len() as u64;
        let deadline = Instant::now() + Duration::from_secs(response_seconds(self.door.limits.write_seconds, ticket.bytes)).min(LONGEST);
        let mut chunk = vec![0u8; 64 * 1024];
        while left > 0 {
            let most = usize::try_from(left).unwrap_or(usize::MAX).min(chunk.len());
            match wire.read_by(&mut chunk[..most], deadline) {
                Ok(0) | Err(_) => return Ok(false),
                Ok(count) => {
                    to.write_all(&chunk[..count]).map_err(io)?;
                    left -= count as u64;
                }
            }
        }
        to.flush().map_err(io)?;
        Ok(true)
    }

    fn said(&self, done: Done, next: u64) -> Value {
        let version = self.signed.ticket.version;
        // "live" is said once the server answers with it, also of a version that came from another server a moment ago.
        let answers = match done {
            Done::Live | Done::Same => match serving::wait_ready(self.site, version, Duration::from_secs(serving::WAIT_SECONDS), MAKES_PAGES) {
                serving::Taken::Answers => Shown::Now,
                serving::Taken::Prepares => Shown::Prepares,
                serving::Taken::NotYet => Shown::Soon,
                serving::Taken::NoServer => Shown::NoServer,
            },
            Done::Preview | Done::Waits => Shown::Now,
        };
        json!({"v": 1, "did": done.word(), "version": version, "answers": answers.word(), "next": next.max(version.saturating_add(1))})
    }
}

#[cfg(all(test, unix))]
#[path = "door_test.rs"]
mod tests;
