//! The text of a mysqldump on its way into a server. A dump of several databases names them in
//! lines of their own (`DROP DATABASE`, `CREATE DATABASE`, `USE`). A restore into one named database
//! must not run them on another, and a restore test gives every database a scratch name.
//!
//! A line decides something only where a statement starts: at the top, and behind a line that ended with
//! the mark (`;`, or `;;` around routines). The lines within a statement go where its first line went. The
//! body of a routine can hold any words, `USE shop;` in a comment among them, and they decide nothing.
//! mysqldump writes the line breaks of data as `\n`, and ends each statement at the end of a line.
//!
//! This reads the dumps of mysqldump and mariadb-dump. It is no wall against a dump that somebody
//! forged: `DELETE FROM other.t` is SQL like any other, and only the rights of the database user stop it. What
//! this does refuse are forms that mysqldump never writes and that would lead the lines behind them into
//! another database, and `LOAD DATA`, which asks for a file. Three other things are walls. The client runs with
//! `--binary-mode`, so no line of a dump is a command of the client (`\!` starts a shell). It runs with
//! `--local-infile=0`, so it sends no file of this computer to the server, also when the statement stands
//! behind another one in the same line, where this does not see it. And a restore and its
//! test refuse a user that reaches other databases ([`super::proof`]). `--one-database` of the client
//! is not used: with `--binary-mode` it does not see `USE`, and lets every statement through.

use std::io::{self, Write};

/// How much of a line is looked at before it goes on. The lines this changes are shorter.
const LOOK: usize = 8192;
/// The most databases of one dump.
const DATABASES_MAX: usize = 10_000;

static LOST: &str = "a statement of the dump does not end the way mysqldump ends it";
static ASKS_FOR_A_FILE: &str =
    "the dump asks for a file (LOAD DATA). mysqldump writes no such statement, so somebody else wrote this backup or changed it";

/// What happens to the lines that name a database.
pub enum Mode {
    /// Only the statements of this database go on, without the lines that name one: they run in the
    /// database the client is started with. A dump of one database, which names none, goes on whole.
    Pick(String),
    /// The databases get the names `<base>_1`, `<base>_2`, ... The ones of the server itself are left
    /// out, and so is what could reach out of the copy or is not there on a server for tests: events
    /// (they would run), views, and foreign keys into another database.
    Rename(String),
}

/// Where the lines of a statement go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Pass,
    Drop,
}

/// Passes a dump on, statement by statement.
pub struct SqlLines<W: Write> {
    out: W,
    mode: Mode,
    /// The start of a line that is not decided yet.
    start: Vec<u8>,
    /// Past the start of a line.
    inside: bool,
    /// Where the line that goes by goes.
    line: Fate,
    /// The statement whose lines go by; `None` between two statements.
    statement: Option<Fate>,
    /// The statement makes a table: its foreign keys can lead into another database.
    table: bool,
    skip_database: bool,
    /// What ends a statement: `;`, or `;;` around a routine.
    mark: String,
    /// The lines that go by are a comment of its own, up to the line that ends with `*/`.
    comment: bool,
    /// The last bytes of the line that goes by.
    tail: Vec<u8>,
    /// The databases the dump names with `USE`, and the names they got.
    pub databases: Vec<(String, String)>,
    /// `CREATE TABLE` statements that went on.
    pub tables: u64,
    /// Triggers and functions stay out of a scratch copy too: a server with a binary log lets only a
    /// powerful user make them.
    pub without_triggers: bool,
    /// Events, views, foreign keys and the like that were left out of a scratch copy.
    pub left_out: u64,
    /// Why the dump was not passed on.
    pub refused: Option<&'static str>,
    /// The collations that the server knows. Empty when it did not say: then every name stays.
    pub known: Vec<String>,
    /// The collations that the server does not know and that got the name of another one.
    pub replaced: Vec<String>,
    /// The statement that goes by names collations: a table, the settings of a database or of the session. The rows never do.
    names: bool,
}

/// The collation that stands for `name`: the server knows `<character set>_unicode_ci`, and the two ignore the same, case and accents. A
/// name that tells one of them apart stays, for the server to refuse: with another one two rows could count as one.
fn stand_in(name: &str, known: &[String]) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let (set, rest) = name.split_once('_')?;
    // MariaDB lists its newest ones without the character set.
    let is_known = known.iter().any(|one| one.eq_ignore_ascii_case(&name) || one.eq_ignore_ascii_case(rest));
    let nearest = format!("{set}_unicode_ci");
    (!is_known && name.ends_with("_ci") && !name.contains("_as_") && known.contains(&nearest)).then_some(nearest)
}

