//! The door of the relay for the app of the site: a MySQL server on a Unix socket, so that unmodified software (WordPress, any PHP with
//! mysqli or PDO) finds a database where it expects one. The app signs in with a password that was made for it and never sees the one of
//! the database.
//!
//! **One connection of the app has one connection to the database**, from its sign-in to its end. The packets of both sides pass through
//! unchanged (for a server that only speaks like MySQL a few statements are said in its words, [`dialect`]): what the app sets (`SET NAMES`, `sql_mode`), a transaction, `SELECT FOUND_ROWS()`, `LAST_INSERT_ID()`, prepared
//! statements, dates and numbers are what they are without a relay. After the app is gone the connection is reset
//! (`COM_RESET_CONNECTION`) and rests for the next one, so a page does not pay for a TLS handshake with a database that is far away.
//!
//! The app is the site's own server code and may send any SQL that the user of its database may run. Two things it cannot: reach files or
//! accounts of the database server ([`refused`], a net and not a wall: the rights of the database user are the wall), and switch the
//! connection into a mode in which one text holds several statements.
//!
//! What a client can send is capped: the size of a command, the number of connections, the time of the sign-in. Nothing a client sends is
//! written to a log.

use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError, RwLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use azrun::os::net::{UnixListener, UnixStream};
use azul_crypto::{ct::ct_eq, rng::OsRng, Rng};
use zeroize::Zeroizing;

use super::{
    backend::{BindValue, RelayError},
    dialect::{self, Reading, Server, Translator},
    mysql::{lenenc, native_scramble, read_nul_text, Dialer, Login, MySqlConn, SERVER_MORE_RESULTS_EXISTS},
    places::{Background, Given, Opened, Place, Places, Resting, Turn, PAUSE},
    trouble::{Fault, Troubles, Way},
};
use crate::{
    answers::{
        ahead::Reader,
        ends_silently,
        rows::LONGEST_TEXT,
        Answers,
    },
    door,
    sqlgate::{
        allowlist::Kind,
        effect::{self, Before},
        tokens::Token,
    },
};

/// The name with which the app signs in.
pub static APP_USER: &str = "azl";
/// The name for a page that is made for everybody: nothing of any visitor is in the request, so it may get kept answers ([`super::everybody`]).
/// Only an app that never writes its user down has it, for it is the same at each request: a WordPress that is warmed up ([`azrun::workers`]). Every other
/// request that has a name has one that is drawn by lot and good until it ends ([`crate::peers::ahead`]).
pub static EVERYBODY: &str = "azl.e";
/// The most connections of the app that are open at once, whether they have a database connection yet or not.
const MAX_CLIENTS: usize = 128;
/// The longest command of the app.
const MAX_COMMAND: usize = 64 * 1024 * 1024;
/// The time a client has for its sign-in.
const LOGIN_TIME: Duration = Duration::from_secs(5);
/// The most clients that have not signed in yet. They have no password, so anybody on this side of the machine may be one: they take no
/// place of a client that has, and the oldest goes when one more comes.
const MAX_WAITING: usize = 32;
/// A command longer than this takes its memory from the one budget of the site and has to come within [`LONG_TIME`].
const LONG_COMMAND: usize = 256 * 1024;
const LONG_TIME: Duration = Duration::from_secs(60);
/// The memory of all long commands of a site at one time: one of the longest and some more.
const MAX_HELD: usize = 128 * 1024 * 1024;
/// How long a connection of the app may be silent between two commands.
const SILENT_MOST: Duration = Duration::from_secs(600);
/// How long after a connection failed an app that signs in needs one that answers ([`super::everybody::line_for`]).
const DOUBT: Duration = Duration::from_secs(30);
/// The shortest time a packet of the database may take from its first byte to its last, and the time the app has to take one.
pub(super) const ANSWER_LEAST: Duration = Duration::from_secs(60);

/// How long the door waits for a database that says nothing. A statement of an upgrade or of a job may take as long as the job; whether it
/// still runs is asked meanwhile, and an app that left is noticed.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    /// How often the door looks whether the app is still there.
    pub look: Duration,
    /// How often the database is asked whether the statement still runs.
    pub ask: Duration,
    pub most: Duration,
}

impl Default for Patience {
    /// The most is the longest time that a job of a site may take.
    fn default() -> Patience {
        Patience { look: Duration::from_secs(5), ask: Duration::from_secs(60), most: Duration::from_secs(3600) }
    }
}
/// How long a database connection rests for the next connection of the app.
const REST_MOST: Duration = Duration::from_secs(30);
/// The same for the one of the regular check, which comes every 30 seconds.
const REST_FOR_CHECK: Duration = Duration::from_secs(75);
/// How long it may rest without being asked whether it still answers.
const REST_UNASKED: Duration = Duration::from_secs(5);
/// A packet of this length goes on in the next one.
pub(super) const WHOLE_PACKET: usize = 0x00FF_FFFF;
/// How many connections the database takes from everybody, and how many from the user of this site (0: no limit of his own).
static ITS_LIMITS: &str = "SELECT @@max_connections, @@max_user_connections";

const CLIENT_FOUND_ROWS: u32 = 1 << 1;
const CLIENT_CONNECT_WITH_DB: u32 = 1 << 3;
const CLIENT_IGNORE_SPACE: u32 = 1 << 8;
const CLIENT_PROTOCOL_41: u32 = 1 << 9;
const CLIENT_SECURE_CONNECTION: u32 = 1 << 15;
const CLIENT_PLUGIN_AUTH: u32 = 1 << 19;
/// LONG_PASSWORD, FOUND_ROWS, LONG_FLAG, CONNECT_WITH_DB, IGNORE_SPACE, PROTOCOL_41, TRANSACTIONS, SECURE_CONNECTION, MULTI_RESULTS,
/// PS_MULTI_RESULTS, PLUGIN_AUTH. Not offered: TLS and compression (the way is inside this machine), several statements in one text,
/// files of the client, and rows that end with an OK packet, so that both sides of the relay speak the same form.
const OFFERED: u32 = 1 | CLIENT_FOUND_ROWS | (1 << 2) | CLIENT_CONNECT_WITH_DB | CLIENT_IGNORE_SPACE | CLIENT_PROTOCOL_41 | (1 << 13) | CLIENT_SECURE_CONNECTION | (1 << 17) | (1 << 18) | CLIENT_PLUGIN_AUTH;
static NATIVE: &str = "mysql_native_password";
/// utf8mb4_general_ci.
const UTF8MB4: u8 = 45;

pub(super) const COM_QUIT: u8 = 0x01;
pub(super) const COM_INIT_DB: u8 = 0x02;
pub(super) const COM_QUERY: u8 = 0x03;
const COM_STATISTICS: u8 = 0x09;
pub(super) const COM_PING: u8 = 0x0E;
pub(super) const COM_STMT_PREPARE: u8 = 0x16;
const COM_STMT_EXECUTE: u8 = 0x17;
const COM_STMT_SEND_LONG_DATA: u8 = 0x18;
const COM_STMT_CLOSE: u8 = 0x19;
const COM_STMT_RESET: u8 = 0x1A;
const COM_STMT_FETCH: u8 = 0x1C;
const COM_RESET_CONNECTION: u8 = 0x1F;

pub(super) const SERVER_STATUS_CURSOR_EXISTS: u16 = 0x0040;

/// What the app channel counted since it was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppCounts {
    pub connections: u64,
    pub commands: u64,
    pub refused: u64,
    /// The connections of the app that got no database.
    pub failed: u64,
    /// The connections that are open now.
    pub open: usize,
}

/// The database behind the door.
pub struct Target {
    dialer: Dialer,
    /// The database takes no writes of the app either.
    read_only: bool,
    wait: Duration,
    patience: Patience,
    /// The connections, and who gets one.
    pub(super) places: Places<MySqlConn>,
    /// What the server calls itself: an app looks at it to know what it can use.
    version: Mutex<Option<String>>,
    /// A connection to the database failed since somebody looked: the owner is told soon and not at the next round.
    failed: AtomicBool,
    /// When a connection failed the last time.
    last_failure: Mutex<Option<Instant>>,
    /// Called with the text of each statement that writes.
    wrote: Box<dyn Fn(&str) + Send + Sync>,
    /// Called when somebody wrote past every proxy.
    foreign: Option<Box<dyn Fn() + Send + Sync>>,
    /// Called with the time of each command, for the counters of the site.
    took: Option<Box<dyn Fn(Duration) + Send + Sync>>,
    /// The answers that are kept for the pages.
    answers: Option<Arc<Answers>>,
    /// The questions that ended with an error and are not in the log yet.
    pub(super) troubles: Troubles,
}

