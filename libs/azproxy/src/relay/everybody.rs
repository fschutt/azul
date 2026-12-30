//! A connection of the app that makes a page for everybody: it gets the kept answers ([`crate::answers`]), and has a connection to the database only once
//! it asks something that is not kept. It is known by the name that its request has ([`crate::peers::ahead`]), or by [`super::front::EVERYBODY`].
//!
//! Nothing of any visitor is in the request of such a page, so nothing of any visitor is in what it asks. A person who is signed in, a form that is
//! sent, a job and the shell come in under the other name: they ask the database each time, and what they write makes the answers here old.
//!
//! What the app sets of its connection (`SET NAMES`, `sql_mode`) is a part of the key of each answer. It is said to the database when a connection
//! is needed. A transaction has its connection for itself until it ends. Anything else that a connection may keep for itself ends this: the rest of the
//! page goes through as every other request does ([`super::front::commands`]).
//!
//! A visitor with a cart or a language ([`crate::peers::ahead`]) gets the kept answers too, and no answer to his request is kept: his questions may name him.
//!
//! A person who may be signed in comes the same way with a name of his request ([`crate::answers::ahead`]), when the proxy knows what his page asked the last
//! time: he gets the answers that were asked for this request alone, after it began, and none that is kept.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io::{self, BufReader, BufWriter, Write},
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use super::{
    backend::RelayError,
    dialect::{self, begins, has, Translator},
    front::{commands, end_of_rows, error_packet, frame, next_command, ok_packet, pass_answer, reading, refused, words_of, Asks, Begun, Command, Ended, Held, InUse, Parted, Passed, Shared, Taken, Target, COM_INIT_DB, COM_PING, COM_QUERY, COM_QUIT, COM_STMT_PREPARE, SERVER_STATUS_CURSOR_EXISTS, WHOLE_PACKET},
    mysql::{Login, SERVER_MORE_RESULTS_EXISTS},
    places::Background,
    trouble::{Fault, Way},
    watch::{word_of, Watch},
};
use crate::{
    answers::{ahead::{Connected, Ending, Plain, Reader, Visit}, judge::{self, Does}, key_of, rows::Room, Again, Answers, Behind, Changed, Found, Key, Old, Question, Said, MOST_ANSWER},
    sqlgate::{allowlist::Kind, effect, resultcache::{tables_of, Tables}, tokens::{tokens, verb}},
};

const SERVER_STATUS_IN_TRANS: u16 = 0x0001;
/// The most settings of one connection that are held back.
const MOST_SETS: usize = 16;
/// How many answers are asked again in one round, and by how many connections at once.
const MOST_ROUND: usize = 512;
const MOST_WORKERS: usize = 4;
/// How long the next round waits after one that gave way, and after one in which the database did not answer.
const AFTER_A_ROUND: Duration = Duration::from_millis(20);
const AFTER_NO_ANSWER: Duration = Duration::from_secs(1);
/// How often it is looked whether something is old, when nobody writes.
const LOOK_FOR_OLD: Duration = Duration::from_millis(500);
/// The most tables that something stands behind.
const MOST_NAMES: usize = 20_000;
/// How long an answer in the background is waited for, and when a database that did not say what stands behind its tables is asked again.
const PATIENCE: Duration = Duration::from_secs(20);
const LOOK_AGAIN: Duration = Duration::from_secs(10);
/// How often what stands behind the tables is read when nothing says that it is another.
const LOOK_IN_TURN: Duration = Duration::from_secs(600);
/// How long the connections that asked ahead rest for the next request of a person, who reads a page before he opens another.
const REST_FOR_PERSONS: Duration = Duration::from_secs(240);
const REST_AS_IT_IS: Duration = Duration::from_secs(30);
static COUNT: &str = "SELECT FOUND_ROWS()";
/// What the columns take ([`Room`]); the ones of other types are not in the answer.
static ROOMS: &str = "SELECT CONCAT(COALESCE(character_maximum_length, data_type), '|', table_name, '|', column_name) FROM information_schema.columns WHERE table_schema = DATABASE() AND data_type IN ('char', 'varchar', 'tinytext', 'text', 'mediumtext', 'longtext', 'tinyint', 'smallint', 'mediumint', 'int', 'bigint')";
static AWAY: &str = "the database of this site does not answer";

/// Writes on, and keeps a copy of up to [`MOST_ANSWER`] bytes.
struct Copying<'a, W: Write> {
    out: &'a mut W,
    copy: Option<Vec<u8>>,
}

impl<W: Write> Write for Copying<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let done = self.out.write(bytes)?;
        match &mut self.copy {
            Some(copy) if copy.len() + done <= MOST_ANSWER => copy.extend_from_slice(&bytes[..done]),
            copy => *copy = None,
        }
        Ok(done)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Whether the packets are one whole list of rows that is over, outside of a transaction.
fn is_whole(bytes: &[u8]) -> bool {
    let (mut at, mut number) = (0usize, 1u8);
    let mut last: Option<&[u8]> = None;
    while at < bytes.len() {
        let Some(head) = bytes.get(at..at + 4) else { return false };
        let len = usize::from(head[0]) | (usize::from(head[1]) << 8) | (usize::from(head[2]) << 16);
        let Some(packet) = bytes.get(at + 4..at + 4 + len).filter(|_| len < WHOLE_PACKET && head[3] == number) else { return false };
        if last.is_none() && matches!(packet.first(), None | Some(0x00 | 0xFB | 0xFF)) {
            return false;
        }
        (last, at, number) = (Some(packet), at + 4 + len, number.wrapping_add(1));
    }
    matches!(last.and_then(end_of_rows), Some(Some(status)) if status & (SERVER_STATUS_IN_TRANS | SERVER_MORE_RESULTS_EXISTS | SERVER_STATUS_CURSOR_EXISTS) == 0)
}

