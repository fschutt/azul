//! Who may visit a site: the six sign-in modes, the session of a visitor and the token that the relay reads.
//!
//! - [`access`]: what the owner chose and the keys, in one file that the owner signs and every server of the site holds.
//! - [`token`]: the sealed texts (token, session, the state of a sign-in).
//! - [`journal`]: sign-outs and passkeys, the same on every server after a round of [`share`].
//! - [`throttle`], [`people`], [`idp`], [`mail`]: the ways to sign in and what bounds them.
//! - [`front`]: the requests under `/_azl/auth/`, `/_azl/azl.js`, and the gate in front of the paths that need a sign-in.
//! - [`owner`]: the commands of the owner's computer, and `known`: what it knows of a site when a server is silent.
//!
//! A visitor who has signed in has a session in the cookie `__Host-azl-session` (`Secure`, `HttpOnly`, `SameSite=Lax`): no script reads it.
//! The page asks for a token with it (`azl.js` does), which lives fifteen minutes and goes to the relay in `Authorization`. The relay takes
//! no cookie, so a request that another site makes in the browser of a visitor reaches no data.
//!
//! A site whose file cannot be read, was not signed by the owner, or is gone although the site had settings, is closed ([`State::Broken`]): that
//! is never taken for "everybody". The proxy looks again every second, so the site opens by itself when the cause is gone. A site that runs
//! keeps the settings that it has.

pub mod access;
pub mod command;
#[cfg(feature = "server")]
pub mod front;
pub mod idp;
pub mod journal;
#[cfg(feature = "install")]
pub mod known;
pub mod letter;
pub mod mail;
pub mod owner;
#[cfg(feature = "server")]
pub mod page;
pub mod people;
pub mod share;
pub mod stranger;
pub mod throttle;
pub mod token;
pub mod words;

#[cfg(test)]
#[path = "testbed_test.rs"]
mod testbed;
#[cfg(test)]
#[path = "memory_test.rs"]
mod memory;
#[cfg(test)]
#[path = "wiring_test.rs"]
pub(crate) mod wiring;

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
    },
    time::{Duration, Instant, SystemTime},
};

use azlin_sdt::{access::WHOLE_SITE, pattern::Pattern, text::hex};
use azul_crypto::{ct::ct_eq, rng::OsRng, Rng};
use azul_storage::Transport;
use rustls::ClientConfig;
use serde_json::{json, Map, Value};

use crate::{
    http,
    service_state::Word,
    relay::{
        backend::{BindValue, RelayError},
        VisitorClaims,
    },
    sqlgate::normalize::Value as SqlValue,
    store::Store,
};

use self::{
    access::{Idp, Mail, Member, Mode, Settings},
    journal::Journal,
    people::{Connect, People, Row},
    throttle::Throttle,
    token::{Purpose, Ring},
};

/// How every cookie of the sign-in begins. `__Host-` makes a browser take it over HTTPS only, for this host only and for all of its paths.
pub const COOKIE_PREFIX: &str = "__Host-azl-";
/// The cookie of a session.
pub const SESSION_COOKIE: &str = "__Host-azl-session";
/// The cookie of a sign-in that is going on.
pub const FLOW_COOKIE: &str = "__Host-azl-flow";
/// The cookie of a browser in which this person has signed in before. It opens nothing: it only keeps strangers who guess from shutting
/// the person out ([`throttle`]).
pub const KNOWN_COOKIE: &str = "__Host-azl-known";
/// The seconds a browser is known: 90 days.
pub const KNOWN_SECONDS: u64 = 90 * 86_400;
/// With the site's own users, the seconds after which the gate reads the row of a visitor again: a new password or a deleted row ends the
/// session everywhere after this time at the latest.
pub const RECHECK_SECONDS: u64 = 300;
/// How long a visitor whose row was good stays signed in while the database does not answer.
pub const DATABASE_AWAY_SECONDS: u64 = 3_600;
/// How long ago a visitor may have signed in to add a passkey.
pub const FRESH_SECONDS: u64 = 900;
/// The seconds a token lives.
pub const TOKEN_SECONDS: u64 = 900;
/// A session gets one token for each step of this many seconds, so a token has ten to fifteen minutes left when it is handed out.
pub const TOKEN_STEP: u64 = 300;
/// The seconds a sign-in may take (at the provider, at the passkey).
pub const FLOW_SECONDS: u64 = 600;
/// The passwords that are computed at the same moment for one site.
pub const MOST_HASHING: usize = 4;
/// How long a sign-in waits for its turn to compute.
const HASHING_WAIT: Duration = Duration::from_secs(3);
/// The mails that are on their way at the same moment for one site.
pub const MOST_MAILING: usize = 8;
/// The longest sealed session: a cookie holds 4096 bytes with its name.
pub const MAX_SESSION_TEXT: usize = 3_600;
/// The most one-time ids of one kind that are remembered, and the most sessions whose row was looked at.
const MOST_USED: usize = 50_000;