/// A database connection in use; it counts until it is dropped.
pub(super) struct InUse {
    target: Arc<Target>,
    pub(super) conn: Option<MySqlConn>,
    place: Place,
}

impl Drop for InUse {
    fn drop(&mut self) {
        self.conn = None;
        self.target.places.leave(self.place);
    }
}

/// Who waits for a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asks {
    /// The app: the time that it waits is one that a person waits.
    App,
    /// The proxy itself.
    Proxy,
}

/// A connection from the pool, how many of the settings that were asked for are said to it, and whether it is known to answer: one that rested may have
/// been closed by the database meanwhile.
pub(super) struct Taken {
    pub(super) used: InUse,
    pub(super) said: usize,
    pub(super) is_sure: bool,
}

/// The name of a collation that a login names by its number, for the ones that drivers use. A connection with another one does not rest.
fn collation(charset: u8) -> Option<&'static str> {
    match charset {
        45 => Some("utf8mb4_general_ci"),
        46 => Some("utf8mb4_bin"),
        224 => Some("utf8mb4_unicode_ci"),
        246 => Some("utf8mb4_unicode_520_ci"),
        255 => Some("utf8mb4_0900_ai_ci"),
        _ => None,
    }
}

impl Target {
    #[must_use]
    pub fn new(dialer: Dialer, read_only: bool, most: usize, wait: Duration, wrote: Box<dyn Fn(&str) + Send + Sync>) -> Target {
        Target { dialer, read_only, wait, patience: Patience::default(), places: Places::new(most), version: Mutex::new(None), failed: AtomicBool::new(false), last_failure: Mutex::new(None), wrote, foreign: None, took: None, answers: None, troubles: Troubles::default() }
    }

    /// The same target, which gives the time of each command to `took`.
    #[must_use]
    pub fn counting(mut self, took: Box<dyn Fn(Duration) + Send + Sync>) -> Target {
        self.took = Some(took);
        self
    }

    /// The same target, which keeps the answers for the pages in `answers`.
    #[must_use]
    pub fn answering(mut self, answers: Arc<Answers>) -> Target {
        self.answers = Some(answers);
        self
    }

    /// The same target, which calls `foreign` when somebody wrote past every proxy: the pages of the site are old then, whatever the app is at.
    #[must_use]
    pub fn noticing(mut self, foreign: Box<dyn Fn() + Send + Sync>) -> Target {
        self.foreign = Some(foreign);
        self
    }

    /// The same target with another patience.
    #[must_use]
    pub fn patient(mut self, patience: Patience) -> Target {
        self.patience = patience;
        self
    }

    /// Whether the database still knows the connection `number`: asked on another one, because that one is silent. A server that answers and
    /// cannot say counts as yes.
    fn still_runs(&self, number: u32) -> bool {
        let login = Login { flags: 0, charset: UTF8MB4, deprecate_eof: false };
        let answer = self.dialer.dial(login).and_then(|mut conn| conn.com_query(&format!("SELECT COUNT(*) FROM information_schema.processlist WHERE id = {number}"), 1));
        match answer {
            Ok(answer) => answer.rows.first().and_then(|row| row.first()) != Some(&BindValue::Int(0)),
            // A server that answers is there, also when it refuses the sign-in (the password was changed meanwhile).
            Err(RelayError::Backend(_) | RelayError::Auth(_) | RelayError::Full(_)) => true,
            Err(RelayError::BadConfig(_) | RelayError::BadRequest(_) | RelayError::Denied { .. } | RelayError::RateLimited { .. } | RelayError::Busy { .. } | RelayError::Tls(_) | RelayError::Timeout(_) | RelayError::Io(_) | RelayError::Protocol(_)) => false,
        }
    }

    /// Waits for the next packet of an answer to the app behind `input`.
    pub(super) fn wait_for(&self, conn: &mut MySqlConn, input: &mut BufReader<&UnixStream>) -> Result<(), RelayError> {
        let started = Instant::now();
        let mut asked = started;
        while !conn.ready(self.patience.look)? {
            // Nobody waits for the answer any more: the connection ends, and its place is free.
            if has_left(input) {
                return Err(RelayError::Protocol("the app has left".to_string()));
            }
            if started.elapsed() >= self.patience.most {
                return Err(RelayError::Timeout(format!("the statement took longer than {} s", self.patience.most.as_secs())));
            }
            if asked.elapsed() >= self.patience.ask {
                if !self.still_runs(conn.number()) {
                    return Err(RelayError::Timeout("the connection to the database was lost".to_string()));
                }
                asked = Instant::now();
            }
        }
        Ok(())
    }

    /// The name of the database.
    #[must_use]
    pub fn database(&self) -> &str {
        self.dialer.database().unwrap_or("")
    }

    pub(super) fn answers(&self) -> Option<&Arc<Answers>> {
        self.answers.as_ref()
    }

    /// The time that an answer has.
    pub(super) fn time(&self) -> Duration {
        self.dialer.timeout().max(ANSWER_LEAST)
    }

    pub(super) fn wrote(&self, sql: &str) {
        (self.wrote)(sql);
    }

    /// Somebody wrote past every proxy; `texts` say which tables.
    pub(super) fn wrote_past(&self, texts: &[String]) {
        texts.iter().for_each(|text| self.wrote(text));
        if let Some(foreign) = self.foreign.as_ref().filter(|_| !texts.is_empty()) {
            foreign();
        }
    }

    pub(super) fn took(&self, time: Duration) {
        if let Some(took) = &self.took {
            took(time);
        }
    }