/// Whether the packets are the plain "done" of a statement that changed no row itself, and no transaction runs.
fn is_done(bytes: &[u8]) -> bool {
    matches!(bytes, [_, _, _, _, 0, 0, 0, low, high, ..] if u16::from_le_bytes([*low, *high]) & SERVER_STATUS_IN_TRANS == 0)
}

/// A connection to the database that says the settings of its question first.
pub(super) struct Line {
    login: Login,
    used: Option<InUse>,
    words: Translator,
    /// The settings that were said.
    said: Vec<String>,
    /// The error that the last answer was.
    fault: Option<Fault>,
    /// Only questions were asked on it: it can rest as it is.
    is_plain: bool,
    /// The database answered on it since it was taken.
    is_sure: bool,
    rests: Duration,
    asks: Asks,
}

impl Asks {
    /// Another connection for a line whose own had ended. A page waits for it while the database is full; what is asked in the background comes later.
    fn dial(self, target: &Target, login: Login) -> Result<super::mysql::MySqlConn, RelayError> {
        match self {
            Asks::App => target.dial_again(login),
            Asks::Proxy => target.dial(login),
        }
    }
}

impl Line {
    fn new(login: Login, rests: Duration, asks: Asks) -> Line {
        Line { login, used: None, words: Translator::default(), said: Vec::new(), fault: None, is_plain: true, is_sure: false, rests, asks }
    }

    fn start(&mut self, Taken { used, said, is_sure }: Taken, sets: &[String]) {
        self.words = Translator::new(used.conn.as_ref().map(super::mysql::MySqlConn::server).unwrap_or_default());
        (self.used, self.said, self.is_sure) = (Some(used), sets[..said.min(sets.len())].to_vec(), is_sure);
    }

    /// A new connection in the place of one that the database closed while it rested.
    fn renew(&mut self, target: &Arc<Target>, sets: &[String]) -> Result<(), RelayError> {
        if let Some(used) = self.used.as_mut() {
            used.conn = None;
            used.conn = Some(self.asks.dial(target, self.login)?);
        }
        self.said.clear();
        self.is_sure = true;
        self.ready(target, sets)
    }

    /// Asks whether the connection still answers when nobody knows, and gets a new one when it does not.
    fn make_sure(&mut self, target: &Arc<Target>, sets: &[String]) -> Result<(), RelayError> {
        self.is_sure = self.is_sure || self.used.as_mut().and_then(|used| used.conn.as_mut()).is_some_and(|conn| conn.ping().is_ok());
        if self.is_sure { Ok(()) } else { self.renew(target, sets) }
    }

    /// Takes a connection when there is none, and says what is missing of `sets`.
    fn ready(&mut self, target: &Arc<Target>, sets: &[String]) -> Result<(), RelayError> {
        if self.used.is_none() {
            let found = target.take_as(self.login, sets, self.asks)?;
            self.start(found, sets);
        }
        let conn = self.used.as_mut().and_then(|used| used.conn.as_mut()).ok_or_else(|| RelayError::Io("the connection is gone".to_string()))?;
        while let Some(set) = sets.get(self.said.len()) {
            let text = self.words.translate(set.as_bytes(), true, &mut || reading(conn)).unwrap_or_else(|| set.clone());
            match conn.com_query(&text, 1) {
                // It rested, and the database closed it meanwhile.
                Err(RelayError::Io(_)) if !self.is_sure && self.said.is_empty() => {
                    *conn = self.asks.dial(target, self.login)?;
                    conn.com_query(&text, 1)?;
                }
                other => {
                    other?;
                }
            }
            self.is_sure = true;
            self.said.push(set.clone());
        }
        Ok(())
    }

    /// Asks `text`, which [`Line::ready`] was called for, and writes the answer to `out`. Gives a copy of it when it is short enough.
    fn ask(&mut self, target: &Target, text: &str, out: &mut impl Write, wait: &mut dyn FnMut(&mut super::mysql::MySqlConn) -> Result<(), RelayError>) -> Result<Option<Vec<u8>>, Passed> {
        let conn = self.used.as_mut().and_then(|used| used.conn.as_mut()).ok_or_else(|| Passed::Nothing(RelayError::Io("the connection is gone".to_string())))?;
        let said = self.words.translate(text.as_bytes(), true, &mut || reading(conn));
        let message = [&[COM_QUERY][..], said.as_deref().unwrap_or(text).as_bytes()].concat();
        let started = Instant::now();
        let time = target.time();
        conn.begin(time, usize::MAX);
        let mut copying = Copying { out, copy: Some(Vec::new()) };
        let passed = conn.write_packet(0, &message).map_err(Passed::from).and_then(|_| pass_answer(conn, COM_QUERY, time, &mut copying, wait));
        target.took(started.elapsed());
        self.is_sure |= passed.is_ok();
        let ended = passed?;
        self.fault = match ended {
            Ended::Well => None,
            Ended::With(fault) => Some(fault),
        };
        Ok(copying.copy)
    }

    /// Lets others have the connection while this page waits for something else. It takes one again with the next question that needs one. One on which
    /// something was done stays with the page: it may ask what that did.
    fn let_go(&mut self, target: &Arc<Target>) {
        if !self.is_plain {
            return;
        }
        if let Some(conn) = self.used.as_mut().and_then(|used| used.conn.take()).filter(|conn| !conn.is_dirty()) {
            target.rest_as(self.login, std::mem::take(&mut self.said), conn, self.rests);
        }
        self.used = None;
        self.said.clear();
    }

    /// Gives the connection back for the next one, with the settings said: one that wrote is made new first, now that nobody waits for it.
    fn rest(mut self, target: &Arc<Target>) {
        let Some(conn) = self.used.as_mut().and_then(|used| used.conn.as_mut()).filter(|conn| !conn.is_dirty()) else { return };
        if !self.is_plain {
            if target.renew(self.login, conn).is_err() {
                return;
            }
            self.words = Translator::new(conn.server());
            let sets = std::mem::take(&mut self.said);
            if self.ready(target, &sets).is_err() {
                return;
            }
        }
        if let Some(conn) = self.used.as_mut().and_then(|used| used.conn.take()) {
            target.rest_as(self.login, std::mem::take(&mut self.said), conn, self.rests);
        }
    }
}