/// How the way out is made: a transport to the identity provider.
pub type Ways = Arc<dyn Fn(&Idp, u64) -> Result<Box<dyn Transport>, String> + Send + Sync>;
/// How a mail is handed over: the server, the address, the text.
pub type Post = Arc<dyn Fn(&Mail, &str, &str) -> Result<(), String> + Send + Sync>;

/// What reaches out of the program. A test hands in its own.
#[derive(Clone)]
pub struct Outside {
    pub provider: Ways,
    pub mail: Post,
    /// The database of the site; `None` is the one of its relay.
    pub database: Option<Connect>,
}

pub(crate) fn mail_tls(host: &str) -> Result<Arc<ClientConfig>, String> {
    crate::relay::mysql::build_tls_config(&crate::relay::backend::TlsMode::VerifySystem, host, "the owner of the site entered this mail server, and it may not take a post-quantum key exchange yet").map_err(|error| error.to_string())
}

impl Default for Outside {
    fn default() -> Outside {
        Outside { provider: Arc::new(idp::transport), mail: Arc::new(|server, to, text| mail::send(server, to, text, &|| mail_tls(&server.host)).map(|_| ()).map_err(|fault| fault.to_string())), database: None }
    }
}

/// The paths that a version closes to everybody who has not signed in, and the mode that it asks for: `access` of its `azproxy.json`. A site without
/// settings of that mode gives them to nobody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closing {
    pub mode: Mode,
    require: Vec<Pattern>,
}

impl Closing {
    /// The packager refused a pattern that cannot be read. One that comes here all the same closes the whole site.
    #[must_use]
    pub fn of(access: &azlin_sdt::access::Access) -> Closing {
        let require = access.require.iter().filter_map(|text| Pattern::parse(&text.to_lowercase()).or_else(|_| Pattern::parse(WHOLE_SITE)).ok()).collect();
        Closing { mode: access.mode, require }
    }

    /// Whether the version closes what `request` asks for; `files` and `pages` as for [`Visitor::needs_sign_in`].
    #[must_use]
    pub fn covers(&self, request: &http::Request, files: &[String], pages: &Pages) -> bool {
        closed_by(&self.require, request, files, pages)
    }

    /// Whether the version closes the file at `path`.
    #[must_use]
    pub fn covers_file(&self, path: &str, pages: &Pages) -> bool {
        covers(&self.require, path, pages)
    }

    /// Whether the version closes the statements.
    #[must_use]
    pub fn covers_statements(&self) -> bool {
        STATEMENTS.iter().any(|address| covers(&self.require, address, &Pages::default()))
    }
}

/// The settings of a site that are in use.
pub struct Site {
    store: Store,
    ring: Ring,
    require: Vec<Pattern>,
    people: Option<People>,
    provider: idp::Provider,
}

impl Site {
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.ring.access().settings
    }

    #[must_use]
    pub fn ring(&self) -> &Ring {
        &self.ring
    }

    /// What the pages call the site.
    #[must_use]
    pub fn title(&self) -> &str {
        let title = &self.settings().title;
        if title.is_empty() {
            &self.ring.access().site
        } else {
            title
        }
    }

    /// The person of the team list with this subject.
    fn member(&self, subject: &str) -> Option<&Member> {
        self.settings().team.iter().find(|member| self.ring.subject(&[b"team", member.id.as_bytes()]) == subject)
    }
}

#[derive(Default)]
enum State {
    /// The site has no access file: every visitor sees it, and nobody signs in.
    #[default]
    Off,
    On(Arc<Site>),
    /// There is a file that cannot be used: the site is closed.
    Broken,
}

/// The settings of a site cannot be read, so nobody sees anything of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Closed;

/// A visitor who has signed in.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// This sign-in.
    pub id: String,
    /// The person.
    pub subject: String,
    pub began: u64,
    pub ends: u64,
    pub claims: Map<String, Value>,
    /// What the page calls the visitor.
    pub name: String,
    /// A mark of the password hash that the session was made with: a new password ends the session.
    pub mark: String,
}

/// Why a token is not taken: it is none of this site, it has run out, or the visitor signed out. The answer is the same for all three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

/// Why there is no answer now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Too many tries: the seconds to wait.
    Wait(u64),
    /// Too many sign-ins at this moment: the next try will do.
    Busy,
    /// The database, the provider or the disk: the words are for the log.
    Away(String),
}