    /// The database went away in the middle of something.
    pub(super) fn has_failed(&self) {
        self.failed.store(true, Ordering::Relaxed);
        *self.last_failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// Whether a connection failed a moment ago. One that works says nothing about the next: a database that is full, or one of several behind one address
    /// that is down, takes some and not others.
    pub(super) fn is_in_doubt(&self) -> bool {
        self.last_failure.lock().unwrap_or_else(PoisonError::into_inner).is_some_and(|at| at.elapsed() < DOUBT)
    }

    /// Whether a connection failed since the last call.
    pub fn take_failed(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    pub(super) fn dial(&self, login: Login) -> Result<MySqlConn, RelayError> {
        // One that takes no more is there, and the connections that it has go on.
        let mut conn = self.dialer.dial(login).inspect_err(|error| if !matches!(error, RelayError::Full(_)) { self.has_failed() })?;
        *self.version.lock().unwrap_or_else(PoisonError::into_inner) = Some(conn.version().to_string());
        self.places.set_tidb(Server::of(conn.version()) == Server::TiDb);
        self.keep_read_only(&mut conn)?;
        Ok(conn)
    }

    /// What the server calls itself, asked once.
    fn version(self: &Arc<Target>) -> Result<String, RelayError> {
        if let Some(version) = self.version.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Ok(version);
        }
        let login = Login { flags: 0, charset: UTF8MB4, deprecate_eof: false };
        let mut used = self.take(login)?;
        let version = used.conn.as_ref().map(|conn| conn.version().to_string()).unwrap_or_default();
        if let Some(conn) = used.conn.take() {
            self.rest(login, conn);
        }
        Ok(version)
    }

    /// A database connection for the proxy itself: one that rested with the same login, or a new one. When all are in use it waits for one.
    pub(super) fn take(self: &Arc<Target>, login: Login) -> Result<InUse, RelayError> {
        self.take_as(login, &[], Asks::Proxy).map(|taken| taken.used)
    }

    /// As [`Target::take`], for `asks`, one that was left with these settings first.
    pub(super) fn take_as(self: &Arc<Target>, login: Login, sets: &[String], asks: Asks) -> Result<Taken, RelayError> {
        let began = Instant::now();
        let until = began + self.wait;
        let (mut turn, mut refusal) = (Turn::Last, None);
        loop {
            let Some(given) = self.places.wait(login, sets, until, turn) else { return Err(refusal.unwrap_or(RelayError::Busy { retry_after_s: 1 })) };
            // The place is free again when `used` goes.
            let mut used = InUse { target: Arc::clone(self), conn: None, place: Place::Front };
            let in_line = began.elapsed();
            let (said, is_sure, opening) = match given {
                Given::Rested(mut one) => {
                    let is_asked = one.since.elapsed() >= REST_UNASKED;
                    if is_asked && one.conn.ping().is_err() {
                        turn = Turn::First;
                        continue;
                    }
                    used.conn = Some(one.conn);
                    (one.sets.len(), is_asked, None)
                }
                Given::Open { instead } => match self.open(login, instead) {
                    Ok(conn) => {
                        used.conn = Some(conn);
                        (0, true, Some(began.elapsed().saturating_sub(in_line)))
                    }
                    // It takes no more now: another one of this site is waited for.
                    Err(why @ RelayError::Full(_)) => {
                        (turn, refusal) = (Turn::First, Some(why));
                        continue;
                    }
                    Err(why) => return Err(why),
                },
            };
            match asks {
                Asks::App => self.places.waited(in_line, opening),
                Asks::Proxy => {}
            }
            return Ok(Taken { used, said, is_sure });
        }
    }

    /// A new connection in the place of one that ended while it rested. When the database takes none now it is asked again, for as long as a page waits.
    pub(super) fn dial_again(&self, login: Login) -> Result<MySqlConn, RelayError> {
        let until = Instant::now() + self.wait;
        loop {
            match self.dial(login) {
                Err(RelayError::Full(_)) if Instant::now() < until => thread::sleep(PAUSE),
                other => return other,
            }
        }
    }

    /// Opens a connection for a place that was just taken. There are never more than there may be: `instead`, which rested longest, is made new for this
    /// login, or ends.
    fn open(&self, login: Login, instead: Option<Resting<MySqlConn>>) -> Result<MySqlConn, RelayError> {
        let renewed = instead.filter(|one| one.login == login).and_then(|mut one| self.renew(login, &mut one.conn).is_ok().then_some(one.conn));
        let how = if renewed.is_some() { Opened::Renewed } else { Opened::Dialled };
        let opened = renewed.map_or_else(|| self.dial(login), Ok);
        match &opened {
            Ok(_) => self.places.opened(how),
            Err(RelayError::Full(_)) => self.places.refused(),
            Err(_) => self.places.failed(),
        }
        opened
    }

    /// Whether a page waits for a connection that the background may have.
    pub(super) fn is_wanted(&self) -> bool {
        self.places.is_wanted()
    }

    /// How many connections ask ahead at the same time.
    pub(super) fn most_ahead(&self) -> usize {
        self.places.most_ahead()
    }

    /// Whether the server calls itself TiDB; not before the first connection. There every connection sees what another one has written as soon as that
    /// one was told so.
    pub(super) fn is_tidb(&self) -> bool {
        self.version.lock().unwrap_or_else(PoisonError::into_inner).as_deref().map(Server::of) == Some(Server::TiDb)
    }

    /// A connection for the background, when there is one that nobody waits for. It may have ended while it rested.
    pub(super) fn take_spare(self: &Arc<Target>, login: Login, sets: &[String], what: Background) -> Option<Taken> {
        let given = self.places.spare(what, login, sets)?;
        let mut used = InUse { target: Arc::clone(self), conn: None, place: Place::Behind(what) };
        match given {
            Given::Rested(one) => {
                used.conn = Some(one.conn);
                Some(Taken { used, said: one.sets.len(), is_sure: false })
            }
            Given::Open { instead } => {
                used.conn = Some(self.open(login, instead).ok()?);
                Some(Taken { used, said: 0, is_sure: true })
            }
        }
    }

    /// Puts a connection back to what it is after a login: the session is reset, which leaves the database that was chosen last and, at
    /// some servers, the character set.
    pub(super) fn renew(&self, login: Login, conn: &mut MySqlConn) -> Result<(), RelayError> {
        let collation = collation(login.charset).ok_or_else(|| RelayError::BadConfig("a character set that is not known here".to_string()))?;
        let collation = dialect::collation(conn.server(), collation).unwrap_or(collation);
        conn.reset_session()?;
        conn.select_database(self.database())?;
        conn.com_query(&format!("SET NAMES utf8mb4 COLLATE {collation}"), 1)?;
        self.keep_read_only(conn)
    }

    /// A session of the app is read only by its default, which a reset takes away. Where the server does not keep that, the user of the
    /// database has to be one who may only read; asked each time, for rights change.
    fn keep_read_only(&self, conn: &mut MySqlConn) -> Result<(), RelayError> {
        if self.read_only { conn.only_read() } else { Ok(()) }
    }

    /// Why no statement of a visitor may run with the user of this database; `None` when nothing is against it, and when nobody knows now.
    pub fn against_visitors(self: &Arc<Target>) -> Option<String> {
        if Server::of(self.version.lock().unwrap_or_else(PoisonError::into_inner).as_deref()?).keeps_read_only() {
            return None;
        }
        let login = Login { flags: 0, charset: UTF8MB4, deprecate_eof: false };
        let mut used = self.take(login).ok()?;
        let mut conn = used.conn.take()?;
        match conn.has_reading_rights() {
            Err(RelayError::BadConfig(why)) => Some(why),
            Err(_) => None,
            Ok(()) => {
                self.rest(login, conn);
                None
            }
        }
    }

    /// Keeps a connection that the app has left for the next one, as new. One that cannot be made so is closed.
    pub(super) fn rest(&self, login: Login, mut conn: MySqlConn) {
        if self.renew(login, &mut conn).is_ok() {
            self.rest_as(login, Vec::new(), conn, REST_MOST);
        }
    }

    /// Keeps a connection on which only questions were asked and `sets` were said, as it is.
    pub(super) fn rest_as(&self, login: Login, sets: Vec<String>, conn: MySqlConn, most: Duration) {
        self.places.rest(Resting { login, sets, conn, since: Instant::now(), most });
    }

    /// Closes the connections that rested too long, so that the database does not hold them for a site that nobody visits.
    pub fn tidy(&self) {
        drop(self.places.old());
    }

    /// Asks something on a connection without the settings of any page. `ask` says whether the connection is as it was.
    pub(super) fn ask_plain<T>(self: &Arc<Target>, ask: &mut dyn FnMut(&mut MySqlConn) -> Result<(T, bool), RelayError>) -> Result<T, RelayError> {
        let login = Login { flags: 0, charset: UTF8MB4, deprecate_eof: false };
        let mut used = self.take(login)?;
        let mut conn = used.conn.take().ok_or_else(|| RelayError::Io("no connection".to_string()))?;
        let (said, is_clean) = ask(&mut conn)?;
        if conn.is_dirty() {
            // A part of the answer was not read: it closes.
            drop(conn);
        } else if is_clean {
            self.rest_as(login, Vec::new(), conn, REST_FOR_CHECK);
        } else {
            self.rest(login, conn);
        }
        Ok(said)
    }

    /// Signs in to the database, or asks a connection that rests.
    ///
    /// # Errors
    ///
    /// Why the database cannot be used.
    pub fn check(self: &Arc<Target>) -> Result<(), RelayError> {
        let login = Login { flags: 0, charset: UTF8MB4, deprecate_eof: false };
        let Taken { mut used, is_sure, .. } = match self.take_as(login, &[], Asks::Proxy) {
            Ok(taken) => taken,
            // The app has every place: that says nothing against the database. It answers when it takes one more, or says why not. When it is full and the
            // app has none, the pages stand in line for nothing.
            Err(RelayError::Busy { .. }) => {
                return match self.dialer.dial(login) {
                    Ok(_) | Err(RelayError::Backend(_)) => Ok(()),
                    Err(RelayError::Full(_)) if self.places.has_any() => Ok(()),
                    Err(error) => Err(error),
                }
            }
            // A database that is full says so, and the connections that it has go on.
            Err(RelayError::Backend(_) | RelayError::Full(_)) if self.places.has_any() => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut conn = used.conn.take().ok_or_else(|| RelayError::Io("no connection".to_string()))?;
        if !is_sure {
            conn.ping()?;
        }
        if self.places.has_to_ask() {
            let number = |cell: Option<&BindValue>| match cell {
                Some(BindValue::Int(number)) => u64::try_from(*number).unwrap_or(0),
                Some(BindValue::Text(text)) => text.parse().unwrap_or(0),
                Some(BindValue::Null | BindValue::Float(_) | BindValue::Decimal(_) | BindValue::Blob(_)) | None => 0,
            };
            match conn.com_query(ITS_LIMITS, 1) {
                Ok(said) => {
                    let row = said.rows.first();
                    self.places.database_says(number(row.and_then(|row| row.first())), number(row.and_then(|row| row.get(1))));
                }
                // It has no such number.
                Err(RelayError::Backend(_)) => self.places.database_says(0, 0),
                Err(error) => return Err(error),
            }
        }
        // Nothing was set on it, so it is as new, and it rests until the next check.
        self.rest_as(login, Vec::new(), conn, REST_FOR_CHECK);
        Ok(())
    }
}

pub(super) struct Shared {
    password: Zeroizing<String>,
    /// The database, or why there is none: the app is told the reason in the words of a database error.
    target: RwLock<Result<Arc<Target>, String>>,
    open: AtomicUsize,
    /// The clients that have not signed in, the oldest first.
    waiting: Mutex<VecDeque<(u32, UnixStream)>>,
    /// The bytes of long commands that are held now.
    held: AtomicUsize,
    connections: AtomicU64,
    pub(super) commands: AtomicU64,
    pub(super) refused: AtomicU64,
    pub(super) failed: AtomicU64,
}

/// The door of one site, open until it is dropped.
pub struct Front {
    socket: PathBuf,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// The device and the number of the socket that this front made: another one in its place is not removed.
    made: door::Mark,
}

impl Front {
    /// Opens the door at `socket`, for the group `group` (the one of the app runner) when it is given.
    ///
    /// # Errors
    ///
    /// A sentence when the folder or the socket cannot be made, or another program answers there.
    pub fn open(socket: &Path, group: Option<u32>, password: Zeroizing<String>, target: Result<Arc<Target>, String>) -> Result<Front, String> {
        let (listener, made) = door::listen(socket, group)?;
        let shared = Arc::new(Shared { password, target: RwLock::new(target), open: AtomicUsize::new(0), waiting: Mutex::default(), held: AtomicUsize::new(0), connections: AtomicU64::new(0), commands: AtomicU64::new(0), refused: AtomicU64::new(0), failed: AtomicU64::new(0) });
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::Builder::new()
            .name("azl-relay-door".to_string())
            .spawn({
                let (shared, stop) = (Arc::clone(&shared), Arc::clone(&stop));
                move || crate::fault::again("the door to one database", &|| stop.load(Ordering::SeqCst), &mut || accept(&listener, &shared, &stop))
            })
            .map_err(|error| format!("no thread for the relay: {error}"))?;
        Ok(Front { socket: socket.to_path_buf(), shared, stop, thread: Some(thread), made })
    }

    /// The password for the app, as it was when the door was opened: an app that runs knows this one.
    pub(super) fn password(&self) -> &str {
        &self.shared.password
    }

    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Puts another database behind the door. The connections that are open keep the one they have; the next ones get the new one.
    pub fn set_target(&self, target: Result<Arc<Target>, String>) {
        *self.shared.target.write().unwrap_or_else(PoisonError::into_inner) = target;
    }

    /// The database behind the door, or why there is none.
    ///
    /// # Errors
    ///
    /// The reason that the app is told.
    pub fn target(&self) -> Result<Arc<Target>, String> {
        self.shared.target.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    #[must_use]
    pub fn counts(&self) -> AppCounts {
        let of = |count: &AtomicU64| count.load(Ordering::Relaxed);
        AppCounts { connections: of(&self.shared.connections), commands: of(&self.shared.commands), refused: of(&self.shared.refused), failed: of(&self.shared.failed), open: self.shared.open.load(Ordering::Relaxed) }
    }

    /// Whether the socket is still the one that this front made (a person, or a clean-up of the folder, may have taken it).
    #[must_use]
    pub fn in_place(&self) -> bool {
        door::is_there(&self.socket, self.made)
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the thread that waits in `accept`.
        let ours = self.in_place();
        if ours {
            let _ = UnixStream::connect(&self.socket);
            let _ = fs::remove_file(&self.socket);
        }
        if let Some(thread) = self.thread.take().filter(|_| ours) {
            let _ = thread.join();
        }
    }
}

/// The place of one client that has signed in.
struct Open<'a>(&'a Shared);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Shared {
    /// A question of the app got no answer: a page that is made now may lack a part, whatever name the app came under.
    fn missed(&self) {
        if let Some(answers) = self.target.read().unwrap_or_else(PoisonError::into_inner).as_ref().ok().and_then(|target| target.answers.as_ref()) {
            answers.miss();
        }
    }

    /// Notes a client that has not signed in; the oldest one goes when there are too many.
    fn wait(&self, number: u32, stream: &UnixStream) -> io::Result<()> {
        let stream = stream.try_clone()?;
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.push_back((number, stream));
        if waiting.len() > MAX_WAITING {
            if let Some((_, oldest)) = waiting.pop_front() {
                let _ = oldest.shutdown(std::net::Shutdown::Both);
            }
        }
        Ok(())
    }

    /// The client signed in, or left.
    fn waited(&self, number: u32) {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).retain(|(one, _)| *one != number);
    }

    /// The place of a client that signed in; `None` when all are taken.
    fn enter(&self) -> Option<Open<'_>> {
        let open = Open(self);
        (self.open.fetch_add(1, Ordering::SeqCst) < MAX_CLIENTS).then_some(open)
    }
}