/// The last statement with rows, for `SELECT FOUND_ROWS()`.
enum Before {
    /// It was asked of the database, or there was none.
    There,
    /// It was given and never went to the database: its count, when that is kept too, and its text.
    Given(Option<Arc<[u8]>>, String),
    /// It was asked at this tick, and its count is kept beside it.
    Counts(Key, u64),
}

impl Before {
    /// What it is after one more statement that the database has answered. The count belongs to the last one with rows: a write or an error has none.
    fn after(self, has_rows: bool) -> Before {
        match self {
            Before::Given(..) if !has_rows => self,
            Before::Given(..) | Before::There | Before::Counts(..) => Before::There,
        }
    }
}

/// The way to the database for a reader. It takes a connection with the first question that needs one. After a connection failed the app of a visitor or
/// a person has to have one before it hears that it is signed in: WordPress signs in again after a question without an answer, and takes a yes for a
/// database that is there. What it asks then and does not get it takes for empty, a cart above all, and it would write that down.
///
/// # Errors
///
/// The database does not answer.
pub(super) fn line_for(target: &Arc<Target>, login: Login, reader: &Reader) -> Result<Line, RelayError> {
    let rests = match reader {
        Reader::Everybody | Reader::Visitor => REST_AS_IT_IS,
        Reader::Person(_) => REST_FOR_PERSONS,
    };
    let mut line = Line::new(login, rests, Asks::App);
    match reader {
        // A page of which a question got no answer is thrown away.
        Reader::Everybody => {}
        Reader::Visitor | Reader::Person(_) if target.is_in_doubt() => {
            line.ready(target, &[])?;
            line.make_sure(target, &[])?;
        }
        Reader::Visitor | Reader::Person(_) => {}
    }
    Ok(line)
}

/// Where the answer to a question of the app comes from.
#[must_use]
enum Source {
    /// It is kept, from a page for everybody.
    Kept(Said),
    /// It was asked ahead for this request alone.
    Ahead(Arc<[u8]>),
    /// It has to be asked now.
    Database,
    /// The database does not answer, and nothing is kept that may be given.
    Nowhere,
}

/// Finds where the answer for `key` comes from; `is_away`: the database does not answer.
fn source(answers: &Answers, key: &Key, (tables, counts): (&[String], bool), reader: &Reader, is_away: bool) -> Source {
    if is_away {
        return match answers.get_any(key) {
            Found::Kept(said) => Source::Kept(said),
            Found::Missing | Found::Written | Found::TooOld => Source::Nowhere,
        };
    }
    match reader {
        // A question about the server and the settings alone has one answer for all.
        Reader::Person(visit) if !tables.is_empty() => {
            // Of a view nobody knows which writes change it.
            let ahead = if counts || !answers.may_keep(tables) { None } else { visit.take(key) };
            ahead.map_or(Source::Database, Source::Ahead)
        }
        Reader::Person(_) | Reader::Everybody | Reader::Visitor => match answers.get(key) {
            Found::Kept(said) => Source::Kept(said),
            Found::Missing | Found::Written | Found::TooOld => Source::Database,
        },
    }
}

/// Whether [`source`] is going to wait for an answer that somebody else asks at this moment.
fn has_to_wait(answers: &Answers, key: &Key, tables: &[String], reader: &Reader) -> bool {
    match reader {
        Reader::Person(visit) if !tables.is_empty() => visit.is_on_its_way(key),
        Reader::Person(_) | Reader::Everybody | Reader::Visitor => answers.is_on_its_way(key),
    }
}

/// Whether a page may lack something without the answer to `text`. What it cannot write or set is missing in none, and WordPress asks for the columns of a
/// table before it writes to it.
fn asks(text: &str) -> bool {
    let tokens = tokens(text);
    match verb(&tokens) {
        "SELECT" | "DESCRIBE" | "DESC" => true,
        "SHOW" => !tokens.get(1).is_some_and(|token| token.is(&["FULL"])),
        _ => false,
    }
}

/// Whether an answer that was given has to be asked for on the connection before `message` goes there: the app may ask, then or later, how many rows it
/// had. A question has rows of its own, and one for what the last write did has to come right behind the write.
fn needs_the_one_before(message: &[u8]) -> bool {
    let text = message.get(1..).unwrap_or_default();
    match message.first() {
        Some(&(COM_QUERY | COM_STMT_PREPARE)) if has(text, "ROW_COUNT") || begins(text, &["GET"]) => false,
        Some(&COM_QUERY) if begins(text, &["SELECT"]) => has(text, "FOUND_ROWS"),
        Some(_) | None => true,
    }
}

/// A transaction that runs.
struct Within {
    begun: Instant,
    /// The tables that it has written: others see it when it has ended.
    tables: BTreeSet<String>,
}