/// The line with a name the server knows behind each `COLLATE` (and in `SET collation_connection = `). What is in quotes stays as it is.
fn with_known(line: &[u8], known: &[String], replaced: &mut Vec<String>) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(line).ok()?;
    let (mut out, mut from, mut at) = (String::new(), 0, 0);
    // Whether the last word asks for a name, with nothing but spaces and an equals sign behind it.
    let mut asks = false;
    while let Some(c) = text.get(at..)?.chars().next() {
        if matches!(c, '\'' | '"' | '`') {
            let mut escaped = false;
            let end = text.get(at + 1..)?.char_indices().find(|(_, inner)| {
                let ends = *inner == c && !escaped;
                escaped = *inner == '\\' && !escaped && c != '`';
                ends
            });
            // A quote written twice is two strings side by side, which is the same for this.
            (at, asks) = (end.map_or(text.len(), |(len, _)| at + 1 + len + 1), false);
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let len = text.get(at..)?.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(text.len() - at);
            let word = text.get(at..at + len)?;
            if let Some(nearest) = stand_in(word, known).filter(|_| asks) {
                out.push_str(text.get(from..at)?);
                out.push_str(&nearest);
                from = at + len;
                if !replaced.iter().any(|one| one == word) {
                    replaced.push(word.to_string());
                }
            }
            asks = ["COLLATE", "COLLATION_CONNECTION", "COLLATION_DATABASE"].iter().any(|one| word.eq_ignore_ascii_case(one));
            at += len;
        } else {
            asks = asks && (c == '=' || c.is_ascii_whitespace());
            at += c.len_utf8();
        }
    }
    out.push_str(text.get(from..)?);
    (from > 0).then(|| out.into_bytes())
}

/// Whether the words start with these, in capitals or not. `DATABASE` and `SCHEMA` are the same word.
fn starts(words: &str, wanted: &str) -> bool {
    let upper = words.get(..words.len().min(40)).map_or_else(|| words.chars().take(40).collect::<String>(), str::to_string).to_ascii_uppercase();
    upper.split_whitespace().collect::<Vec<_>>().join(" ").replace("SCHEMA", "DATABASE").starts_with(wanted)
}

/// The line without its first `DEFINER=`name`@`host``: a scratch copy belongs to the user that makes
/// it, and only a powerful user may name another one.
fn without_definer(line: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(line).ok()?;
    let at = text.find("DEFINER=`")?;
    let mut rest = text.get(at + "DEFINER=".len()..)?;
    for part in 0..2 {
        if part == 1 {
            rest = rest.strip_prefix('@')?;
        }
        let inner = rest.strip_prefix('`')?;
        // A backtick in a name is written twice.
        let mut end = 0;
        loop {
            end += inner.get(end..)?.find('`')?;
            if inner.get(end + 1..)?.starts_with('`') {
                end += 2;
            } else {
                break;
            }
        }
        rest = inner.get(end + 1..)?;
    }
    Some(format!("{}{rest}", text.get(..at)?).into_bytes())
}

/// A statement that is for the whole server and not for a database: the position of its replication,
/// its settings, whether this session is logged. A restore of a database sets none of them.
fn for_the_server(words: &str) -> bool {
    starts(words, "SET GLOBAL")
        || starts(words, "SET @@GLOBAL")
        || starts(words, "SET @@SESSION.SQL_LOG_BIN")
        || starts(words, "CHANGE MASTER")
        || starts(words, "CHANGE REPLICATION")
        || starts(words, "STOP ")
        || starts(words, "START SLAVE")
        || starts(words, "START REPLICA")
}

/// Whether the line starts an event, or a view as mysqldump writes it: a stand-in with the columns
/// first, which stays, and at the end the statement that takes it away and the view itself.
fn is_event_or_view(words: &str, line: &[u8]) -> bool {
    let head = String::from_utf8_lossy(line.get(..line.len().min(1024)).unwrap_or(&[])).to_string();
    let event = starts(words, "CREATE") && !starts(words, "CREATE TABLE") && head.contains("EVENT `");
    event || starts(words, "CREATE ALGORITHM=") || starts(words, "DROP VIEW") || (starts(words, "DROP TABLE") && head.starts_with("/*!50001"))
}