/// The memory of one long command; it goes back when the command is done.
pub(super) struct Held<'a> {
    shared: &'a Shared,
    bytes: usize,
}

impl<'a> Held<'a> {
    pub(super) fn of(shared: &'a Shared) -> Held<'a> {
        Held { shared, bytes: 0 }
    }

    /// Takes `bytes` more; false when the site holds too much already.
    fn take(&mut self, bytes: usize) -> bool {
        let fits = self.shared.held.fetch_add(bytes, Ordering::SeqCst).saturating_add(bytes) <= MAX_HELD;
        self.bytes += bytes;
        fits
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.shared.held.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

fn accept(listener: &UnixListener, shared: &Arc<Shared>, stop: &AtomicBool) {
    let mut number = 0u32;
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        number = number.wrapping_add(1);
        if shared.wait(number, &stream).is_err() {
            continue;
        }
        shared.connections.fetch_add(1, Ordering::Relaxed);
        let own = Arc::clone(shared);
        let started = thread::Builder::new().name("azl-relay-app".to_string()).spawn(move || {
            // A client that goes away in the middle ends its thread, and nothing is left to say to it.
            crate::fault::hold(&azlin_contain::Wall::new(), "one connection to a database", || drop(serve(&stream, &own, number)));
            own.waited(number);
        });
        if started.is_err() {
            shared.waited(number);
        }
    }
}

pub(super) fn frame(seq: u8, payload: &[u8]) -> Vec<u8> {
    let size = u32::try_from(payload.len()).unwrap_or(0).to_le_bytes();
    let mut out = Vec::with_capacity(payload.len() + 4);
    out.extend_from_slice(&[size[0], size[1], size[2], seq]);
    out.extend_from_slice(payload);
    out
}

/// An error in the form of the protocol: the number, the five characters of the SQL state, the sentence.
pub(super) fn error_packet(code: u16, state: &str, text: &str) -> Vec<u8> {
    let mut out = vec![0xFF];
    out.extend_from_slice(&code.to_le_bytes());
    out.push(b'#');
    out.extend_from_slice(state.as_bytes());
    out.extend(text.bytes().take(500));
    out
}

pub(super) fn ok_packet() -> Vec<u8> {
    vec![0x00, 0, 0, 2, 0, 0, 0]
}

/// Reads one message of the client (its parts put together) and the number of its last packet. `None` is the end of the connection.
fn read_message(input: &mut impl Read, most: usize) -> io::Result<Option<(u8, Vec<u8>)>> {
    Ok(read_with(input, most, &mut |_| Ok(true))?.map(|(seq, message)| (seq, message.unwrap_or_default())))
}

/// [`read_message`], which asks `room` before the bytes of a packet that make the message a long one. When there is none, the message is
/// read to its end and thrown away, and its first byte, the command, stands in its place.
fn read_with(input: &mut impl Read, most: usize, room: &mut dyn FnMut(usize) -> io::Result<bool>) -> io::Result<Option<(u8, Result<Vec<u8>, u8>)>> {
    let mut out = Vec::new();
    let mut thrown: Option<u8> = None;
    loop {
        let mut head = [0u8; 4];
        match input.read(&mut head[..1])? {
            0 if out.is_empty() && thrown.is_none() => return Ok(None),
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            _ => {}
        }
        input.read_exact(&mut head[1..])?;
        let mut len = usize::from(head[0]) | (usize::from(head[1]) << 8) | (usize::from(head[2]) << 16);
        let whole = len == WHOLE_PACKET;
        if out.len() + len > most {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "too long"));
        }
        if thrown.is_none() && out.len() + len > LONG_COMMAND && !room(len)? {
            let mut command = [0u8];
            if out.is_empty() {
                input.read_exact(&mut command)?;
                len -= 1;
            }
            thrown = Some(out.first().copied().unwrap_or(command[0]));
            out = Vec::new();
        }
        // The length is the word of the client: memory is taken as the bytes come.
        let mut part = input.take(len as u64);
        let read = if thrown.is_some() { io::copy(&mut part, &mut io::sink())? } else { part.read_to_end(&mut out)? as u64 };
        if read != len as u64 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if !whole {
            return Ok(Some((head[3], thrown.map_or(Ok(out), Err))));
        }
    }
}