/// Serves a connection until the app leaves.
pub(super) fn serve(input: &mut BufReader<&UnixStream>, out: &mut BufWriter<&UnixStream>, target: &Arc<Target>, login: Login, (shared, stream, connected): (&Shared, &UnixStream, Option<&Connected<'_>>), reader: &Reader, mut line: Line) -> io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(answers) = target.answers().cloned() else { return Ok(()) };
    let answers: &Answers = &answers;
    let visit = match reader {
        Reader::Everybody | Reader::Visitor => None,
        Reader::Person(visit) => Some(visit),
    };
    let mut sets: Vec<String> = Vec::new();
    // What a person writes takes the answers of these tables from his own request. After the write they are asked again, where another connection is
    // sure to see it.
    let seen_by_all = |tables: &Tables| {
        if let Some(visit) = visit {
            if target.is_tidb() {
                visit.wrote(tables);
                ask_ahead(target, visit);
            } else {
                visit.writes(tables);
            }
        }
    };
    let written = |text: &str| answers.counted(&answers.tables_written(text, tables_of(text))).map_or(Tables::Unknown, Tables::Known);
    let writes_now = |text: &str, is_done: bool| {
        if is_done {
            seen_by_all(&written(text));
        } else if let Some(visit) = visit {
            visit.writes(&written(text));
        }
        target.wrote(text);
    };
    let mut within: Option<Within> = None;
    let ends = |ending: Ending| {
        if let Some(connected) = connected {
            connected.ends(ending);
        }
    };
    if let Some(visit) = visit.filter(|visit| answers.may_keep(&[]) && visit.begins()) {
        ask_ahead(target, visit);
    }
    let mut before = Before::There;
    let way = Way::from(reader);
    let begun = loop {
        let mut held = Held::of(shared);
        let (last, message) = match next_command(input, out, (shared, stream), &mut held)? {
            Command::Is(last, message) => (last, message),
            Command::Refused => continue,
            Command::Left => {
                ends(Ending::ByTheApp);
                line.rest(target);
                return Ok(());
            }
            Command::Silent => {
                ends(Ending::Silent);
                return Ok(());
            }
            Command::Lost => return Ok(()),
        };
        // The answers here were for a request that is over: what comes now is asked like any other.
        if message.first() != Some(&COM_QUIT) && connected.is_some_and(Connected::has_ended) {
            break (last, message);
        }
        let reply = last.wrapping_add(1);
        let count_it = || shared.commands.fetch_add(1, Relaxed);
        let say = |out: &mut BufWriter<&UnixStream>, packet: &[u8]| out.write_all(&frame(reply, packet)).and_then(|()| out.flush());
        let text = match message.first() {
            Some(&COM_QUIT) => {
                ends(Ending::ByTheApp);
                line.rest(target);
                return Ok(());
            }
            Some(&COM_PING) => {
                count_it();
                say(out, &ok_packet())?;
                continue;
            }
            Some(&COM_INIT_DB) if message[1..] == *target.database().as_bytes() => {
                count_it();
                say(out, &ok_packet())?;
                continue;
            }
            // Kept packets are numbered for a command of one packet.
            Some(&COM_QUERY) if reply == 1 => std::str::from_utf8(&message[1..]).ok().map(str::to_string),
            _ => None,
        };
        let Some(text) = text else { break (last, message) };
        let flags = login.flags.to_le_bytes();
        let own = [login.charset];
        let key = key_of([&flags[..], &own[..]].into_iter().chain(sets.iter().map(String::as_bytes)).chain([&b"|"[..], text.as_bytes()]));
        let does = match judge::does(&text) {
            Does::Reads { tables, counts } if !tables.is_empty() => match answers.tables_read(&text, &tables) {
                Some(tables) => Does::Reads { tables, counts },
                None => Does::Passes,
            },
            does => does,
        };
        // One that has a transaction has its connection: that one says whether it answers, and nothing of the transaction is left out. The page of a
        // visitor or a person is not made of old answers: his app hears that the database is gone.
        let is_away = matches!(reader, Reader::Everybody) && within.is_none() && answers.is_down();
        if let (Does::Reads { tables, .. }, None, false, true) = (&does, &within, is_away, line.used.is_some()) {
            // While the database may be gone he keeps the one that he has ([`line_for`]).
            if !target.is_in_doubt() && has_to_wait(answers, &key, tables, reader) {
                line.let_go(target);
            }
        }
        match &does {
            Does::Reads { tables, counts } if within.is_none() => match source(answers, &key, (tables, *counts), reader, is_away) {
                Source::Kept(said) => {
                    count_it();
                    out.write_all(&said.rows)?;
                    out.flush()?;
                    before = Before::Given(said.count, text);
                    continue;
                }
                Source::Ahead(rows) => {
                    count_it();
                    out.write_all(&rows)?;
                    out.flush()?;
                    before = Before::Given(None, text);
                    more_ahead(target, visit);
                    continue;
                }
                Source::Nowhere => {
                    count_it();
                    answers.miss();
                    target.troubles.note(way, text.as_bytes(), Fault::Away);
                    say(out, &error_packet(1105, "HY000", AWAY))?;
                    continue;
                }
                Source::Database => {}
            },
            Does::Sets if is_away && answers.knows_set(&key) && sets.len() < MOST_SETS => {
                count_it();
                sets.push(text);
                say(out, &ok_packet())?;
                continue;
            }
            // Without its database the app gets what is kept, and an error for everything else. An answer without rows would say that there are none, and a
            // WordPress without settings offers its installation.
            _ if is_away => {
                count_it();
                if let (Does::FoundRows, Before::Given(Some(count), _)) = (&does, &before) {
                    out.write_all(count)?;
                    out.flush()?;
                } else {
                    if asks(&text) {
                        answers.miss();
                        target.troubles.note(way, text.as_bytes(), Fault::Away);
                    }
                    say(out, &error_packet(1105, "HY000", AWAY))?;
                }
                continue;
            }
            Does::Own => break (last, message),
            // It ends the one before without a word.
            Does::Begins if within.is_some() => break (last, message),
            Does::Sets if sets.len() >= MOST_SETS => break (last, message),
            Does::Sets if answers.knows_set(&key) => {
                count_it();
                sets.push(text);
                say(out, &ok_packet())?;
                // The database hears it with the next question, so a count behind it is not kept beside the list.
                before = match before {
                    Before::Counts(..) | Before::There => Before::There,
                    Before::Given(..) => before,
                };
                continue;
            }
            Does::Reads { .. } => {}
            Does::FoundRows => match &before {
                Before::Given(Some(count), _) => {
                    count_it();
                    out.write_all(count)?;
                    out.flush()?;
                    continue;
                }
                Before::Given(None, _) | Before::There | Before::Counts(..) => {}
            },
            Does::Sets | Does::Passes | Does::Begins | Does::Ends => {}
        }
        count_it();
        // From here on the database is asked.
        let fail = |out: &mut BufWriter<&UnixStream>, question: &str, why: Option<RelayError>| -> io::Result<()> {
            shared.failed.fetch_add(1, Relaxed);
            target.has_failed();
            target.troubles.note(way, question.as_bytes(), why.as_ref().map_or(Fault::Cut, Fault::from));
            answers.miss();
            // An error is sent only when nothing of an answer was, else the app would read it as a row.
            match why {
                Some(why) => say(out, &error_packet(2006, "HY000", &format!("MySQL server has gone away: {why}"))),
                None => Ok(()),
            }
        };
        if let Err(why) = line.ready(target, &sets) {
            return fail(out, &text, Some(why));
        }
        let server = line.used.as_ref().and_then(|used| used.conn.as_ref()).map(super::mysql::MySqlConn::server).unwrap_or_default();
        if let Some(what) = refused(text.as_bytes(), target, server) {
            shared.refused.fetch_add(1, Relaxed);
            target.troubles.note(way, text.as_bytes(), Fault::NotRun(what));
            say(out, &error_packet(1142, "42000", &format!("{what} is not run for an app of this site")))?;
            continue;
        }
        // A question is asked once more when the connection was closed while it rested, and nothing else is, for it may have been done.
        if !matches!(does, Does::Reads { .. }) {
            if let Err(why) = line.make_sure(target, &sets) {
                return fail(out, &text, Some(why));
            }
        }
        // The database counts the rows of the last statement that it saw: the one before has to be asked there too.
        if let (Does::FoundRows, Before::Given(None, counted)) = (&does, &before) {
            match line.ask(target, counted, &mut io::sink(), &mut |conn| target.wait_for(conn, input)) {
                // Without the list there is no count, and the one of an earlier list would be wrong.
                Ok(_) => {
                    if let Some(fault) = line.fault.take() {
                        target.troubles.note(way, counted.as_bytes(), fault);
                        answers.miss();
                        say(out, &error_packet(1105, "HY000", "the list before this count could not be asked again"))?;
                        continue;
                    }
                }
                Err(Passed::Nothing(why)) => return fail(out, counted, Some(why)),
                Err(Passed::Cut) => return fail(out, counted, None),
            }
        }
        // It may leave something at its connection (`LAST_INSERT_ID(5)`), so that one does not rest as it is.
        line.is_plain &= !matches!(does, Does::Passes | Does::Begins | Does::Ends);
        let writes = matches!(does, Does::Passes) && Kind::guess(&text) == Kind::Write;
        if writes {
            writes_now(&text, false);
            if let (Some(within), Tables::Known(names)) = (&mut within, written(&text)) {
                within.tables.extend(names);
            }
        }
        // The end of a long one names no table: what it wrote first is not known by then.
        let end: &str = if within.as_ref().is_some_and(|within| effect::end_of(within.begun.elapsed()).is_empty()) { "" } else { &text };
        if does == Does::Ends {
            target.wrote(end);
        }
        let (tick, started) = (answers.written.now(), Instant::now());
        let was_sure = line.is_sure;
        let mut asked = line.ask(target, &text, out, &mut |conn| target.wait_for(conn, input));
        if !was_sure && matches!(asked, Err(Passed::Nothing(RelayError::Io(_)))) {
            if let Err(why) = line.renew(target, &sets) {
                return fail(out, &text, Some(why));
            }
            asked = line.ask(target, &text, out, &mut |conn| target.wait_for(conn, input));
        }
        let copy = match asked {
            Ok(copy) => copy,
            Err(passed) => {
                // The answer is lost, and the write may be done.
                if writes {
                    writes_now(&text, false);
                } else if does == Does::Ends {
                    target.wrote(end);
                }
                return fail(out, &text, if let Passed::Nothing(why) = passed { Some(why) } else { None });
            }
        };
        let took = started.elapsed();
        if let Some(fault) = line.fault.take() {
            target.troubles.note(way, text.as_bytes(), fault);
        }
        // Before the app knows that it is done: what it asks next is asked after the write.
        if writes {
            writes_now(&text, within.is_none());
        }
        let is_ok = copy.as_ref().is_some_and(|copy| copy.get(4) == Some(&0));
        match does {
            Does::Begins if is_ok => within = Some(Within { begun: started, tables: BTreeSet::new() }),
            // With an error, or another one that began at once, all goes on at this connection.
            Does::Ends => {
                target.wrote(end);
                if copy.as_ref().is_some_and(|copy| is_done(copy)) {
                    seen_by_all(&Tables::Known(within.take().map(|within| within.tables).unwrap_or_default().into_iter().collect()));
                }
            }
            _ => {}
        }
        out.flush()?;
        // One that is too long for a copy has rows.
        let has_rows = copy.as_ref().is_none_or(|copy| !matches!(copy.get(4), Some(0x00 | 0xFF)));
        let whole = copy.filter(|copy| is_whole(copy));
        let past = std::mem::replace(&mut before, Before::There);
        before = match (does, whole) {
            (Does::Sets, _) => {
                if is_ok {
                    answers.takes_set(key);
                    sets.push(text);
                    line.said.clone_from(&sets);
                }
                past.after(has_rows)
            }
            (Does::Reads { .. }, _) if within.is_some() => past.after(has_rows),
            (Does::Reads { tables, counts }, Some(copy)) => {
                let question = Question { flags: login.flags, charset: login.charset, sets: sets.clone(), text, counts };
                if let Some(visit) = visit.filter(|_| !tables.is_empty()) {
                    if !counts && answers.may_keep(&tables) {
                        visit.saw(Plain { key, question, tables });
                        more_ahead(target, Some(visit));
                    }
                    continue;
                }
                match reader {
                    // He leaves no question. One that is kept is the same for everybody, and his answer is the newest: nobody has to ask for it again.
                    Reader::Visitor => {
                        if !counts {
                            answers.came_again(&key, tick, Again::Said(Said { rows: Arc::from(copy), count: None }));
                        }
                        Before::There
                    }
                    // What a person asks here is about the server and the settings alone.
                    Reader::Everybody | Reader::Person(_) => {
                        answers.put(key, question, Said { rows: Arc::from(copy), count: None }, &tables, tick, took);
                        if counts { Before::Counts(key, tick) } else { Before::There }
                    }
                }
            }
            (Does::FoundRows, Some(copy)) => {
                if let Before::Counts(key, tick) = past {
                    answers.put_count(&key, tick, Arc::from(copy));
                }
                Before::There
            }
            _ => past.after(has_rows),
        };
    };
    // The rest goes through one connection, and nobody looks at what it writes for this request.
    line.is_plain = false;
    if let Some(visit) = visit {
        visit.writes(&Tables::Unknown);
    }
    if let Err(why) = line.ready(target, &sets).and_then(|()| line.make_sure(target, &sets)) {
        shared.failed.fetch_add(1, Relaxed);
        target.has_failed();
        target.troubles.note(way, words_of(&begun.1), Fault::from(&why));
        answers.miss();
        return out.write_all(&frame(begun.0.wrapping_add(1), &error_packet(2006, "HY000", &format!("MySQL server has gone away: {why}")))).and_then(|()| out.flush());
    }
    if let (Before::Given(_, counted), true) = (&before, needs_the_one_before(&begun.1)) {
        if let Err(passed) = line.ask(target, counted, &mut io::sink(), &mut |conn| target.wait_for(conn, input)) {
            shared.failed.fetch_add(1, Relaxed);
            target.has_failed();
            target.troubles.note(way, counted.as_bytes(), Fault::from(&passed));
            answers.miss();
            return out.write_all(&frame(begun.0.wrapping_add(1), &error_packet(2006, "HY000", "MySQL server has gone away"))).and_then(|()| out.flush());
        }
        if let Some(fault) = line.fault.take() {
            target.troubles.note(way, counted.as_bytes(), fault);
            answers.miss();
        }
    }
    let words = std::mem::take(&mut line.words);
    let Some(conn) = line.used.as_mut().and_then(|used| used.conn.as_mut()) else { return Ok(()) };
    let begun = Begun { last: begun.0, message: begun.1, words, within: within.map(|within| within.begun), way };
    match commands(input, out, conn, target, login, (shared, stream), Some(begun)).unwrap_or(Parted::Within) {
        Parted::Between => {
            ends(Ending::ByTheApp);
            line.rest(target);
        }
        Parted::Within => answers.miss(),
        Parted::Silent => {
            ends(Ending::Silent);
            answers.miss();
        }
    }
    Ok(())
}

/// What is known of what stands behind the tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// It was never read.
    Never,
    Since(Instant),
    /// It was read then, and the database did not say it when it was asked after that: nobody knows what is another since.
    Lost(Instant),
}