fn is_trigger_or_function(words: &str) -> bool {
    let head = words.chars().take(1024).collect::<String>().to_ascii_uppercase();
    starts(words, "CREATE") && !starts(words, "CREATE TABLE") && (head.contains(" TRIGGER ") || head.contains(" FUNCTION `"))
}

/// `  CONSTRAINT ... FOREIGN KEY (`a`) REFERENCES `other`.`t` (`id`),` as the plain key `  KEY (`a`),`.
/// `None` for one that stays in its database.
fn without_reference(line: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(line).ok()?;
    let (before, after) = text.split_once(" REFERENCES ")?;
    let (_, columns) = before.split_once(" FOREIGN KEY ")?;
    // The name of the other table, and whether a dot follows the first part of it.
    let rest = after.strip_prefix('`')?;
    let mut end = 0;
    loop {
        end += rest.get(end..)?.find('`')?;
        if rest.get(end + 1..)?.starts_with('`') {
            end += 2;
        } else {
            break;
        }
    }
    if !rest.get(end + 1..)?.starts_with('.') {
        return None;
    }
    let comma = if text.trim_end().ends_with(',') { "," } else { "" };
    Some(format!("  KEY {columns}{comma}\n").into_bytes())
}

/// The words of a statement, without the comment that hides it from old servers.
fn statement(line: &[u8]) -> String {
    let text = String::from_utf8_lossy(line).to_string();
    let text = text.trim_start();
    match text.strip_prefix("/*!").or_else(|| text.strip_prefix("/*M!")) {
        Some(rest) => rest.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start().to_string(),
        None => text.to_string(),
    }
}

/// `ALTER DATABASE `shop` CHARACTER SET ...` without the name.
fn without_name(line: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(line).to_string();
    let Some((before, rest)) = text.split_once('`') else {
        return line.to_vec();
    };
    let mut after = rest;
    while let Some(at) = after.find('`') {
        after = after.get(at + 1..).unwrap_or("");
        match after.strip_prefix('`') {
            Some(more) => after = more,
            None => return format!("{before}{after}").into_bytes(),
        }
    }
    line.to_vec()
}

/// The letters a statement starts with, as capitals: `USE` for `use/* x */shop;` too.
fn first_word(words: &str) -> String {
    words.chars().take_while(char::is_ascii_alphabetic).take(20).collect::<String>().to_ascii_uppercase()
}

/// The name in ``USE `shop`;``, or in `USE mysql;` as mariadb-dump writes it for the tables of the users.
/// `None` for every other form: a comment in it, or more behind it.
fn used_name(words: &str) -> Option<String> {
    let name = words.get(3..)?.strip_prefix([' ', '\t'])?.trim().strip_suffix(';')?.trim_end();
    if name.starts_with('`') {
        let inner = quoted_name(name)?;
        return (format!("`{}`", inner.replace('`', "``")) == name).then_some(inner);
    }
    let good = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'));
    good.then(|| name.to_string())
}