/// What a client says at its sign-in.
#[derive(Debug, PartialEq, Eq)]
struct Hello {
    flags: u32,
    charset: u8,
    user: String,
    auth: Vec<u8>,
    database: Option<String>,
    plugin: Option<String>,
}

/// Reads the answer to the greeting; `None` for bytes that are none.
fn parse_hello(bytes: &[u8]) -> Option<Hello> {
    let flags = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
    if flags & CLIENT_PROTOCOL_41 == 0 || flags & CLIENT_SECURE_CONNECTION == 0 {
        return None;
    }
    let charset = *bytes.get(8)?;
    let mut at = 32;
    let user = read_nul_text(bytes, &mut at)?;
    let len = usize::from(*bytes.get(at)?);
    let auth = bytes.get(at + 1..at + 1 + len)?.to_vec();
    at += 1 + len;
    let database = if flags & CLIENT_CONNECT_WITH_DB != 0 { Some(read_nul_text(bytes, &mut at)?).filter(|name| !name.is_empty()) } else { None };
    let plugin = if flags & CLIENT_PLUGIN_AUTH != 0 { read_nul_text(bytes, &mut at) } else { None };
    Some(Hello { flags, charset, user, auth, database, plugin })
}

fn greeting(version: &str, number: u32, salt: &[u8; 20]) -> Vec<u8> {
    let caps = OFFERED.to_le_bytes();
    let mut out = vec![10];
    out.extend_from_slice(version.as_bytes());
    out.push(0);
    out.extend_from_slice(&number.to_le_bytes());
    out.extend_from_slice(&salt[..8]);
    out.push(0);
    out.extend_from_slice(&caps[..2]);
    out.push(UTF8MB4);
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&caps[2..]);
    out.push(21);
    out.extend_from_slice(&[0u8; 10]);
    out.extend_from_slice(&salt[8..]);
    out.push(0);
    out.extend_from_slice(NATIVE.as_bytes());
    out.push(0);
    out
}

/// Bytes that no client can guess and that hold no zero (a client reads the salt as text).
fn salt() -> io::Result<[u8; 20]> {
    let mut salt = [0u8; 20];
    OsRng.fill(&mut salt).map_err(|_| io::Error::other("no random bytes"))?;
    for byte in &mut salt {
        *byte = *byte % 94 + 33;
    }
    Ok(salt)
}

/// Why the app gets no database, as an error packet. The sentence is for the owner of the site: he finds it in the log of the app.
fn no_database(error: &RelayError) -> Vec<u8> {
    match error {
        RelayError::Busy { .. } => error_packet(1040, "08004", "Too many connections: every connection of the relay to the database is in use"),
        RelayError::Full(_) => error_packet(1040, "08004", "Too many connections: the database takes no more, and none of this site came free"),
        other => error_packet(1105, "HY000", &format!("the relay of this site has no database: {other}")),
    }
}

fn serve(stream: &UnixStream, shared: &Arc<Shared>, number: u32) -> io::Result<()> {
    stream.set_read_timeout(Some(LOGIN_TIME))?;
    stream.set_write_timeout(Some(ANSWER_LEAST))?;
    let mut input = BufReader::with_capacity(16 * 1024, stream);
    let mut out = BufWriter::with_capacity(32 * 1024, stream);
    let send = |out: &mut BufWriter<&UnixStream>, seq: u8, payload: &[u8]| out.write_all(&frame(seq, payload)).and_then(|()| out.flush());
    let failed = |error: &RelayError| {
        shared.failed.fetch_add(1, Ordering::Relaxed);
        shared.missed();
        no_database(error)
    };
    let target = shared.target.read().unwrap_or_else(PoisonError::into_inner).clone().map_err(RelayError::BadConfig);
    let version = target.as_ref().map_err(RelayError::clone).and_then(Target::version);
    let (target, version) = match (target, version) {
        (Ok(target), Ok(version)) => (target, version),
        (Err(error), _) | (_, Err(error)) => return send(&mut out, 0, &failed(&error)),
    };
    let salt = salt()?;
    send(&mut out, 0, &greeting(&version, number, &salt))?;
    let Some((mut seq, hello)) = read_message(&mut input, 64 * 1024)? else { return Ok(()) };
    let Some(mut hello) = parse_hello(&hello) else {
        return send(&mut out, seq.wrapping_add(1), &error_packet(1043, "08S01", "Bad handshake"));
    };
    if hello.plugin.as_deref().is_some_and(|plugin| plugin != NATIVE) {
        // A client that begins with another plugin (caching_sha2_password in newer ones) is asked for this one.
        let mut switch = vec![0xFE];
        switch.extend_from_slice(NATIVE.as_bytes());
        switch.push(0);
        switch.extend_from_slice(&salt);
        switch.push(0);
        send(&mut out, seq.wrapping_add(1), &switch)?;
        let Some((next, auth)) = read_message(&mut input, 1024)? else { return Ok(()) };
        (seq, hello.auth) = (next, auth);
    }
    seq = seq.wrapping_add(1);
    let known = ct_eq(&native_scramble(shared.password.as_bytes(), &salt), &hello.auth);
    // `azl.NAME`: a request that has a name.
    let named = hello.user.strip_prefix(APP_USER).and_then(|rest| rest.strip_prefix('.')).filter(|_| hello.user != EVERYBODY);
    if !known || (hello.user != APP_USER && hello.user != EVERYBODY && named.is_none()) || shared.password.is_empty() {
        shared.refused.fetch_add(1, Ordering::Relaxed);
        return send(&mut out, seq, &error_packet(1045, "28000", "Access denied: the app signs in with the user and the password that its runner gives it"));
    }
    if hello.database.as_deref().is_some_and(|name| name != target.database()) {
        return send(&mut out, seq, &error_packet(1044, "42000", "Access denied: this site has one database, and it has another name"));
    }
    shared.waited(number);
    let Some(_place) = shared.enter() else {
        shared.failed.fetch_add(1, Ordering::Relaxed);
        shared.missed();
        target.troubles.note(Way::App, SIGN_IN, Fault::NoAnswer("AZ_TOO_MANY_CONNECTIONS"));
        return send(&mut out, seq, &error_packet(1040, "08004", "Too many connections"));
    };
    let login = Login { flags: hello.flags & (CLIENT_FOUND_ROWS | CLIENT_IGNORE_SPACE), charset: hello.charset, deprecate_eof: false };
    // A name that nobody knows is the one of a request that is over, or one that the app wrote down then: its questions are asked like any other.
    let connected = named.zip(target.answers.as_ref()).and_then(|(id, answers)| answers.ahead.connect(id));
    let everybody = target.answers.as_ref().filter(|_| hello.user == EVERYBODY).map(|_| Reader::Everybody);
    if let Some(reader) = connected.as_ref().map(|connected| connected.reader().clone()).or(everybody) {
        let line = match super::everybody::line_for(&target, login, &reader) {
            Ok(line) => line,
            Err(error) => {
                target.troubles.note(Way::from(&reader), SIGN_IN, Fault::from(&error));
                return send(&mut out, seq, &failed(&error));
            }
        };
        send(&mut out, seq, &ok_packet())?;
        stream.set_read_timeout(Some(SILENT_MOST))?;
        return super::everybody::serve(&mut input, &mut out, &target, login, (shared, stream, connected.as_ref()), &reader, line);
    }
    let mut used = match target.take_as(login, &[], Asks::App) {
        Ok(taken) => taken.used,
        Err(error) => {
            target.troubles.note(Way::App, SIGN_IN, Fault::from(&error));
            return send(&mut out, seq, &failed(&error));
        }
    };
    send(&mut out, seq, &ok_packet())?;
    stream.set_read_timeout(Some(SILENT_MOST))?;
    let Some(conn) = used.conn.as_mut() else { return Ok(()) };
    let clean = matches!(commands(&mut input, &mut out, conn, &target, login, (shared, stream), None), Ok(Parted::Between));
    // The app is gone; its place is free once the connection is reset.
    if let Some(conn) = used.conn.take().filter(|conn| clean && !conn.is_dirty()) {
        target.rest(login, conn);
    }
    Ok(())
}