/// When what stands behind the tables is read.
struct Reading {
    /// Not before this.
    next: Instant,
    known: Known,
}

impl Reading {
    fn new() -> Reading {
        Reading { next: Instant::now(), known: Known::Never }
    }

    /// Reads when somebody asked for it, and in its turn while the site has visitors: a trigger or a key that somebody adds in a console is told by nobody.
    /// What is another then makes the answers and the pages old, here and on every server of the network, that a write has left as they were since.
    fn look(&mut self, target: &Arc<Target>, answers: &Answers, now: Instant) {
        if now < self.next {
            return;
        }
        let is_asked = answers.take_look();
        let is_due = match self.known {
            Known::Never => false,
            Known::Since(last) | Known::Lost(last) => answers.is_visited() && now.duration_since(last) >= LOOK_IN_TURN,
        };
        if !is_asked && !is_due {
            return;
        }
        // A page may ask for a name that is no table each time.
        self.next = now + LOOK_AGAIN;
        let changed = match (behind(target), self.known) {
            (Ok(behind), before) => {
                self.known = Known::Since(now);
                let changed = answers.set_behind(Some(behind));
                match before {
                    Known::Never | Known::Since(_) => changed,
                    Known::Lost(_) => Changed::Everything,
                }
            }
            (Err(_), before) if is_asked => {
                self.known = match before {
                    Known::Never => Known::Never,
                    Known::Since(last) | Known::Lost(last) => Known::Lost(last),
                };
                answers.set_behind(None)
            }
            // Nobody says that anything is another: what is known stays until the next try.
            (Err(_), _) => Changed::Nothing,
        };
        match changed {
            Changed::Nothing => {}
            Changed::Tables(tables) => target.wrote_past(&word_of(&tables)),
            Changed::Everything => target.wrote_past(&[crate::refresh::SOMETHING.to_string()]),
        }
    }
}