/// The name between the first backticks.
fn quoted_name(text: &str) -> Option<String> {
    let rest = text.split_once('`')?.1;
    let mut name = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' && chars.next_if_eq(&'`').is_none() {
            return Some(name);
        }
        name.push(c);
    }
    None
}

/// A line between two statements that is none itself: empty, a comment, or the line with which
/// mariadb-dump tells its client that no command of the shell will follow.
fn is_no_statement(line: &[u8]) -> bool {
    let line = line.trim_ascii();
    line.is_empty() || line.starts_with(b"--") || line.starts_with(b"#") || line.starts_with(b"/*M!999999")
}

/// Whether a line starts a comment that is no statement: `/* ... */`. The ones with `!` hold statements
/// for the servers that understand them.
fn starts_comment(line: &[u8]) -> bool {
    line.starts_with(b"/*") && !line.starts_with(b"/*!") && !line.starts_with(b"/*M!")
}

/// Whether a line can only be the start of a statement of its own. Seen within another one, the end
/// of that one was missed.
fn is_surely_a_start(line: &[u8]) -> bool {
    let heads: [&[u8]; 7] =
        [b"CREATE TABLE `", b"INSERT INTO `", b"LOCK TABLES `", b"USE `", b"CREATE DATABASE ", b"DROP DATABASE ", b"/*!40000 DROP DATABASE "];
    heads.iter().any(|head| line.starts_with(head))
}

impl<W: Write> SqlLines<W> {
    pub fn new(out: W, mode: Mode) -> SqlLines<W> {
        SqlLines {
            out,
            mode,
            start: Vec::new(),
            inside: false,
            line: Fate::Pass,
            statement: None,
            table: false,
            skip_database: false,
            mark: ";".to_string(),
            comment: false,
            tail: Vec::new(),
            databases: Vec::new(),
            tables: 0,
            without_triggers: false,
            left_out: 0,
            refused: None,
            known: Vec::new(),
            replaced: Vec::new(),
            names: false,
        }
    }

    fn refuse(&mut self, why: &'static str) -> io::Result<()> {
        self.refused = Some(why);
        Err(io::Error::other(why))
    }

    fn routine(&self) -> bool {
        self.mark != ";"
    }

    fn put(&mut self, fate: Fate, line: &[u8]) -> io::Result<()> {
        self.line = fate;
        if fate == Fate::Pass && self.names && !self.known.is_empty() {
            if let Some(line) = with_known(line, &self.known, &mut self.replaced) {
                return self.out.write_all(&line);
            }
        }
        match fate {
            Fate::Pass => self.out.write_all(line),
            Fate::Drop => Ok(()),
        }
    }

    /// Decides about the line that starts with `self.start`, and writes that start or what stands for it.
    fn decide(&mut self) -> io::Result<()> {
        let line = std::mem::take(&mut self.start);
        self.names = self.names && self.statement.is_some();
        let other = if self.skip_database { Fate::Drop } else { Fate::Pass };
        if let Some(fate) = self.statement {
            return self.go_on(fate, line);
        }
        if is_no_statement(&line) {
            return self.put(other, &line);
        }
        if starts_comment(&line) {
            self.comment = true;
            self.statement = Some(other);
            return self.comment_line(other, &line);
        }
        let words = statement(&line);
        if words.get(..10).is_some_and(|w| w.eq_ignore_ascii_case("DELIMITER ")) {
            self.mark = words.get(10..).unwrap_or("").trim().to_string();
            return if self.mark.is_empty() { self.refuse(LOST) } else { self.put(other, &line) };
        }
        self.table = false;
        let (fate, line) = self.judge(&words, line)?;
        self.statement = Some(fate);
        self.names = self.table || (!self.routine() && (starts(&words, "ALTER DATABASE") || first_word(&words) == "SET"));
        self.put(fate, &line)
    }

    /// A line of a comment of its own. The comment ends its line: a statement behind it would go by
    /// unseen, and so would one past the part of the line that is looked at.
    fn comment_line(&mut self, fate: Fate, line: &[u8]) -> io::Result<()> {
        let text = line.trim_ascii_end();
        let end = text.windows(2).position(|two| two == b"*/");
        if line.len() >= LOOK || end.is_some_and(|at| at + 2 != text.len()) {
            return self.refuse(LOST);
        }
        self.put(fate, line)
    }

    /// A further line of a statement.
    fn go_on(&mut self, fate: Fate, mut line: Vec<u8>) -> io::Result<()> {
        if self.comment {
            return self.comment_line(fate, &line);
        }
        if !self.routine() && is_surely_a_start(&line) {
            // Going on would lose what follows without a word, or put it where it does not belong.
            return self.refuse(LOST);
        }
        if fate == Fate::Pass && self.table && matches!(self.mode, Mode::Rename(_)) && line.starts_with(b"  CONSTRAINT ") {
            if let Some(key) = without_reference(&line) {
                self.left_out += 1;
                line = key;
            }
        }
        self.put(fate, &line)
    }

    /// What happens to the statement that starts with this line, and the line as it goes on.
    fn judge(&mut self, words: &str, mut line: Vec<u8>) -> io::Result<(Fate, Vec<u8>)> {
        let first = first_word(words);
        if first == "LOAD" {
            return self.refuse(ASKS_FOR_A_FILE).map(|()| (Fate::Drop, Vec::new()));
        }
        if !self.routine() && first == "USE" {
            return self.use_database(words);
        }
        if self.skip_database {
            return Ok((Fate::Drop, line));
        }
        let scratch = matches!(self.mode, Mode::Rename(_));
        if scratch && (is_event_or_view(words, &line) || (self.without_triggers && is_trigger_or_function(words))) {
            // A view is taken away and made in two statements.
            self.left_out += u64::from(!starts(words, "DROP"));
            return Ok((Fate::Drop, line));
        }
        // The database is there already, or the line with USE makes it under its scratch name. mysqldump
        // writes none of these around a routine: there such a line is one of its body.
        if !self.routine() && (starts(words, "DROP DATABASE") || starts(words, "CREATE DATABASE") || for_the_server(words)) {
            return Ok((Fate::Drop, line));
        }
        if starts(words, "ALTER DATABASE") {
            // It sets the character set around a routine or an event. Without the name it is for the
            // database in use.
            line = without_name(&line);
        } else if line.starts_with(b"CREATE TABLE ") {
            // One in a comment for newer servers stands in for a view.
            self.table = true;
            self.tables += 1;
        }
        if scratch && starts(words, "CREATE") {
            line = without_definer(&line).unwrap_or(line);
        }
        Ok((Fate::Pass, line))
    }

    fn use_database(&mut self, words: &str) -> io::Result<(Fate, Vec<u8>)> {
        let Some(name) = used_name(words) else {
            return self.refuse("a line of the dump names a database in a way this program does not read").map(|()| (Fate::Drop, Vec::new()));
        };
        let known = self.databases.iter().find(|(from, _)| *from == name).map(|(_, to)| to.clone());
        if known.is_none() && self.databases.len() >= DATABASES_MAX {
            return self.refuse("the dump holds too many databases").map(|()| (Fate::Drop, Vec::new()));
        }
        let base = match &self.mode {
            Mode::Pick(target) => {
                self.skip_database = name != *target;
                if known.is_none() {
                    self.databases.push((name.clone(), name));
                }
                return Ok((Fate::Drop, Vec::new()));
            }
            Mode::Rename(base) => base.clone(),
        };
        self.skip_database = matches!(name.as_str(), "mysql" | "sys" | "information_schema" | "performance_schema");
        if self.skip_database {
            return Ok((Fate::Drop, Vec::new()));
        }
        // `USE` comes again behind the tables, for the routines and the views. The line itself is
        // dropped, and this stands for it.
        let text = if let Some(to) = known {
            format!("USE `{to}`;\n")
        } else {
            let to = format!("{base}_{}", self.databases.len() + 1);
            self.databases.push((name, to.clone()));
            format!("CREATE DATABASE `{to}`;\nUSE `{to}`;\n")
        };
        self.out.write_all(text.as_bytes())?;
        Ok((Fate::Drop, Vec::new()))
    }

    /// Remembers the end of the line. A statement ends with a line that ends with the mark.
    fn pass_tail(&mut self, part: &[u8], ended: bool) {
        self.tail.extend_from_slice(part);
        let over = self.tail.len().saturating_sub(64);
        self.tail.drain(..over);
        if ended {
            let end = if self.comment { "*/" } else { self.mark.as_str() };
            if self.tail.trim_ascii_end().ends_with(end.as_bytes()) {
                self.statement = None;
                self.comment = false;
            }
            self.tail.clear();
        }
    }

    fn feed(&mut self, mut buf: &[u8]) -> io::Result<()> {
        while !buf.is_empty() {
            let end = buf.iter().position(|b| *b == b'\n').map(|at| at + 1);
            let (part, rest) = buf.split_at(end.unwrap_or(buf.len()));
            if self.inside {
                if self.line == Fate::Pass {
                    self.out.write_all(part)?;
                }
                self.pass_tail(part, end.is_some());
                self.inside = end.is_none();
                buf = rest;
                continue;
            }
            let take = part.len().min(LOOK - self.start.len().min(LOOK));
            let (head, tail) = part.split_at(take);
            self.start.extend_from_slice(head);
            let whole = end.is_some() && tail.is_empty();
            if whole || self.start.len() >= LOOK {
                let seen = self.start.clone();
                self.decide()?;
                self.pass_tail(&seen, whole);
                self.inside = !whole;
                buf = buf.get(take..).unwrap_or(&[]);
            } else {
                buf = rest;
            }
        }
        Ok(())
    }

    /// Passes on the last line, when it has no line break.
    ///
    /// # Errors
    ///
    /// As a write, and for a dump that ends within a statement that was left out.
    pub fn finish(&mut self) -> io::Result<()> {
        if !self.start.is_empty() {
            let seen = self.start.clone();
            self.decide()?;
            self.pass_tail(&seen, true);
        } else if self.inside {
            self.pass_tail(b"", true);
        }
        if self.statement == Some(Fate::Drop) && self.refused.is_none() {
            return self.refuse(LOST);
        }
        self.out.flush()
    }
}

impl<W: Write> Write for SqlLines<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.feed(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
#[path = "sql_dump_test.rs"]
mod sql_dump_test;
