//! A connection of the app that makes a page for everybody ([`super::front::EVERYBODY`]): it gets the kept answers ([`crate::answers`]), and has a
//! connection to the database only once it asks something that is not kept.
//!
//! Nothing of any visitor is in the request of such a page, so nothing of any visitor is in what it asks. A person who is signed in, a form that is
//! sent, a job and the shell come in under the other name: they ask the database each time, and what they write makes the answers here old.
//!
//! What the app sets of its connection (`SET NAMES`, `sql_mode`) is a part of the key of each answer. It is said to the database when a connection
//! is needed. Anything that a connection may keep for itself, a transaction above all, ends this: the rest of the page goes through as every other
//! request does ([`super::front::commands`]).

use std::{
    collections::HashSet,
    io::{self, BufReader, BufWriter, Write},
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use super::{
    backend::RelayError,
    dialect::{self, Translator},
    front::{commands, end_of_rows, error_packet, frame, next_command, ok_packet, pass_answer, reading, refused, Command, Held, InUse, Passed, Shared, Target, COM_INIT_DB, COM_PING, COM_QUERY, COM_QUIT, SERVER_STATUS_CURSOR_EXISTS, WHOLE_PACKET},
    mysql::{Login, SERVER_MORE_RESULTS_EXISTS},
};
use crate::{
    answers::{judge::{self, Does}, key_of, Answers, Behind, Key, Question, Said, MOST_ANSWER},
    sqlgate::{allowlist::Kind, tokens::{tokens, verb}},
};

const SERVER_STATUS_IN_TRANS: u16 = 0x0001;
/// The most settings of one connection that are held back.
const MOST_SETS: usize = 16;
/// How many answers are asked again in one round, and by how many connections at once.
const MOST_ROUND: usize = 512;
const MOST_WORKERS: usize = 8;
/// The most tables that something stands behind.
const MOST_NAMES: usize = 20_000;
/// How long an answer in the background is waited for, and when a database that did not say what stands behind its tables is asked again.
const PATIENCE: Duration = Duration::from_secs(20);
const LOOK_AGAIN: Duration = Duration::from_secs(10);
static COUNT: &str = "SELECT FOUND_ROWS()";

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

/// A connection to the database that says the settings of its question first.
struct Line {
    login: Login,
    used: Option<InUse>,
    words: Translator,
    /// How many of the settings were said.
    said: usize,
}

impl Line {
    fn new(login: Login) -> Line {
        Line { login, used: None, words: Translator::default(), said: 0 }
    }

    /// Takes a connection when there is none, and says what is missing of `sets`.
    fn ready(&mut self, target: &Arc<Target>, sets: &[String]) -> Result<(), RelayError> {
        let is_fresh = self.used.is_none();
        if is_fresh {
            let used = target.take(self.login)?;
            self.words = Translator::new(used.conn.as_ref().map(super::mysql::MySqlConn::server).unwrap_or_default());
            (self.used, self.said) = (Some(used), 0);
        }
        let conn = self.used.as_mut().and_then(|used| used.conn.as_mut()).ok_or_else(|| RelayError::Io("the connection is gone".to_string()))?;
        while let Some(set) = sets.get(self.said) {
            let text = self.words.translate(set.as_bytes(), true, &mut || reading(conn)).unwrap_or_else(|| set.clone());
            match conn.com_query(&text, 1) {
                // It rested, and the database closed it meanwhile.
                Err(RelayError::Io(_)) if is_fresh && self.said == 0 => {
                    *conn = target.dial(self.login)?;
                    conn.com_query(&text, 1)?;
                }
                other => {
                    other?;
                }
            }
            self.said += 1;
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
        passed.map(|()| copying.copy)
    }

    /// Gives the connection back for the next one.
    fn rest(mut self, target: &Target) {
        if let Some(conn) = self.used.as_mut().and_then(|used| used.conn.take()).filter(|conn| !conn.is_dirty()) {
            target.rest(self.login, conn);
        }
    }
}

/// The statement before the one that comes, for `SELECT FOUND_ROWS()`.
enum Before {
    /// It was asked of the database, or there was none.
    There,
    /// It was given and never went to the database: its count, when that is kept too, and its text.
    Given(Option<Arc<[u8]>>, String),
    /// It was asked and is kept with its count.
    Counts(Box<Waiting>),
}

struct Waiting {
    key: Key,
    question: Question,
    rows: Arc<[u8]>,
    tables: Vec<String>,
    tick: u64,
    took: Duration,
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

/// Serves a connection until the app leaves.
pub(super) fn serve(input: &mut BufReader<&UnixStream>, out: &mut BufWriter<&UnixStream>, target: &Arc<Target>, login: Login, (shared, stream): (&Shared, &UnixStream)) -> io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(answers) = target.answers().cloned() else { return Ok(()) };
    let answers: &Answers = &answers;
    let mut line = Line::new(login);
    let mut sets: Vec<String> = Vec::new();
    let mut before = Before::There;
    let begun = loop {
        let mut held = Held::of(shared);
        let (last, message) = match next_command(input, out, (shared, stream), &mut held)? {
            Command::Is(last, message) => (last, message),
            Command::Refused => continue,
            Command::Left => {
                line.rest(target);
                return Ok(());
            }
            Command::Lost => return Ok(()),
        };
        let reply = last.wrapping_add(1);
        let count_it = || shared.commands.fetch_add(1, Relaxed);
        let say = |out: &mut BufWriter<&UnixStream>, packet: &[u8]| out.write_all(&frame(reply, packet)).and_then(|()| out.flush());
        let text = match message.first() {
            Some(&COM_QUIT) => {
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
        let does = judge::does(&text);
        match &does {
            // Without its database the app gets what is kept, and an error for everything else. An answer without rows would say that there are none, and a
            // WordPress without settings offers its installation.
            _ if answers.is_down() => {
                count_it();
                let is_set = matches!(does, Does::Sets) && answers.knows_set(&key) && sets.len() < MOST_SETS;
                let said = match (&does, &before) {
                    (Does::Reads { .. }, _) => answers.get_any(&key),
                    (Does::FoundRows, Before::Given(Some(count), _)) => Some(Said { rows: Arc::clone(count), count: None }),
                    _ => None,
                };
                before = Before::Given(said.as_ref().and_then(|said| said.count.clone()), String::new());
                if is_set {
                    sets.push(text);
                    say(out, &ok_packet())?;
                } else if let Some(said) = said {
                    out.write_all(&said.rows)?;
                    out.flush()?;
                } else {
                    if asks(&text) {
                        answers.miss();
                    }
                    say(out, &error_packet(1105, "HY000", "the database of this site does not answer"))?;
                }
                continue;
            }
            Does::Own => break (last, message),
            Does::Sets if sets.len() >= MOST_SETS => break (last, message),
            Does::Sets if answers.knows_set(&key) => {
                count_it();
                sets.push(text);
                say(out, &ok_packet())?;
                continue;
            }
            Does::Reads { .. } => {
                if let Some(said) = answers.get(&key) {
                    count_it();
                    out.write_all(&said.rows)?;
                    out.flush()?;
                    before = Before::Given(said.count, text);
                    continue;
                }
            }
            Does::FoundRows => match &before {
                Before::Given(Some(count), _) => {
                    count_it();
                    out.write_all(count)?;
                    out.flush()?;
                    continue;
                }
                Before::Given(None, _) | Before::There | Before::Counts(_) => {}
            },
            Does::Sets | Does::Passes => {}
        }
        count_it();
        // From here on the database is asked.
        let fail = |out: &mut BufWriter<&UnixStream>, why: Option<RelayError>| -> io::Result<()> {
            shared.failed.fetch_add(1, Relaxed);
            target.has_failed();
            answers.miss();
            // An error is sent only when nothing of an answer was, else the app would read it as a row.
            match why {
                Some(why) => say(out, &error_packet(2006, "HY000", &format!("MySQL server has gone away: {why}"))),
                None => Ok(()),
            }
        };
        if let Err(why) = line.ready(target, &sets) {
            return fail(out, Some(why));
        }
        let server = line.used.as_ref().and_then(|used| used.conn.as_ref()).map(super::mysql::MySqlConn::server).unwrap_or_default();
        if let Some(what) = refused(text.as_bytes(), target, server) {
            shared.refused.fetch_add(1, Relaxed);
            say(out, &error_packet(1142, "42000", &format!("{what} is not run for an app of this site")))?;
            continue;
        }
        // The database counts the rows of the last statement that it saw: the one before has to be asked there too.
        if let (Does::FoundRows, Before::Given(None, counted)) = (&does, &before) {
            match line.ask(target, counted, &mut io::sink(), &mut |conn| target.wait_for(conn, input)) {
                Ok(_) => {}
                Err(Passed::Nothing(why)) => return fail(out, Some(why)),
                Err(Passed::Cut) => return fail(out, None),
            }
        }
        let writes = matches!(does, Does::Passes) && Kind::guess(&text) == Kind::Write;
        if writes {
            target.wrote(&text);
        }
        let (tick, started) = (answers.written.now(), Instant::now());
        let copy = match line.ask(target, &text, out, &mut |conn| target.wait_for(conn, input)) {
            Ok(copy) => copy,
            Err(passed) => {
                // The answer is lost, and the write may be done.
                if writes {
                    target.wrote(&text);
                }
                return fail(out, if let Passed::Nothing(why) = passed { Some(why) } else { None });
            }
        };
        let took = started.elapsed();
        // Before the app knows that it is done: what it asks next is asked after the write.
        if writes {
            target.wrote(&text);
        }
        out.flush()?;
        let is_ok = copy.as_ref().is_some_and(|copy| copy.get(4) == Some(&0));
        let whole = copy.filter(|copy| is_whole(copy));
        before = match (does, whole) {
            (Does::Sets, _) => {
                if is_ok {
                    answers.takes_set(key);
                    sets.push(text);
                    line.said = sets.len();
                }
                Before::There
            }
            (Does::Reads { tables, counts }, Some(copy)) => {
                let question = Question { flags: login.flags, charset: login.charset, sets: sets.clone(), text, counts };
                let rows: Arc<[u8]> = Arc::from(copy);
                if counts {
                    Before::Counts(Box::new(Waiting { key, question, rows, tables, tick, took }))
                } else {
                    answers.put(key, question, Said { rows, count: None }, &tables, tick, took);
                    Before::There
                }
            }
            (Does::FoundRows, Some(copy)) => {
                if let Before::Counts(waiting) = before {
                    let Waiting { key, question, rows, tables, tick, took: first } = *waiting;
                    answers.put(key, question, Said { rows, count: Some(Arc::from(copy)) }, &tables, tick, first + took);
                }
                Before::There
            }
            _ => Before::There,
        };
    };
    // The rest goes through one connection.
    if let Err(why) = line.ready(target, &sets) {
        shared.failed.fetch_add(1, Relaxed);
        target.has_failed();
        answers.miss();
        return out.write_all(&frame(begun.0.wrapping_add(1), &error_packet(2006, "HY000", &format!("MySQL server has gone away: {why}")))).and_then(|()| out.flush());
    }
    let Some(conn) = line.used.as_mut().and_then(|used| used.conn.as_mut()) else { return Ok(()) };
    if commands(input, out, conn, target, login, (shared, stream), Some(begun)).unwrap_or(false) {
        line.rest(target);
    } else {
        answers.miss();
    }
    Ok(())
}

/// Starts the thread that asks the old answers of `target` again. It ends with the target.
pub(super) fn attend(target: &Arc<Target>) {
    let Some(answers) = target.answers().cloned() else { return };
    let weak = Arc::downgrade(target);
    let mut look_at = Instant::now();
    let started = thread::Builder::new().name("azl-answers".to_string()).spawn(move || loop {
        answers.wait(Duration::from_millis(500));
        let Some(target) = weak.upgrade() else { return };
        if answers.is_down() {
            continue;
        }
        if Instant::now() >= look_at && answers.take_look() {
            let behind = behind(&target).ok();
            if behind.is_none() {
                look_at = Instant::now() + LOOK_AGAIN;
            }
            answers.set_behind(behind);
        }
        round(&target, &answers);
        drop(target);
        // A write of many statements comes as one round.
        thread::sleep(Duration::from_millis(20));
    });
    drop(started);
}

/// What stands behind the tables of the database.
fn behind(target: &Arc<Target>) -> Result<Behind, RelayError> {
    let mut line = Line::new(Login { flags: 0, charset: 45, deprecate_eof: false });
    line.ready(target, &[])?;
    let mut names = |sql: &str| -> Result<HashSet<String>, RelayError> {
        let conn = line.used.as_mut().and_then(|used| used.conn.as_mut()).ok_or_else(|| RelayError::Io("the connection is gone".to_string()))?;
        Ok(dialect::lines(&conn.com_query(sql, MOST_NAMES)?.rows)?.into_iter().map(|name| name.to_ascii_lowercase()).collect())
    };
    let views = names("SELECT table_name FROM information_schema.views WHERE table_schema = DATABASE()")?;
    let mut more = names("SELECT event_object_table FROM information_schema.triggers WHERE trigger_schema = DATABASE()")?;
    more.extend(names("SELECT referenced_table_name FROM information_schema.referential_constraints WHERE constraint_schema = DATABASE() AND NOT (delete_rule IN ('RESTRICT', 'NO ACTION') AND update_rule IN ('RESTRICT', 'NO ACTION'))")?);
    line.rest(target);
    Ok(Behind { views, more })
}

/// Asks again what is old, all at the same time as far as there are connections.
fn round(target: &Arc<Target>, answers: &Answers) {
    let old = answers.take_old(MOST_ROUND);
    if old.is_empty() {
        return;
    }
    // Two connections at least stay for the visitors.
    let workers = old.len().div_ceil(2).min(MOST_WORKERS).min(target.most().saturating_sub(2)).max(1);
    let queue = Mutex::new(old.into_iter());
    let work = || {
        let mut line: Option<(Line, Vec<String>)> = None;
        let mut is_down = false;
        loop {
            let Some((key, question)) = queue.lock().unwrap_or_else(PoisonError::into_inner).next() else { break };
            let tick = answers.written.now();
            let said = if is_down { Ok(None) } else { again(target, &question, &mut line) };
            // The others are given back unasked.
            is_down |= said.is_err();
            answers.came(&key, tick, said.unwrap_or_default());
        }
        if let Some((line, _)) = line.filter(|_| !is_down) {
            line.rest(target);
        }
    };
    thread::scope(|scope| {
        for _ in 1..workers {
            if thread::Builder::new().name("azl-answers-again".to_string()).spawn_scoped(scope, work).is_err() {
                break;
            }
        }
        work();
    });
}

/// The answer to `question` as it is now; `None` when it is one that is not kept.
fn again(target: &Arc<Target>, question: &Question, kept: &mut Option<(Line, Vec<String>)>) -> Result<Option<Said>, RelayError> {
    let login = Login { flags: question.flags, charset: question.charset, deprecate_eof: false };
    if kept.as_ref().is_none_or(|(line, sets)| line.login != login || *sets != question.sets) {
        if let Some((line, _)) = kept.take() {
            line.rest(target);
        }
        let mut line = Line::new(login);
        line.ready(target, &question.sets)?;
        *kept = Some((line, question.sets.clone()));
    }
    let Some((line, _)) = kept.as_mut() else { return Ok(None) };
    let until = Instant::now() + PATIENCE;
    let mut wait = |conn: &mut super::mysql::MySqlConn| -> Result<(), RelayError> {
        while !conn.ready(Duration::from_secs(1))? {
            if Instant::now() >= until {
                return Err(RelayError::Timeout("the database did not answer in time".to_string()));
            }
        }
        Ok(())
    };
    let mut ask = |text: &str| match line.ask(target, text, &mut io::sink(), &mut wait) {
        Ok(copy) => Ok(copy.filter(|copy| is_whole(copy)).map(Arc::<[u8]>::from)),
        Err(Passed::Nothing(why)) => Err(why),
        Err(Passed::Cut) => Err(RelayError::Io("the answer was cut".to_string())),
    };
    let Some(rows) = ask(&question.text)? else { return Ok(None) };
    let count = if question.counts { ask(COUNT)? } else { None };
    Ok(Some(Said { rows, count }))
}

#[cfg(test)]
#[path = "everybody_test.rs"]
mod tests;