/// The part of a site that knows its visitors. One for each site, beside its versions ([`crate::server::Shared`]).
#[derive(Default)]
pub struct Visitor {
    state: RwLock<State>,
    /// Whether everybody sees everything, for whoever has no time for the lock. `false` says nothing: then `state` is asked.
    open: AtomicBool,
    /// The time and the size of the access file and of the journal when they were read, and what was wrong with the access file last.
    stamp: Mutex<Option<(SystemTime, u64)>>,
    journal_stamp: Mutex<Option<(SystemTime, u64)>>,
    wrong: Mutex<String>,
    wrong_journal: Mutex<String>,
    /// Held by the one who reads or writes the journal on the disk. The facts in memory have a lock of their own that is held for a moment
    /// only, so a visitor who signs out holds up no request.
    writing: Mutex<()>,
    journal: Mutex<Journal>,
    throttle: Mutex<Throttle>,
    hashing: AtomicUsize,
    mailing: AtomicUsize,
    /// The one-time ids that were used (a challenge, a link), by kind, with the time they run out.
    used: Mutex<HashMap<&'static str, HashMap<String, u64>>>,
    /// The sessions of the site's own users whose row was looked at: when, and whether it was good. One that was not good never is again.
    rows: Mutex<HashMap<String, (u64, bool)>>,
    /// The highest counter that a passkey showed.
    counters: Mutex<HashMap<Vec<u8>, u32>>,
    outside: Outside,
    notes: Mutex<Vec<String>>,
}

impl std::fmt::Debug for Visitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let word = match &*self.state.read().unwrap_or_else(PoisonError::into_inner) {
            State::Off => "off",
            State::On(_) => "on",
            State::Broken => "broken",
        };
        write!(f, "Visitor({word})")
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One of a limited number of places, given back when it is dropped.
struct Place<'a>(&'a AtomicUsize);