/// Starts the thread that asks the old answers of `target` again. It ends with the target.
pub(super) fn attend(target: &Arc<Target>) {
    let Some(answers) = target.answers().cloned() else { return };
    let weak = Arc::downgrade(target);
    let mut reading = Reading::new();
    let mut watch = Watch::default();
    let mut gave_way = 0_u32;
    let started = thread::Builder::new().name("azl-answers".to_string()).spawn(move || crate::fault::again("the fresh answers of one database", &|| weak.strong_count() == 0, &mut || loop {
        answers.wait(wait_after(gave_way));
        let Some(target) = weak.upgrade() else { return };
        if answers.is_down() {
            gave_way = 0;
            continue;
        }
        reading.look(&target, &answers, Instant::now());
        let ended = round(&target, &answers);
        watch.look(&target, &answers);
        if answers.is_foreign() {
            // Which other tables were written nobody knows.
            target.wrote_past(&[crate::refresh::SOMETHING.to_string()]);
        }
        drop(target);
        gave_way = match ended {
            Round::GaveWay => gave_way.saturating_add(1),
            Round::Over | Round::NoAnswer => 0,
        };
        thread::sleep(match ended {
            // A write of many statements comes as one round.
            Round::Over | Round::GaveWay => AFTER_A_ROUND,
            Round::NoAnswer => AFTER_NO_ANSWER,
        });
    }));
    drop(started);
}