/// The writes of one connection that are remembered by their text.
const MAX_PREPARED_WRITES: usize = 64;

/// Whether the app closed its connection. It is silent while it waits for an answer, so a byte that comes is kept for later.
fn has_left(input: &mut BufReader<&UnixStream>) -> bool {
    let stream = *input.get_ref();
    if stream.set_read_timeout(Some(Duration::from_millis(1))).is_err() {
        return true;
    }
    let left = matches!(input.fill_buf(), Ok([]));
    stream.set_read_timeout(Some(SILENT_MOST)).is_err() || left
}

/// What came from the app.
pub(super) enum Command {
    /// The number of its last packet, and its bytes.
    Is(u8, Vec<u8>),
    /// It was refused, and the app was told.
    Refused,
    /// The app left between two commands.
    Left,
    /// None came for [`SILENT_MOST`].
    Silent,
    /// The app would take the answer to this one for the answer to its next.
    Lost,
}

/// Reads the next command. A long one takes its memory from `held`.
pub(super) fn next_command(input: &mut BufReader<&UnixStream>, out: &mut BufWriter<&UnixStream>, (shared, stream): (&Shared, &UnixStream), held: &mut Held<'_>) -> io::Result<Command> {
    if input.fill_buf().is_err_and(|error| matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)) {
        return Ok(Command::Silent);
    }
    let found = read_with(input, MAX_COMMAND, &mut |bytes| {
        // Until the next command nobody waits ten minutes for the rest of this one.
        stream.set_read_timeout(Some(LONG_TIME))?;
        Ok(held.take(bytes))
    });
    if held.bytes > 0 {
        stream.set_read_timeout(Some(SILENT_MOST))?;
    }
    match found {
        Ok(Some((last, Ok(message)))) => Ok(Command::Is(last, message)),
        Ok(Some((last, Err(command)))) => {
            shared.refused.fetch_add(1, Ordering::Relaxed);
            // This one has no answer in the protocol: the app would read an error as the answer to its next command, and stay one behind.
            if command == COM_STMT_SEND_LONG_DATA {
                return Ok(Command::Lost);
            }
            out.write_all(&frame(last.wrapping_add(1), &error_packet(1041, "HY000", "Out of memory: other long commands of this site are on their way, try again")))?;
            out.flush()?;
            Ok(Command::Refused)
        }
        Ok(None) => Ok(Command::Left),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            out.write_all(&frame(1, &error_packet(1153, "08S01", "Got a packet bigger than 'max_allowed_packet' bytes")))?;
            out.flush()?;
            Ok(Command::Left)
        }
        Err(error) => Err(error),
    }
}

/// What a line of the log says of a statement that was prepared before, and of the sign-in of the app.
static PREPARED: &[u8] = b"EXECUTE";
static SIGN_IN: &[u8] = b"CONNECT";

/// What a line of the log says of a command: only these two have a text of the app.
pub(super) fn words_of(message: &[u8]) -> &[u8] {
    match message {
        [COM_QUERY | COM_STMT_PREPARE, text @ ..] => text,
        _ => PREPARED,
    }
}

/// A command that began elsewhere, on a connection that was used before.
pub(super) struct Begun {
    /// The number of its last packet.
    pub last: u8,
    pub message: Vec<u8>,
    /// What the translator knows of the statement before.
    pub words: Translator,
    /// When the transaction began that runs.
    pub within: Option<Instant>,
    pub way: Way,
}

/// How an app left a connection.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Parted {
    /// Between two commands, so that the connection to the database can rest.
    Between,
    /// In the middle of one, or the database did.
    Within,
    /// It said nothing for [`SILENT_MOST`].
    Silent,
}

/// Takes commands until the app leaves, `begun` before all others.
pub(super) fn commands(input: &mut BufReader<&UnixStream>, out: &mut BufWriter<&UnixStream>, conn: &mut MySqlConn, target: &Target, login: Login, (shared, stream): (&Shared, &UnixStream), mut begun: Option<Begun>) -> io::Result<Parted> {
    // One that is begun may have settings already, which a new connection would lack.
    let mut first = begun.is_none();
    let way = begun.as_ref().map_or(Way::App, |begun| begun.way);
    // The writes this app prepared: one that runs again changes its tables again, and names only its number.
    let mut prepared: Vec<String> = Vec::new();
    let mut words = begun.as_mut().map_or_else(|| Translator::new(conn.server()), |begun| std::mem::take(&mut begun.words));
    // What this app wrote since its last `COMMIT`. What it did before it came here is not known.
    let mut unseen = begun.as_ref().map_or(Unseen::Nothing, |begun| Unseen::Since(begun.within.unwrap_or_else(Instant::now)));
    loop {
        let mut held = Held::of(shared);
        let (last, message) = match begun.take() {
            Some(begun) => (begun.last, begun.message),
            None => match next_command(input, out, (shared, stream), &mut held)? {
                Command::Is(last, message) => (last, message),
                Command::Refused => continue,
                Command::Left => return Ok(Parted::Between),
                Command::Silent => return Ok(Parted::Silent),
                Command::Lost => return Ok(Parted::Within),
            },
        };
        // An answer goes on from the number of the last packet of the command: a long one has several.
        let reply = last.wrapping_add(1);
        shared.commands.fetch_add(1, Ordering::Relaxed);
        let command = message.first().copied().unwrap_or(0);
        let refusal = match command {
            COM_QUIT => return Ok(Parted::Between),
            COM_QUERY | COM_STMT_PREPARE => refused(&message[1..], target, conn.server()).or_else(|| resets(&message[1..], target, &mut words, conn)).map(|what| {
                target.troubles.note(way, &message[1..], Fault::NotRun(what));
                error_packet(1142, "42000", &format!("{what} is not run for an app of this site"))
            }),
            COM_INIT_DB if message[1..] != *target.database().as_bytes() => Some(error_packet(1044, "42000", "Access denied: this site has one database, and it has another name")),
            COM_INIT_DB | COM_STATISTICS | COM_PING | COM_STMT_EXECUTE | COM_STMT_SEND_LONG_DATA | COM_STMT_CLOSE | COM_STMT_RESET | COM_STMT_FETCH | COM_RESET_CONNECTION => None,
            _ => Some(error_packet(1047, "08S01", "Unknown command: the relay of this site does not pass it on")),
        };
        if let Some(refusal) = refusal {
            shared.refused.fetch_add(1, Ordering::Relaxed);
            out.write_all(&frame(reply, &refusal))?;
            out.flush()?;
            continue;
        }
        let writes = matches!(command, COM_QUERY | COM_STMT_PREPARE).then(|| String::from_utf8_lossy(&message[1..message.len().min(LONGEST_TEXT + 1)]).into_owned()).filter(|text| Kind::guess(text) == Kind::Write || ends_silently(text));
        // A transaction that begins ends the one before it without a word.
        let (writes, now) = unseen.after(command, writes, !prepared.is_empty());
        unseen = now;
        match (command, &writes) {
            (COM_STMT_PREPARE, Some(text)) if prepared.len() < MAX_PREPARED_WRITES => prepared.push(text.clone()),
            // More than anybody prepares: an empty text names no table, and every answer goes.
            (COM_STMT_PREPARE, Some(_)) => prepared = vec![String::new()],
            (COM_RESET_CONNECTION, _) => prepared.clear(),
            _ => {}
        }
        let wrote = || {
            let again = prepared.iter().filter(|_| command == COM_STMT_EXECUTE);
            writes.iter().chain(again).for_each(|text| (target.wrote)(text));
        };
        // What the statement does was looked at in the words of the app; the server gets it in its own.
        let said = match command {
            COM_QUERY | COM_STMT_PREPARE => words.translate(&message[1..], command == COM_QUERY, &mut || reading(conn)),
            COM_STMT_EXECUTE | COM_RESET_CONNECTION => {
                words.forget();
                None
            }
            _ => None,
        };
        let message = said.map_or(message, |text| [&[command][..], text.as_bytes()].concat());
        wrote();
        let started = Instant::now();
        let time = target.time();
        conn.begin(time, usize::MAX);
        let mut passed = conn.write_packet(0, &message).map_err(Passed::from).and_then(|_| pass_answer(conn, command, time, out, &mut |conn| target.wait_for(conn, input)));
        // The connection rested and the database closed it meanwhile (it was started again): nothing was set on it yet, so the first
        // command goes to a new one. Never one that writes: it may have run.
        if std::mem::take(&mut first) && writes.is_none() && matches!(passed, Err(Passed::Nothing(RelayError::Io(_)))) {
            if let Ok(fresh) = target.dial_again(login) {
                *conn = fresh;
                conn.begin(time, usize::MAX);
                passed = conn.write_packet(0, &message).map_err(Passed::from).and_then(|_| pass_answer(conn, command, time, out, &mut |conn| target.wait_for(conn, input)));
            }
        }
        target.took(started.elapsed());
        let asked = words_of(&message);
        if let Ok(Ended::With(fault)) = &passed {
            target.troubles.note(way, asked, fault.clone());
        }
        if let Err(error) = passed {
            target.troubles.note(way, asked, Fault::from(&error));
            // The database went away, or said something that is no answer: the app gets the error that its driver knows as "connect again".
            // It is sent only when nothing of an answer was, else the app would read it as a row.
            shared.failed.fetch_add(1, Ordering::Relaxed);
            target.has_failed();
            shared.missed();
            // The answer is lost, and the write may be done.
            wrote();
            if let Passed::Nothing(why) = error {
                out.write_all(&frame(reply, &error_packet(2006, "HY000", &format!("MySQL server has gone away: {why}"))))?;
                out.flush()?;
            }
            return Ok(Parted::Within);
        }
        // Before the app knows that it is done: what it asks next is asked after the write.
        wrote();
        out.flush()?;
        if command == COM_RESET_CONNECTION && target.keep_read_only(conn).is_err() {
            return Ok(Parted::Within);
        }
    }
}