impl<'a> Place<'a> {
    fn take(count: &'a AtomicUsize, most: usize) -> Option<Place<'a>> {
        count.try_update(Ordering::SeqCst, Ordering::SeqCst, |held| (held < most).then_some(held + 1)).ok().map(|_| Place(count))
    }
}

impl<'a> Place<'a> {
    /// Waits for a place, at most `time`.
    fn wait(count: &'a AtomicUsize, most: usize, time: Duration) -> Option<Place<'a>> {
        let until = Instant::now() + time;
        loop {
            if let Some(place) = Place::take(count, most) {
                return Some(place);
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The time and the size of a file; `None` when there is none. One that cannot be looked at is not the same as none.
fn stamp_of(path: &std::path::Path) -> Option<(SystemTime, u64)> {
    match std::fs::metadata(path) {
        Ok(found) => Some((found.modified().unwrap_or(SystemTime::UNIX_EPOCH), found.len())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some((SystemTime::UNIX_EPOCH, 0)),
    }
}

/// `bytes` random bytes as hexadecimal.
fn random(bytes: usize) -> Result<String, Trouble> {
    let mut buffer = vec![0u8; bytes];
    OsRng.fill(&mut buffer).map_err(|_| Trouble::Away("the random source of this server did not answer".to_string()))?;
    Ok(hex(&buffer))
}

impl Visitor {
    /// One that reaches out by `outside`.
    #[must_use]
    pub fn with_outside(outside: Outside) -> Visitor {
        Visitor { outside, ..Visitor::default() }
    }

    fn note(&self, line: String) {
        let mut notes = locked(&self.notes);
        if notes.len() < 20 && !notes.contains(&line) {
            notes.push(line);
        }
    }

    /// Looks at the access file of the site and takes it when it is another one than before. A file that cannot be taken is tried again at each
    /// look: what is wrong may go away without the file changing (its mode, the clock, the list of sign-outs). Returns what is to be said in the
    /// log, once for each thing.
    pub fn look(&self, store: &Store, now: u64) -> Vec<String> {
        let mut lines = std::mem::take(&mut *locked(&self.notes));
        self.look_at_journal(store, now, &mut lines);
        let stamp = stamp_of(&access::file(store));
        let mut seen = locked(&self.stamp);
        if stamp.is_some() && *seen == stamp {
            return lines;
        }
        let running = self.site().is_some();
        if stamp.is_none() && !running && !access::is_marked(store) {
            // A site that never had settings: everybody sees it.
            self.set_state(State::Off);
            return lines;
        }
        let why = match if stamp.is_none() { Err("the access file of the site is gone (visitor/access.txt)".to_string()) } else { self.load(store, now) } {
            Ok(site) => {
                *seen = stamp;
                locked(&self.wrong).clear();
                let (word, serial) = (site.settings().mode.word(), site.ring.access().serial);
                lines.push(format!("access: mode {word}, serial {serial}"));
                self.set_state(State::On(Arc::new(site)));
                let _ = access::mark(store, Word::Ready, serial, word, now);
                return lines;
            }
            Err(why) => why,
        };
        let mut wrong = locked(&self.wrong);
        if *wrong != why {
            wrong.clone_from(&why);
            if running {
                lines.push(format!("access: the settings on the disk are not taken and the ones of before stay: {why}"));
            } else {
                lines.push(format!("access: the site is closed until its settings can be read: {why}"));
                let _ = access::mark(store, Word::Failed, 0, &why, now);
            }
        }
        if !running {
            self.set_state(State::Broken);
        }
        lines
    }

    /// Reads the journal again when a round with the peers has changed it.
    fn look_at_journal(&self, store: &Store, now: u64, lines: &mut Vec<String>) {
        let stamp = stamp_of(&journal::file(store));
        let mut seen = locked(&self.journal_stamp);
        if *seen == stamp {
            return;
        }
        // Who reads the disk keeps out who writes it, so an older text never takes the place of a newer one.
        let _writing = locked(&self.writing);
        match journal::load(store) {
            Ok(mut fresh) => {
                *seen = stamp;
                fresh.prune(now);
                *locked(&self.journal) = fresh;
            }
            Err(failure) => {
                let line = format!("access: the list of sign-outs and passkeys cannot be read, the one of before stays: {}", failure.message);
                if !lines.contains(&line) && *locked(&self.wrong_journal) != line {
                    locked(&self.wrong_journal).clone_from(&line);
                    lines.push(line);
                }
            }
        }
    }

    fn load(&self, store: &Store, now: u64) -> Result<Site, String> {
        let access = access::held(store, now).map_err(|failure| failure.message)?.ok_or("the file went away")?;
        // A site whose list of sign-outs is damaged does not open: a session that was ended would hold again.
        journal::load(store).map_err(|failure| failure.message)?;
        let settings = &access.settings;
        let mut require = Vec::new();
        for pattern in settings.require.patterns() {
            // The path is compared in small letters, so the pattern is too.
            require.push(Pattern::parse(&pattern.to_lowercase())?);
        }
        let connect = self.outside.database.clone().unwrap_or_else(|| people::of_relay(store.clone()));
        let people = settings.users.clone().map(|table| People::new(table, connect));
        Ok(Site { store: store.clone(), ring: Ring::new(&access)?, require, people, provider: idp::Provider::default() })
    }

    /// The settings in use; `None` when the site has none or is closed.
    #[must_use]
    pub fn site(&self) -> Option<Arc<Site>> {
        match &*self.state.read().unwrap_or_else(PoisonError::into_inner) {
            State::On(site) => Some(Arc::clone(site)),
            _ => None,
        }
    }

    fn set_state(&self, state: State) {
        let open = match &state {
            State::Off => true,
            State::On(site) => site.settings().mode == Mode::Anonymous,
            State::Broken => false,
        };
        let mut held = self.state.write().unwrap_or_else(PoisonError::into_inner);
        // Closed before the settings are others, open after: at no moment does it say "everybody" while they do not.
        self.open.store(false, Ordering::SeqCst);
        *held = state;
        self.open.store(open, Ordering::SeqCst);
    }

    /// Whether everybody is known to see everything, without a lock. After `false` [`Visitor::in_front`] knows.
    #[must_use]
    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }

    /// The settings of a site that asks for a sign-in somewhere; `None` when everybody sees everything.
    ///
    /// # Errors
    ///
    /// [`Closed`] when the settings cannot be read.
    pub(crate) fn in_front(&self) -> Result<Option<Arc<Site>>, Closed> {
        match &*self.state.read().unwrap_or_else(PoisonError::into_inner) {
            State::Off => Ok(None),
            State::On(site) => Ok(Some(Arc::clone(site)).filter(|site| site.settings().mode != Mode::Anonymous)),
            State::Broken => Err(Closed),
        }
    }

    /// Whether the site is closed because its settings cannot be read.
    #[must_use]
    pub fn is_broken(&self) -> bool {
        matches!(*self.state.read().unwrap_or_else(PoisonError::into_inner), State::Broken)
    }

    /// What the holder of a token may say in a statement. `bearer` is the text after `Bearer`; `None` is an anonymous
    /// visitor. The address is the one of the connection, for the limits.
    ///
    /// # Errors
    ///
    /// [`Refused`] for a token that is not good, and for nobody's request to a site that is closed as a whole or that asks for a sign-in at the
    /// address of the statements: the answer is a 401, never the rights of an anonymous visitor.
    pub fn claims(&self, bearer: Option<&str>, address: Option<IpAddr>, now: u64) -> Result<VisitorClaims, Refused> {
        if self.is_broken() {
            return Err(Refused);
        }
        let site = self.site();
        let Some(bearer) = bearer else {
            let closed = site.is_some_and(|site| site.settings().mode != Mode::Anonymous && STATEMENTS.iter().any(|address| covers(&site.require, address, &Pages::default())));
            return if closed { Err(Refused) } else { Ok(VisitorClaims { address, ..VisitorClaims::anonymous() }) };
        };
        let site = site.ok_or(Refused)?;
        let value = site.ring.open(Purpose::Token, bearer, now).ok_or(Refused)?;
        let session = self.checked(&site, &value, now).ok_or(Refused)?;
        let made = value.get("t").and_then(Value::as_u64).unwrap_or(0);
        let claims = session
            .claims
            .iter()
            .filter_map(|(name, value)| match value {
                Value::Number(number) => number.as_i64().map(|number| (name.clone(), SqlValue::Int(number))),
                Value::String(text) => Some((name.clone(), SqlValue::Bytes(text.as_bytes().to_vec()))),
                _ => None,
            })
            .collect();
        Ok(VisitorClaims { token: format!("{}.{made}", session.id).into_bytes(), signed_in: true, claims, can_write: false, address })
    }

    /// The session of a sealed session or token that still holds: [`Visitor::read`], and nobody has ended it.
    fn checked(&self, site: &Site, value: &Value, now: u64) -> Option<Session> {
        Visitor::read(site, value, now).filter(|session| !locked(&self.journal).is_out(&session.id, &session.subject, session.began))
    }

    /// What a sealed session or token says, whatever the settings of now say about it.
    fn sealed(value: &Value, now: u64) -> Option<Session> {
        let text = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or("").to_string();
        let number = |name: &str| value.get(name).and_then(Value::as_u64);
        let session = Session { id: text("i"), subject: text("u"), began: number("b")?, ends: number("e")?, claims: value.get("c")?.as_object()?.clone(), name: text("n"), mark: text("f") };
        (!session.id.is_empty() && !session.subject.is_empty() && now < session.ends).then_some(session)
    }

    /// The session of a sealed session or token as far as it says so itself: its mode is the one of the site, its time has not run out, and a
    /// member of the team is still one.
    fn read(site: &Site, value: &Value, now: u64) -> Option<Session> {
        let mut session = Visitor::sealed(value, now)?;
        let mode = site.settings().mode;
        if value.get("m").and_then(Value::as_str) != Some(mode.word()) {
            return None;
        }
        // A shorter life counts for the sessions that are on, too.
        session.ends = session.ends.min(session.began.saturating_add(site.settings().session_seconds()));
        if now >= session.ends {
            return None;
        }
        if mode == Mode::Team {
            let member = site.member(&session.subject)?;
            session.claims = claims_of_member(member);
        }
        Some(session)
    }

    /// The session in the cookie `sealed`, by what this server knows without asking the database.
    #[must_use]
    pub fn session(&self, site: &Site, sealed: Option<&str>, now: u64) -> Option<Session> {
        self.checked(site, &site.ring.open(Purpose::Session, sealed?, now)?, now)
    }

    /// The session in the cookie `sealed` for a sign-out: also one that was ended already, because that may not have been written down, and
    /// one that the settings of now do not let in. It ends for the whole life that is sealed in it: the owner may make the life of the
    /// sessions longer again, or go back to the mode of before.
    #[must_use]
    pub fn session_to_end(site: &Site, sealed: Option<&str>, now: u64) -> Option<Session> {
        Visitor::sealed(&site.ring.open(Purpose::Session, sealed?, now)?, now)
    }

    /// The visitor who is signed in now: [`Visitor::session`], and with the site's own users a look at the row, at most every
    /// [`RECHECK_SECONDS`]. Everything that a session opens (the gate, the pages of the account) asks this.
    ///
    /// # Errors
    ///
    /// [`Trouble::Away`] when the row has to be read and the database has not answered for [`DATABASE_AWAY_SECONDS`].
    pub fn current(&self, site: &Site, sealed: Option<&str>, now: u64) -> Result<Option<Session>, Trouble> {
        let Some(session) = self.session(site, sealed, now) else { return Ok(None) };
        if site.people.is_none() {
            return Ok(Some(session));
        }
        let seen = locked(&self.rows).get(&session.id).copied();
        match seen {
            Some((_, false)) => return Ok(None),
            Some((at, true)) if now < at.saturating_add(RECHECK_SECONDS) => return Ok(Some(session)),
            _ => {}
        }
        match self.row_of(site, &session, now) {
            Ok(row) => Ok(row.map(|_| session)),
            // A database that is away for a moment throws nobody out, one that is away for an hour does.
            Err(_) if seen.is_some_and(|(at, _)| now < at.saturating_add(DATABASE_AWAY_SECONDS)) => Ok(Some(session)),
            Err(trouble) => Err(trouble),
        }
    }

    /// Reads the row of a session of the site's own users. `None` when the person is gone from the table or has another password.
    fn row_of(&self, site: &Site, session: &Session, now: u64) -> Result<Option<Row>, Trouble> {
        let id = match session.claims.get("user.id") {
            Some(Value::Number(number)) => number.as_i64().map(BindValue::Int),
            Some(Value::String(text)) => Some(BindValue::Text(text.clone())),
            _ => None,
        };
        let (Some(id), Some(people)) = (id, &site.people) else { return Ok(None) };
        let row = people.by_id(&id, now).map_err(|error| Trouble::Away(format!("the user table: {error}")))?;
        let row = row.filter(|row| ct_eq(mark_of(site, row).as_bytes(), session.mark.as_bytes()));
        self.saw_row(session, row.is_some(), now);
        Ok(row)
    }

    fn saw_row(&self, session: &Session, good: bool, now: u64) {
        let mut rows = locked(&self.rows);
        if rows.len() >= MOST_USED {
            // What was not looked at lately is looked at again when it is asked for.
            rows.retain(|_, (at, _)| now < at.saturating_add(RECHECK_SECONDS));
            if rows.len() >= MOST_USED {
                rows.clear();
            }
        }
        rows.insert(session.id.clone(), (now, good));
    }

    /// Begins a session and seals it for the cookie. A person signs in as often as the counts of [`throttle::SIGN_IN`] allow.
    fn begin(&self, site: &Site, person: Person, address: Option<IpAddr>, now: u64) -> Result<(Session, String), Trouble> {
        locked(&self.throttle).enter(&throttle::SIGN_IN, &person.subject, address, None, now).map_err(Trouble::Wait)?;
        let session = Session { id: random(16)?, subject: person.subject, began: now, ends: now + site.settings().session_seconds(), claims: person.claims, name: azlin_sdt::text::plain_words(&person.name, 120), mark: person.mark };
        let value = json!({"i": session.id, "u": session.subject, "b": session.began, "e": session.ends, "c": session.claims, "n": session.name, "f": session.mark, "m": site.settings().mode.word()});
        let sealed = site.ring.seal(Purpose::Session, &value, now).map_err(Trouble::Away)?;
        if sealed.len() > MAX_SESSION_TEXT {
            return Err(Trouble::Away("the claims of a visitor are too long for the cookie: map fewer claims".to_string()));
        }
        Ok((session, sealed))
    }

    /// The token of a session. With the site's own users the row is read again: a person who is gone from the table, or who has another
    /// password, has no token any more, and the claims are the ones of now.
    fn token(&self, site: &Site, session: &Session, now: u64) -> Result<Option<(String, u64, Map<String, Value>)>, Trouble> {
        let mut claims = session.claims.clone();
        if site.people.is_some() {
            let Some(row) = self.row_of(site, session, now)? else { return Ok(None) };
            claims = claims_of_row(&row);
        }
        let made = now - now % TOKEN_STEP;
        let ends = (made + TOKEN_SECONDS).min(session.ends);
        let value = json!({"i": session.id, "u": session.subject, "b": session.began, "e": ends, "t": made, "c": claims, "m": site.settings().mode.word()});
        let sealed = site.ring.seal(Purpose::Token, &value, now).map_err(Trouble::Away)?;
        Ok(Some((sealed, ends, claims)))
    }

    /// Whether only a signed-in visitor reaches what `request` asks for. `files` are the files that the versions of the site would answer
    /// with, so a rewrite does not lead around the gate, and `pages` says how the site finds the page of an address.
    ///
    /// A pattern names a page, and the page has more than one spelling: with or without the last slash, by the name of its index file, in
    /// capitals. All of them are the page. A path that an app could read in another way than the proxy does is behind the gate, whatever
    /// the patterns say.
    #[must_use]
    pub fn needs_sign_in(site: &Site, request: &http::Request, files: &[String], pages: &Pages) -> bool {
        if site.settings().mode == Mode::Anonymous || site.require.is_empty() {
            return false;
        }
        closed_by(&site.require, request, files, pages)
    }

    /// The person of a login and a password. `device` is the browser, when this person has signed in there before.
    fn password(&self, site: &Site, login: &str, password: &str, address: Option<IpAddr>, known: Option<&Known>, now: u64) -> Result<Option<Row>, Trouble> {
        let people = site.people.as_ref().ok_or_else(|| Trouble::Away("the site has no user table".to_string()))?;
        let away = |error: RelayError| Trouble::Away(format!("the user table: {error}"));
        // An address that has used up its tries costs the database nothing more.
        if known.is_none() {
            locked(&self.throttle).look(&throttle::PASSWORD, address, now).map_err(Trouble::Wait)?;
        }
        let started = Instant::now();
        let row = people.find(login, now).map_err(away)?;
        // The count is the one of the person, however the login was written: a database takes many spellings for one.
        let account = match &row {
            Some(row) => format!("row {}", subject_of(site, row)),
            None => format!("name {}", login.trim().to_lowercase()),
        };
        let device = known.filter(|known| row.as_ref().is_some_and(|row| known.subject == subject_of(site, row))).map(|known| known.device.as_str());
        let done = locked(&self.throttle).enter(&throttle::PASSWORD, &account, address, device, now).map_err(Trouble::Wait)?;
        let Some(place) = Place::wait(&self.hashing, MOST_HASHING, HASHING_WAIT) else {
            locked(&self.throttle).undo(&done);
            return Err(Trouble::Busy);
        };
        let good = match people.matches(row.as_ref(), password, now) {
            Ok(good) => good,
            Err(error) => {
                locked(&self.throttle).undo(&done);
                return Err(away(error));
            }
        };
        drop(place);
        if good {
            locked(&self.throttle).succeeded(&done);
            return Ok(row);
        }
        // Every wrong answer takes as long as the longest of the last ones: neither the kind of a hash nor its absence can be timed.
        std::thread::sleep(people.pace(started.elapsed()));
        Ok(None)
    }

    /// Takes a one-time id of a kind, once it has been checked. `false` when it was taken before.
    fn once(&self, kind: &'static str, id: &str, until: u64, now: u64) -> bool {
        let mut all = locked(&self.used);
        let used = all.entry(kind).or_default();
        if used.len() >= MOST_USED {
            used.retain(|_, end| *end > now);
        }
        used.len() < MOST_USED && used.insert(id.to_string(), until).is_none()
    }

    /// Whether a one-time id was taken: for an answer that costs something to check (a call to the provider).
    fn taken(&self, kind: &'static str, id: &str) -> bool {
        locked(&self.used).get(kind).is_some_and(|used| used.contains_key(id))
    }

    /// Changes the journal on the disk, and takes what is there then. A change that cannot be written is not made.
    fn change<T>(&self, site: &Store, change: impl FnOnce(&mut Journal) -> Result<T, &'static str>) -> Result<Result<T, &'static str>, Trouble> {
        let _writing = locked(&self.writing);
        let (done, next) = journal::update(site, change).map_err(|failure| Trouble::Away(failure.message))?;
        *locked(&self.journal) = next;
        Ok(done)
    }

    /// Ends the session, or all of the person. Returns whether it was written down: an end that was not is held in memory, but a restart and
    /// the other servers do not know of it, so the visitor is told.
    fn sign_out(&self, site: &Site, session: &Session, everywhere: bool, now: u64) -> bool {
        // The session may have begun on a server whose clock is ahead of this one.
        let time = now.max(session.began);
        let change = |journal: &mut Journal| {
            let done = if everywhere { journal.end_person(&session.subject, time, time) } else { journal.end_session(&session.id, now, session.ends, now) };
            if done { Ok(()) } else { Err("sign-out-limit") }
        };
        let why = match self.change(&site.store, change) {
            Ok(Ok(())) => return true,
            Ok(Err(code)) => code.to_string(),
            Err(trouble) => format!("{trouble:?}"),
        };
        let _ = change(&mut locked(&self.journal));
        self.note(format!("access: a sign-out was not written down ({why})"));
        false
    }

    /// Whether the counter of a passkey went forward. A passkey that keeps none shows 0 every time.
    fn counts_on(&self, credential: &[u8], shown: u32) -> bool {
        let mut counters = locked(&self.counters);
        let held = counters.get(credential).copied().unwrap_or(0);
        if held > 0 && shown <= held {
            return false;
        }
        if shown > 0 && (counters.len() < MOST_USED || held > 0) {
            counters.insert(credential.to_vec(), shown);
        }
        true
    }
}

/// Who begins a session.
struct Person {
    subject: String,
    claims: Map<String, Value>,
    name: String,
    /// [`Session::mark`]; empty when there is no password.
    mark: String,
}

/// A browser in which a person has signed in before ([`KNOWN_COOKIE`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub device: String,
    pub subject: String,
}

/// Whether a path may be read in another way by an app behind the proxy: empty and dotted segments (a router that takes the address apart
/// reads `//x/members` as the host `x` and the path `/members`), backslashes, a character that is still escaped after one decoding, and
/// parameters in a segment. A `#` is never in the target of a browser, and what is behind it reaches the app.
fn odd(request: &http::Request) -> bool {
    let path = request.path.strip_suffix('/').unwrap_or(&request.path);
    request.sent.contains("//") || request.sent.contains(['\\', '#']) || path.contains(['\\', '%', ';']) || path.split('/').skip(1).any(|segment| matches!(segment, "." | "..") || (segment.is_empty() && !path.is_empty()))
}

/// The names of a file that stands for its folder, beside the ones that the site names.
static INDEX_FILES: [&str; 3] = ["index.html", "index.htm", "index.php"];

/// The addresses at which the relay answers statements. The gate of the pages is not asked there, so [`Visitor::claims`] is: who has to sign in
/// at one of them has to at both, for they lead to the same data.
static STATEMENTS: [&str; 2] = ["/_azl/sql", "/_azl/line"];

/// The most beginnings of a path that are looked at. No page lies so deep: a path with more is behind the gate.
const MOST_BEGINNINGS: usize = 32;

/// How a site finds the page of an address.
#[derive(Clone, Debug, Default)]
pub struct Pages {
    /// The names that a folder is answered with, in small letters, beside [`INDEX_FILES`].
    index: Vec<String>,
    /// Whether an app answers. The PHP server takes the longest beginning of an address that is a file or a folder with an index file:
    /// `/account/x` is `/account/index.php`, and `/x` may be `/index.php`. So what closes a page closes everything below it.
    app: bool,
}

/// The page whose data the file at `file` holds, by the names that the builds of the frameworks give it: Next.js and React Router write it beside
/// the page (`/members.txt`, `/members.data`), SvelteKit, Nuxt and Next.js into its folder, Gatsby under `/page-data`,
/// and the Pages Router of Next.js under `/_next/data` and the name of the build.
fn page_of_data(file: &str) -> Option<&str> {
    let (folder, name) = file.rsplit_once('/')?;
    if ["__data.json", "_payload.json"].contains(&name) || name.starts_with("__next.") {
        return Some(folder);
    }
    let gatsby = file.strip_prefix("/page-data").and_then(|rest| rest.strip_suffix("/page-data.json"));
    let next = file.strip_prefix("/_next/data/").and_then(|rest| rest.find('/').map(|at| &rest[at..])).and_then(|rest| rest.strip_suffix(".json"));
    let page = gatsby.or(next).or_else(|| file.strip_suffix(".txt")).or_else(|| file.strip_suffix(".data"))?;
    // The page of a folder has a name of its own there: `/index.txt`, `/_root.data`.
    Some(["/index", "/_root", "/_"].iter().find_map(|name| page.strip_suffix(name)).unwrap_or(page))
}

/// Whether `patterns` close what `request` asks for, by the address or by a file that a version would answer with.
fn closed_by(patterns: &[Pattern], request: &http::Request, files: &[String], pages: &Pages) -> bool {
    odd(request) || covers(patterns, &request.path, pages) || files.iter().any(|file| covers(patterns, file, pages))
}

/// Whether one of `patterns` (written in small letters) names the page at `path`.
fn covers(patterns: &[Pattern], path: &str, pages: &Pages) -> bool {
    let path = path.to_lowercase();
    let index = |name: &str| INDEX_FILES.contains(&name) || pages.index.iter().any(|index| index == name);
    let named = |page: &str| patterns.iter().any(|pattern| pattern.matches(if page.is_empty() { "/" } else { page }).is_some());
    // The page of the folder `page` by the name of its file: `/account/index.php` for `/account/`.
    let named_index = |page: &str| patterns.iter().any(|pattern| pattern.text().strip_prefix(page.trim_end_matches('/')).and_then(|rest| rest.strip_prefix('/')).is_some_and(index));
    // For `/report.php/x` the beginning that is a file is the page, whoever answers.
    let mut found: Vec<&str> = path.match_indices('/').map(|(at, _)| &path[..at]).filter(|one| pages.app || one.rsplit('/').next().is_some_and(|part| part.contains('.'))).take(MOST_BEGINNINGS + 1).collect();
    if found.len() > MOST_BEGINNINGS {
        return true;
    }
    // `/index.php/members/x` is the page `/members/x` of an app with one entry.
    if path.find(".php/").is_some_and(|at| covers(patterns, &path[at + 4..], pages)) {
        return true;
    }
    found.push(&path);
    // `/members.html.br` is a copy of `/members.html`.
    found.extend([".gz", ".br", ".zst"].iter().find_map(|copy| path.strip_suffix(copy)));
    found.iter().any(|page| {
        let folder = page.rsplit_once('/').filter(|(_, name)| index(name)).map(|(folder, _)| folder);
        // `/members` may be answered with `/members.html` (a rewrite of `/*` to `/*.html`): who closes the one closes the other.
        let bare = page.strip_suffix(".html").or_else(|| page.strip_suffix(".htm"));
        // Who closes a page by the name of its file closes its data as well.
        let data = page_of_data(page);
        let by_file = data.is_some_and(|page| named(&format!("{page}.html")) || named_index(page));
        by_file || (pages.app && named_index(page)) || [Some(*page), folder, bare, data].into_iter().flatten().any(|page| named(page) || named(&format!("{page}/")) || named(page.trim_end_matches('/')))
    })
}

/// The claims of a member of the team.
fn claims_of_member(member: &Member) -> Map<String, Value> {
    let mut claims = Map::new();
    claims.insert("user.id".to_string(), json!(member.id));
    claims.insert("user.email".to_string(), json!(member.email));
    if !member.groups.is_empty() {
        claims.insert("user.group".to_string(), json!(member.groups.join(",")));
    }
    for group in &member.groups {
        claims.insert(format!("group.{group}"), json!(1));
    }
    claims
}

/// The claims of a row: its id and the columns that the owner named.
fn claims_of_row(row: &Row) -> Map<String, Value> {
    let mut claims = row.claims.clone();
    let id = match &row.id {
        BindValue::Int(number) => json!(number),
        other => json!(people::id_text(other).unwrap_or_default()),
    };
    claims.insert("user.id".to_string(), id);
    claims
}

/// A mark of the password hash of a row, which says nothing about the hash.
fn mark_of(site: &Site, row: &Row) -> String {
    site.ring.subject(&[b"hash", row.hash.as_bytes()])
}

/// The person of a row.
fn subject_of(site: &Site, row: &Row) -> String {
    site.ring.subject(&[b"users", people::id_text(&row.id).unwrap_or_default().as_bytes()])
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