/// How long the next round waits for a write, after `gave_way` rounds in a row that gave way. Such a round left something old behind, so the next one comes
/// soon. Each one after it waits twice as long: where the pages need every connection for long, it is not tried fifty times a second.
fn wait_after(gave_way: u32) -> Duration {
    match gave_way {
        0 => LOOK_FOR_OLD,
        rounds => AFTER_A_ROUND.saturating_mul(1 << (rounds - 1).min(8)).min(LOOK_FOR_OLD),
    }
}

/// Asks what the page is going to ask once more.
fn more_ahead(target: &Arc<Target>, visit: Option<&Arc<Visit>>) {
    if let Some(visit) = visit.filter(|visit| visit.has_more()) {
        ask_ahead(target, visit);
    }
}

/// Asks what waits for the request `visit`, all at the same time as far as there are connections. It does not wait for them.
fn ask_ahead(target: &Arc<Target>, visit: &Arc<Visit>) {
    for _ in 0..visit.waiting().min(target.most_ahead()) {
        let (target, visit) = (Arc::clone(target), Arc::clone(visit));
        let started = thread::Builder::new().name("azl-ahead".to_string()).spawn(move || {
            let (mut line, wall) = (None::<Line>, azlin_contain::Wall::new());
            while let Some((ticket, plain)) = visit.next() {
                // A question that is not answered here is asked by the page itself.
                let rows = wall.hold(|| ahead(&target, &visit, &plain.question, &mut line)).unwrap_or_else(|fault| {
                    crate::fault::say(&"one question ahead of its page", &fault);
                    line = None;
                    None
                });
                match rows {
                    Some(rows) => visit.came(ticket, &plain.key, rows),
                    None => {
                        visit.leave(ticket, &plain.key);
                        return;
                    }
                }
                if target.is_wanted() {
                    break;
                }
            }
            if let Some(line) = line {
                line.rest(&target);
            }
        });
        if started.is_err() {
            return;
        }
    }
}

/// The answer to one question that is asked ahead: `None` when there is no connection for it or it broke, `Some(None)` when it is one that is not given.
fn ahead(target: &Arc<Target>, visit: &Visit, question: &Question, line: &mut Option<Line>) -> Option<Option<Arc<[u8]>>> {
    let login = Login { flags: question.flags, charset: question.charset, deprecate_eof: false };
    // Settings are only added: with other ones it is another connection.
    if line.as_ref().is_some_and(|line| line.login != login || !question.sets.starts_with(&line.said)) {
        line.take()?.rest(target);
    }
    for turn in 0..2 {
        let is_new = line.is_none();
        if is_new {
            let mut own = Line::new(login, REST_FOR_PERSONS, Asks::Proxy);
            own.start(target.take_spare(login, &question.sets, Background::Ahead)?, &question.sets);
            *line = Some(own);
        }
        let own = line.as_mut()?;
        let asked = own.ready(target, &question.sets).map_err(Passed::from).and_then(|()| own.ask(target, &question.text, &mut io::sink(), &mut patient(Instant::now() + PATIENCE, || visit.is_over())));
        match asked {
            Ok(copy) => return Some(copy.filter(|copy| is_whole(copy)).map(Arc::from)),
            // It rested, and the database closed it meanwhile.
            Err(Passed::Nothing(RelayError::Io(_))) if is_new && turn == 0 => *line = None,
            Err(_) => {
                *line = None;
                return None;
            }
        }
    }
    None
}

/// Waits for an answer in the background until `until`, or until nobody wants it any more.
fn patient(until: Instant, is_over: impl Fn() -> bool) -> impl FnMut(&mut super::mysql::MySqlConn) -> Result<(), RelayError> {
    move |conn| {
        while !conn.ready(Duration::from_millis(500))? {
            if Instant::now() >= until || is_over() {
                return Err(RelayError::Timeout("the database did not answer in time".to_string()));
            }
        }
        Ok(())
    }
}

/// The first column of an answer, in small letters. One that is cut is an error, for what is missing would count as not there.
fn names(line: &mut Line, sql: &str) -> Result<HashSet<String>, RelayError> {
    let conn = line.used.as_mut().and_then(|used| used.conn.as_mut()).ok_or_else(|| RelayError::Io("the connection is gone".to_string()))?;
    let all = conn.com_query(sql, MOST_NAMES)?;
    if all.truncated {
        return Err(RelayError::BadConfig("more names than are looked at".to_string()));
    }
    Ok(dialect::lines(&all.rows)?.into_iter().map(|name| name.to_ascii_lowercase()).collect())
}