/// What an app wrote that others may not see yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unseen {
    Nothing,
    /// The first write was then.
    Since(Instant),
}

impl Unseen {
    /// What `command` makes of it, and the text to tell: the one of the app, or the end of a transaction. `text` is the one of the app when it may
    /// write, and `has_prepared` says that it prepared one that does.
    fn after(self, command: u8, text: Option<String>, has_prepared: bool) -> (Option<String>, Unseen) {
        let more = match self {
            Unseen::Nothing => Unseen::Since(Instant::now()),
            Unseen::Since(_) => self,
        };
        match (command, &text) {
            // It names only its number: it may be the write.
            (COM_STMT_EXECUTE, _) if has_prepared => (text, more),
            (COM_RESET_CONNECTION, _) => (text, Unseen::Nothing),
            (COM_QUERY, Some(said)) => match (effect::before(said), self) {
                (Before::Ends, Unseen::Since(first)) => (Some(effect::end_of(first.elapsed()).to_string()), Unseen::Nothing),
                (Before::Grows, _) => (text, more),
                (Before::Ends, Unseen::Nothing) | (Before::Stays, _) => (text, self),
            },
            _ => (text, self),
        }
    }
}

/// How the session reads a text; `None` when it does not say.
pub(super) fn reading(conn: &mut MySqlConn) -> Option<Reading> {
    let said = dialect::lines(&conn.com_query(dialect::READING, 1).ok()?.rows).ok()?;
    Some(Reading::of(said.first()?, said.get(1)?))
}

/// How an answer that did not pass ended.
pub(super) enum Passed {
    /// Nothing of it was sent to the app.
    Nothing(RelayError),
    /// Some of it was, or the app is gone.
    Cut,
}

impl From<&Passed> for Fault {
    fn from(passed: &Passed) -> Fault {
        match passed {
            Passed::Nothing(why) => Fault::from(why),
            Passed::Cut => Fault::Cut,
        }
    }
}

/// How an answer that passed whole ended.
pub(super) enum Ended {
    Well,
    /// With an error of the database, which the app has.
    With(Fault),
}

impl From<RelayError> for Passed {
    fn from(error: RelayError) -> Passed {
        Passed::Nothing(error)
    }
}

/// Sends the answer to `command` on to the app, packet by packet, and leaves the connection ready for the next command. `wait` waits for a
/// packet, which then has to come within `time`.
pub(super) fn pass_answer(conn: &mut MySqlConn, command: u8, time: Duration, out: &mut impl Write, wait: &mut dyn FnMut(&mut MySqlConn) -> Result<(), RelayError>) -> Result<Ended, Passed> {
    let mut fault = None;
    let mut sent = false;
    let mut next = |conn: &mut MySqlConn, sent: &mut bool| -> Result<Vec<u8>, Passed> {
        let lost = |sent: bool, error: RelayError| if sent { Passed::Cut } else { Passed::Nothing(error) };
        let mut first: Option<Vec<u8>> = None;
        loop {
            wait(conn).map_err(|error| lost(*sent, error))?;
            conn.extend(time);
            let (len, seq) = conn.read_header().map_err(|error| lost(*sent, error))?;
            let mut part = vec![0u8; len];
            conn.read_full(&mut part).map_err(|error| lost(*sent, error))?;
            let size = u32::try_from(len).unwrap_or(0).to_le_bytes();
            out.write_all(&[size[0], size[1], size[2], seq]).and_then(|()| out.write_all(&part)).map_err(|_| Passed::Cut)?;
            *sent = true;
            let whole = first.get_or_insert(part);
            if len < WHOLE_PACKET {
                return Ok(std::mem::take(whole));
            }
        }
    };
    match command {
        COM_STMT_CLOSE | COM_STMT_SEND_LONG_DATA => {}
        COM_STMT_PREPARE => {
            let head = next(conn, &mut sent)?;
            fault = Fault::in_packet(&head);
            if head.first() == Some(&0) && head.len() >= 9 {
                let count = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
                for definitions in [count(7), count(5)].into_iter().filter(|count| *count > 0) {
                    // The definitions, then the packet that ends them.
                    for _ in 0..=definitions {
                        next(conn, &mut sent)?;
                    }
                }
            }
        }
        COM_STMT_FETCH => while end_of_rows(&next(conn, &mut sent)?).is_none() {},
        COM_QUERY | COM_STMT_EXECUTE => loop {
            let head = next(conn, &mut sent)?;
            let status = match head.first() {
                Some(0xFF) => {
                    fault = Fault::in_packet(&head);
                    break;
                }
                Some(0x00) => ok_status(&head),
                // The database asks the client for a file: this was never offered, and nobody answers it.
                Some(0xFB) | None => return Err(Passed::Cut),
                Some(_) => {
                    let mut at = 0;
                    let columns = lenenc(&head, &mut at).filter(|count| (1..=4096).contains(count)).ok_or(Passed::Cut)?;
                    for _ in 0..columns {
                        next(conn, &mut sent)?;
                    }
                    let end = next(conn, &mut sent)?;
                    match end_of_rows(&end) {
                        // Rows that wait in a cursor come with COM_STMT_FETCH.
                        Some(Some(status)) if status & SERVER_STATUS_CURSOR_EXISTS != 0 => 0,
                        Some(None) => {
                            fault = Fault::in_packet(&end);
                            break;
                        }
                        None => return Err(Passed::Cut),
                        Some(Some(_)) => loop {
                            let last = next(conn, &mut sent)?;
                            if let Some(end) = end_of_rows(&last) {
                                fault = Fault::in_packet(&last).filter(|_| end.is_none());
                                break end.unwrap_or(0);
                            }
                        },
                    }
                }
            };
            if status & SERVER_MORE_RESULTS_EXISTS == 0 {
                break;
            }
        },
        // One packet: an OK, an error, or the text of the statistics.
        _ => {
            next(conn, &mut sent)?;
        }
    }
    conn.clean();
    Ok(fault.map_or(Ended::Well, Ended::With))
}

/// Whether a packet ends the rows: with the status of the server, or with `None` for an error.
pub(super) fn end_of_rows(packet: &[u8]) -> Option<Option<u16>> {
    match packet.first() {
        Some(0xFE) if packet.len() == 5 => Some(Some(u16::from_le_bytes([packet[3], packet[4]]))),
        Some(0xFF) => Some(None),
        _ => None,
    }
}