/// What stands behind the tables of the database.
fn behind(target: &Arc<Target>) -> Result<Behind, RelayError> {
    let mut line = Line::new(Login { flags: 0, charset: 45, deprecate_eof: false }, REST_AS_IT_IS, Asks::Proxy);
    line.ready(target, &[])?;
    let tables = names(&mut line, "SELECT table_name FROM information_schema.tables WHERE table_schema = DATABASE()")?;
    let views = names(&mut line, "SELECT table_name FROM information_schema.views WHERE table_schema = DATABASE()")?;
    let mut more = names(&mut line, "SELECT event_object_table FROM information_schema.triggers WHERE trigger_schema = DATABASE()")?;
    more.extend(names(&mut line, "SELECT referenced_table_name FROM information_schema.referential_constraints WHERE constraint_schema = DATABASE() AND NOT (delete_rule IN ('RESTRICT', 'NO ACTION') AND update_rule IN ('RESTRICT', 'NO ACTION'))")?);
    let mut computed = names(&mut line, "SELECT DISTINCT table_name FROM information_schema.columns WHERE table_schema = DATABASE() AND (extra LIKE '%VIRTUAL%' OR extra LIKE '%STORED%' OR extra LIKE '%PERSISTENT%')")?;
    // A key over the first letters of a value: two that differ behind them meet.
    computed.extend(names(&mut line, "SELECT DISTINCT table_name FROM information_schema.statistics WHERE table_schema = DATABASE() AND non_unique = 0 AND sub_part IS NOT NULL")?);
    // A key that a row does not have to name, and that numbers no row by itself.
    let shared = names(&mut line, "SELECT CONCAT(column_name, '|', table_name) FROM information_schema.columns WHERE table_schema = DATABASE() AND column_key <> '' AND extra NOT LIKE '%auto_increment%' AND NOT (is_nullable = 'YES' AND COALESCE(column_default, 'NULL') = 'NULL')")?;
    let mut unique: HashMap<String, HashMap<String, bool>> = HashMap::new();
    for one in names(&mut line, "SELECT CONCAT(COALESCE(column_name, ''), '|', table_name) FROM information_schema.statistics WHERE table_schema = DATABASE() AND non_unique = 0")? {
        match one.split_once('|') {
            // A key over an expression.
            Some(("", table)) => drop(computed.insert(table.to_string())),
            Some((column, table)) => drop(unique.entry(table.to_string()).or_default().insert(column.to_string(), shared.contains(&one))),
            None => {}
        }
    }
    let mut rooms: HashMap<String, HashMap<String, Room>> = HashMap::new();
    match names(&mut line, ROOMS) {
        Ok(found) => {
            for one in &found {
                let mut parts = one.splitn(3, '|');
                if let (Some(room), Some(table), Some(column)) = (parts.next().and_then(Room::of), parts.next(), parts.next()) {
                    rooms.entry(table.to_string()).or_default().insert(column.to_string(), room);
                }
            }
        }
        // Too many to know them all: every write counts for its table.
        Err(RelayError::BadConfig(_)) => {}
        Err(why) => return Err(why),
    }
    line.rest(target);
    Ok(Behind { database: target.database().to_string(), tables, views, more, computed, unique, rooms })
}

/// How a round of asking again ended.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Round {
    /// Nothing is left of it.
    Over,
    /// A page waits for a connection, or there is none that nobody needs. What is left is as old as it was, and the next round finds it.
    GaveWay,
    NoAnswer,
}

/// Asks again what is old, by a few connections that nobody waits for.
fn round(target: &Arc<Target>, answers: &Answers) -> Round {
    let old = answers.old(MOST_ROUND);
    let workers = old.len().div_ceil(2).min(MOST_WORKERS);
    let queue = Mutex::new(old.into_iter());
    let work = || {
        let mut line: Option<Line> = None;
        let ended = loop {
            // Each time: a page waits for one question at most.
            if target.is_wanted() {
                break Round::GaveWay;
            }
            let Some(old) = queue.lock().unwrap_or_else(PoisonError::into_inner).next() else { break Round::Over };
            match again(target, answers, &old, &mut line) {
                Round::Over => {}
                ended @ (Round::GaveWay | Round::NoAnswer) => break ended,
            }
        };
        if let Some(line) = line {
            line.rest(target);
        }
        ended
    };
    if workers == 0 {
        return Round::Over;
    }
    // Each of them has its own wall: the walls belong to threads.
    let held = || {
        azlin_contain::on_this_thread(work).unwrap_or_else(|fault| {
            crate::fault::say(&"one round of fresh answers", &fault);
            Round::NoAnswer
        })
    };
    thread::scope(|scope| {
        // One that is not started leaves its part to the others.
        let others: Vec<_> = (1..workers).map_while(|_| thread::Builder::new().name("azl-answers-again".to_string()).spawn_scoped(scope, held).ok()).collect();
        let own = held();
        others.into_iter().map(|other| other.join().unwrap_or(Round::NoAnswer)).fold(own, Round::max)
    })
}

/// Asks the question of `old` as it is now, on the connection in `kept` when it has the same settings. An answer that is lost takes the connection with it.
fn again(target: &Arc<Target>, answers: &Answers, old: &Old, kept: &mut Option<Line>) -> Round {
    let question: &Question = &old.question;
    let login = Login { flags: question.flags, charset: question.charset, deprecate_eof: false };
    let mut line = match kept.take() {
        Some(line) if line.login == login && line.said == question.sets => line,
        other => {
            if let Some(line) = other {
                line.rest(target);
            }
            let Some(taken) = target.take_spare(login, &question.sets, Background::Refresh) else { return Round::GaveWay };
            let mut line = Line::new(login, REST_AS_IT_IS, Asks::Proxy);
            line.start(taken, &question.sets);
            line
        }
    };
    if line.ready(target, &question.sets).and_then(|()| line.make_sure(target, &question.sets)).is_err() {
        return Round::NoAnswer;
    }
    // Only now is it on its way: a page that wants it waits for one question, and not for all that stand before it.
    if let Some(tick) = answers.begins(old) {
        let mut wait = patient(Instant::now() + PATIENCE, || false);
        let mut ask = |text: &str| line.ask(target, text, &mut io::sink(), &mut wait).map(|copy| copy.filter(|copy| is_whole(copy)).map(Arc::<[u8]>::from));
        let said = match ask(&question.text) {
            Ok(Some(rows)) if question.counts => ask(COUNT).map(|count| Again::Said(Said { rows, count })),
            Ok(Some(rows)) => Ok(Again::Said(Said { rows, count: None })),
            Ok(None) => Ok(Again::NotToKeep),
            Err(lost) => Err(lost),
        };
        match said {
            Ok(said) => answers.came_again(&old.key, tick, said),
            Err(Passed::Nothing(_) | Passed::Cut) => {
                answers.came_again(&old.key, tick, Again::NoAnswer);
                return Round::NoAnswer;
            }
        }
    }
    *kept = Some(line);
    Round::Over
}

#[cfg(test)]
#[path = "everybody_test.rs"]
mod tests;