fn ok_status(packet: &[u8]) -> u16 {
    let mut at = 1;
    let read = lenenc(packet, &mut at).and_then(|_| lenenc(packet, &mut at)).and_then(|_| Some(u16::from_le_bytes([*packet.get(at)?, *packet.get(at + 1)?])));
    read.unwrap_or(0)
}

/// What a statement of the app would do outside its own database: files of the database server, accounts and rights, the server itself.
/// `None` for everything else. Strings, names in quotes and comments are skipped; a comment that the server runs (`/*! ... */`) is read.
pub(super) fn refused(sql: &[u8], target: &Target, server: Server) -> Option<&'static str> {
    static FIRST: [(&str, &str); 8] = [("GRANT", "GRANT"), ("REVOKE", "REVOKE"), ("SHUTDOWN", "SHUTDOWN"), ("INSTALL", "INSTALL"), ("UNINSTALL", "UNINSTALL"), ("RESET", "RESET"), ("PURGE", "PURGE"), ("CHANGE", "CHANGE")];
    let mut words = Words { sql, at: 0, server };
    let first = words.next()?;
    if is(first, "USE") && !names_only(&sql[words.at..], target.database()) {
        return Some("USE of another database");
    }
    if let Some((_, what)) = FIRST.iter().find(|(word, _)| is(first, word)) {
        return Some(what);
    }
    let mut before = first;
    let mut place = 0usize;
    let accounts = ["CREATE", "DROP", "ALTER", "RENAME", "SET"].iter().any(|word| is(first, word));
    for word in words {
        place += 1;
        if is(before, "INTO") && (is(word, "OUTFILE") || is(word, "DUMPFILE")) {
            return Some("INTO OUTFILE");
        }
        if is(before, "LOAD") && (is(word, "DATA") || is(word, "XML")) && place == 1 {
            return Some("LOAD DATA");
        }
        if is(word, "LOAD_FILE") {
            return Some("LOAD_FILE");
        }
        if accounts && place <= 3 && ["USER", "ROLE", "GLOBAL", "PASSWORD"].iter().any(|kind| is(word, kind)) && is_account_place(before) {
            return Some("a change of accounts or of the server");
        }
        before = word;
    }
    None
}

/// What a statement would change of the session that has to stay: `READ ONLY`, for a site that is set to it, and at TiDB that one text is one
/// statement. A server lets every session change both. The wall is a user who may only read; this is the sign in front of it.
///
/// The names count in every spelling, so the text is read as the session reads it. A text that could name one and that nobody can read for
/// sure is refused: one that is no UTF-8, one whose session does not say how it reads, and one with a comment that only some versions of a
/// server run. A text that is made while it runs (`PREPARE ... FROM`, `EXECUTE IMMEDIATE`) can name anything.
fn resets(sql: &[u8], target: &Target, words: &mut Translator, conn: &mut MySqlConn) -> Option<&'static str> {
    static OPENS: &str = "a write to a database that is read only here";
    static SEVERAL: &str = "a change of the mode of texts";
    let tidb = conn.server() == Server::TiDb && dialect::has(sql, "MULTI_STATEMENT");
    let names = ["READ_ONLY", "WRITE", "PREPARE", "EXECUTE"].iter().any(|word| dialect::has(sql, word)) || (!sql.is_ascii() && dialect::has(sql, "SET"));
    let opens = target.read_only && names;
    if !opens && !tidb {
        return None;
    }
    let unsure = Some(if opens { OPENS } else { SEVERAL });
    if dialect::has(sql, "/*!") || dialect::has(sql, "/*M!") {
        return unsure;
    }
    let Some(placed) = std::str::from_utf8(sql).ok().and_then(|text| words.placed(text, &mut || reading(conn))) else { return unsure };
    let mut before = None;
    for (token, _) in &placed {
        let named = |name: &str| matches!(token, Token::Word { text, .. } if dialect::names(text, name));
        if opens && (named("TRANSACTION_READ_ONLY") || named("TX_READ_ONLY") || token.is(&["PREPARE", "EXECUTE"]) || (before == Some("READ") && token.is(&["WRITE"]))) {
            return Some(OPENS);
        }
        if tidb && named("TIDB_MULTI_STATEMENT_MODE") {
            return Some(SEVERAL);
        }
        before = token.word();
    }
    None
}

/// Whether the word before is one after which `USER` or `ROLE` names a kind of thing and not a column or a table.
fn is_account_place(before: &[u8]) -> bool {
    ["CREATE", "DROP", "ALTER", "RENAME", "REPLACE", "SET", "DEFAULT"].iter().any(|word| is(before, word))
}

/// Whether what follows `USE` is the name `database` and nothing else.
fn names_only(rest: &[u8], database: &str) -> bool {
    let name = String::from_utf8_lossy(rest);
    let name = name.trim().trim_end_matches(';').trim_end();
    name.strip_prefix('`').and_then(|name| name.strip_suffix('`')).unwrap_or(name) == database
}

fn is(word: &[u8], other: &str) -> bool {
    word.eq_ignore_ascii_case(other.as_bytes())
}

/// The words of a text, without strings, comments, variables of the session (`@x`) and quoted names, but with the quoted name of a function:
/// built-in ones run in backticks too.
struct Words<'a> {
    sql: &'a [u8],
    at: usize,
    server: Server,
}

/// The length of a number with a point or an exponent at the start of `text`; 0 when there is none (`1abc` is a name).
fn number_len(text: &[u8]) -> usize {
    let digits = |from: usize| text[from..].iter().position(|byte| !byte.is_ascii_digit()).map_or(text.len(), |len| from + len);
    let mut at = digits(0);
    let mut number = false;
    if text.get(at) == Some(&b'.') {
        (at, number) = (digits(at + 1), true);
    }
    if matches!(text.get(at), Some(b'e' | b'E')) && text.get(at + 1).is_some_and(|next| next.is_ascii_digit() || matches!(next, b'+' | b'-')) {
        (at, number) = (digits(at + 2), true);
    }
    if number { at } else { 0 }
}

impl<'a> Iterator for Words<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80;
        while let Some(&byte) = self.sql.get(self.at) {
            let rest = &self.sql[self.at..];
            match byte {
                b'\'' | b'"' | b'`' => {
                    self.at += 1;
                    let start = self.at;
                    while let Some(&inner) = self.sql.get(self.at) {
                        self.at += if inner == b'\\' && byte != b'`' { 2 } else { 1 };
                        if inner == byte {
                            break;
                        }
                    }
                    let called = || self.sql.get(self.at..).is_some_and(|rest| rest.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'('));
                    if byte == b'`' && called() {
                        return self.sql.get(start..self.at.saturating_sub(1));
                    }
                }
                b'@' => {
                    self.at += if rest.starts_with(b"@@") { 2 } else { 1 + rest[1..].iter().position(|byte| !word(*byte)).unwrap_or(rest.len() - 1) };
                }
                // A number ends where it ends: `1.0INTO` is a number and a keyword.
                b'0'..=b'9' if number_len(rest) > 0 => self.at += number_len(rest),
                b'#' => self.at += rest.iter().position(|byte| *byte == b'\n').unwrap_or(rest.len()),
                b'-' if rest.starts_with(b"--") && rest.get(2).is_none_or(u8::is_ascii_whitespace) => self.at += rest.iter().position(|byte| *byte == b'\n').unwrap_or(rest.len()),
                b'/' if rest.starts_with(b"/*!") || rest.starts_with(b"/*M!") => {
                    self.at += if rest[2] == b'!' { 3 } else { 4 };
                    while self.sql.get(self.at).is_some_and(u8::is_ascii_digit) {
                        self.at += 1;
                    }
                }
                // TiDB runs these too; `[...]` names what the version has to be able to.
                b'/' if self.server == Server::TiDb && rest.starts_with(b"/*T!") => {
                    self.at += 4;
                    if self.sql.get(self.at) == Some(&b'[') {
                        self.at += self.sql[self.at..].iter().position(|byte| *byte == b']').map_or(1, |end| end + 1);
                    }
                }
                b'/' if rest.starts_with(b"/*") => self.at += rest.windows(2).skip(2).position(|pair| pair == b"*/").map_or(rest.len(), |end| end + 4),
                _ if word(byte) => {
                    let len = rest.iter().position(|byte| !word(*byte)).unwrap_or(rest.len());
                    self.at += len;
                    return Some(&rest[..len]);
                }
                _ => self.at += 1,
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "front_test.rs"]
pub(super) mod tests;
