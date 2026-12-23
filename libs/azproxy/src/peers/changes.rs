//! What a change of a site means for what is kept, on every server of a network: pages ([`crate::kept`]) and answers of a database
//! ([`crate::answers`]).
//!
//! A line is a site and what changed. For the answers: `SITE t TABLE[,TABLE]` tables were written (`SITE t *` nobody can say which ones), `SITE r
//! TABLE COLUMN VALUE` rows of one table were. For the pages: `SITE s` something was written that pages show, `SITE p PATH` one page is old. For
//! both: `SITE *`, and `* *` for every site. Each part is percent-encoded, so no name ends a line. How the lines travel and that none is missed
//! is the matter of [`super::numbers`], and [`super::told`] sends them.
//!
//! An app writes tables with nearly every page that it makes (a count of views, a value that it keeps for an hour), so the tables alone make no
//! page old on another server: the pages of all servers would be made again for ever.
//!
//! [`Changes::judge`] says of a kept thing whether it still holds, from what it is and the [`Seen`] from before its first question to the
//! database. It never looks at an age.

use std::{collections::HashMap, sync::Arc};

use super::numbers::{Gap, Number, Numbers, Seen, Since, Turn, Word, MOST_LINES, MOST_LINE_BYTES};
use crate::sqlgate::resultcache::Tables;

/// The tables of one line, and the bytes of a value; more is told as less exact.
const MOST_TABLES: usize = 64;
const MOST_VALUE_BYTES: usize = 64;
/// The most bytes of one name.
const MOST_NAME_BYTES: usize = 2_048;
/// The tables and the pages of one site that are noted one by one, and the sites. Beyond them a change counts for more than it touched.
const MOST_NAMES: usize = 4_096;
const MOST_SITES: usize = 4_096;

/// What changed at a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Tables were written, with names in small letters as the statements were read. This is for the answers of the database.
    Tables(Tables),
    Row { table: String, column: String, value: String },
    /// Something was written that pages show, and which ones is not said.
    Shown,
    /// The address of a page, percent-encoded as visitors ask for it.
    Page(String),
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The host of the site; `*` for all of them.
    pub site: String,
    pub what: What,
}

fn encoded(text: &str, out: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/$:=&?".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
}

fn decoded(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        out.push(u8::try_from(digit()? * 16 + digit()?).ok()?);
    }
    String::from_utf8(out).ok().filter(|text| !text.is_empty() && text.len() <= MOST_NAME_BYTES)
}

impl Change {
    #[must_use]
    pub fn all(site: &str) -> Change {
        Change { site: site.to_string(), what: What::All }
    }

    /// The change as a line. What does not fit into one is said as something larger that has it in it.
    #[must_use]
    pub fn line(&self) -> String {
        let fits = |name: &str| !name.is_empty() && name.len() <= MOST_NAME_BYTES;
        let mut out = String::new();
        if self.site == "*" {
            return "* *".to_string();
        }
        encoded(&self.site, &mut out);
        match &self.what {
            What::Tables(Tables::Known(tables)) if !tables.is_empty() && tables.len() <= MOST_TABLES && tables.iter().all(|table| fits(table)) => {
                for (at, table) in tables.iter().enumerate() {
                    out.push_str(if at == 0 { " t " } else { "," });
                    encoded(table, &mut out);
                }
            }
            What::Shown => out.push_str(" s"),
            What::Row { table, column, value } if fits(table) => {
                let is_short = fits(column) && !value.is_empty() && value.len() <= MOST_VALUE_BYTES;
                out.push_str(if is_short { " r " } else { " t " });
                encoded(table, &mut out);
                for part in [column, value].into_iter().filter(|_| is_short) {
                    out.push(' ');
                    encoded(part, &mut out);
                }
            }
            What::Tables(_) | What::Row { .. } => out.push_str(" t *"),
            What::Page(path) if fits(path) => {
                out.push_str(" p ");
                encoded(path, &mut out);
            }
            What::Page(_) => out.push_str(" s"),
            What::All => out.push_str(" *"),
        }
        if out.len() > MOST_LINE_BYTES {
            // Never nothing: a change that nobody hears of is an old page for ever.
            return Change::all(if self.site.len() <= MOST_NAME_BYTES { &self.site } else { "*" }).line();
        }
        out
    }

    /// Reads a line. One that cannot be read counts for everything: it was a change, and which one is not known.
    #[must_use]
    pub fn read(line: &str) -> Change {
        Change::parse(line).unwrap_or_else(|| Change::all("*"))
    }

    fn parse(line: &str) -> Option<Change> {
        let parts: Vec<&str> = line.split(' ').collect();
        let what = match parts.as_slice() {
            ["*", "*"] => return Some(Change::all("*")),
            [_, "*"] => What::All,
            [_, "s"] => What::Shown,
            // A star in a name is encoded, so this one is none.
            [_, "t", "*"] => What::Tables(Tables::Unknown),
            [_, "t", tables] => What::Tables(Tables::Known(tables.split(',').map(decoded).collect::<Option<_>>()?)),
            [_, "r", table, column, value] => What::Row { table: decoded(table)?, column: decoded(column)?, value: decoded(value)? },
            [_, "p", path] => What::Page(decoded(path)?),
            _ => return None,
        };
        Some(Change { site: decoded(parts[0])?, what })
    }
}

/// The last number of each server that touched something.
#[derive(Clone, Debug, Default)]
struct Last(Vec<(Arc<str>, u64)>);

impl Last {
    fn raise(&mut self, origin: &Arc<str>, number: u64) {
        match self.0.iter_mut().find(|(have, _)| have == origin) {
            Some((_, last)) => *last = (*last).max(number),
            None => self.0.push((Arc::clone(origin), number)),
        }
    }

    fn raise_all(&mut self, other: &Last) {
        other.0.iter().for_each(|(origin, number)| self.raise(origin, *number));
    }

    fn is_after(&self, after: &[(Arc<str>, u64)]) -> bool {
        self.0.iter().any(|(origin, number)| after.iter().any(|(have, seen)| have == origin && number > seen))
    }

    fn forget(&mut self, origin: &str) {
        self.0.retain(|(have, _)| &**have != origin);
    }
}

/// A kept thing, as far as a change can touch it.
#[derive(Clone, Copy, Debug)]
pub enum Of<'a> {
    /// A page, by its address.
    Page(&'a str),
    /// An answer of the database, by the tables that it was made of.
    Answer(&'a Tables),
}

/// What was touched at one site.
#[derive(Debug, Default)]
struct Touched {
    all: Last,
    /// Every page.
    shown: Last,
    /// Any table, for what was made of tables that nobody could name; and all of them, by a write that nobody could read.
    some_table: Last,
    every_table: Last,
    tables: HashMap<String, Last>,
    pages: HashMap<String, Last>,
}

/// Notes a name; when there are too many, all of them count as touched by the last one of each server.
fn raise(names: &mut HashMap<String, Last>, all: &mut Last, name: &str, origin: &Arc<str>, number: u64) {
    if names.len() >= MOST_NAMES && !names.contains_key(name) {
        names.drain().for_each(|(_, last)| all.raise_all(&last));
    }
    names.entry(name.to_string()).or_default().raise(origin, number);
}

impl Touched {
    fn note(&mut self, what: &What, origin: &Arc<str>, number: u64) {
        match what {
            What::All => self.all.raise(origin, number),
            What::Shown => self.shown.raise(origin, number),
            What::Page(path) => raise(&mut self.pages, &mut self.shown, path, origin, number),
            What::Tables(Tables::Known(tables)) => tables.iter().for_each(|table| self.table(table, origin, number)),
            What::Tables(Tables::Unknown) => {
                self.some_table.raise(origin, number);
                self.every_table.raise(origin, number);
            }
            // Whoever knows its rows is told of the line itself ([`Changes::hear`]); here a row is its table.
            What::Row { table, .. } => self.table(table, origin, number),
        }
    }

    fn table(&mut self, table: &str, origin: &Arc<str>, number: u64) {
        self.some_table.raise(origin, number);
        raise(&mut self.tables, &mut self.every_table, table, origin, number);
    }

    fn lasts(&mut self) -> impl Iterator<Item = &mut Last> {
        [&mut self.all, &mut self.shown, &mut self.some_table, &mut self.every_table].into_iter().chain(self.tables.values_mut()).chain(self.pages.values_mut())
    }
}

/// Whether a kept thing still holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    Yes,
    /// Something that it was made of has changed.
    No,
    /// A change was announced that has not come: it is asked for, and until then nobody knows.
    Unsure,
}

/// What a server told, for whoever keeps something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// The changes that were not known, each once.
    pub changes: Vec<Change>,
    /// Something was missed for good: whatever is kept is to be judged again ([`Changes::judge`]).
    pub judge_all: bool,
}

/// The changes of all servers of a network, as this one knows them.
#[derive(Debug)]
pub struct Changes {
    numbers: Numbers,
    everything: Last,
    sites: HashMap<String, Touched>,
}

impl Changes {
    #[must_use]
    pub fn new(own: &str, boot: u64) -> Changes {
        Changes { numbers: Numbers::new(own, boot), everything: Last::default(), sites: HashMap::new() }
    }

    fn touch(&mut self, change: &Change, origin: &Arc<str>, number: u64) {
        if change.site == "*" || (self.sites.len() >= MOST_SITES && !self.sites.contains_key(&change.site)) {
            return self.everything.raise(origin, number);
        }
        self.sites.entry(change.site.clone()).or_default().note(&change.what, origin, number);
    }

    fn forget(&mut self, origin: &str) {
        self.everything.forget(origin);
        self.sites.values_mut().flat_map(Touched::lasts).for_each(|last| last.forget(origin));
    }

    /// Notes changes that happened here. The word is what the others are told, and its last number is the one for the visitor who made them.
    /// More than fit into one word count as a change of all of their sites.
    pub fn note(&mut self, changes: &[Change]) -> Option<Word> {
        let fewer: Vec<Change>;
        let mut changes = changes;
        if changes.len() > MOST_LINES {
            let mut sites: Vec<&str> = changes.iter().map(|change| change.site.as_str()).collect();
            sites.sort_unstable();
            sites.dedup();
            fewer = if sites.len() > MOST_LINES { vec![Change::all("*")] } else { sites.into_iter().map(Change::all).collect() };
            changes = &fewer;
        }
        // What the others read is what is noted here: a line that says more than the change counts for more here too.
        let lines: Vec<String> = changes.iter().map(Change::line).collect();
        let word = self.numbers.note(lines)?;
        let own = Arc::clone(self.numbers.own());
        (word.first..).zip(&word.lines).for_each(|(number, line)| self.touch(&Change::read(line), &own, number));
        Some(word)
    }

    /// Another server tells what changed there.
    pub fn hear(&mut self, word: &Word) -> Heard {
        let news = self.numbers.hear(word);
        if news.turn == Turn::Again {
            self.forget(&word.origin);
        }
        let mut changes = Vec::new();
        for (number, line) in news.lines {
            let change = Change::read(&line);
            self.touch(&change, &word.origin, number);
            changes.push(change);
        }
        Heard { changes, judge_all: news.turn != Turn::Same }
    }

    /// Another server says its start and its last number. `true` when whatever is kept is to be judged again.
    pub fn hear_of(&mut self, origin: &Arc<str>, boot: u64, last: u64) -> bool {
        let turn = self.numbers.hear_of(origin, boot, last);
        if turn == Turn::Again {
            self.forget(origin);
        }
        turn != Turn::Same
    }

    /// The server of the gap has those lines no more, or does not answer: whatever is kept is to be judged again after this.
    pub fn give_up(&mut self, gap: &Gap) {
        self.numbers.give_up(gap);
    }

    /// Names the servers that are in the network still.
    pub fn keep(&mut self, is_there: impl Fn(&str) -> bool) {
        self.numbers.keep(is_there);
    }

    #[must_use]
    pub fn numbers(&self) -> &Numbers {
        &self.numbers
    }

    /// What is known now. Whoever makes something takes it BEFORE the first question to the database.
    #[must_use]
    pub fn seen(&self) -> Seen {
        self.numbers.seen()
    }

    /// Whether this server knows of the change: else the visitor who made it is not answered from memory here.
    #[must_use]
    pub fn knows(&self, number: &Number) -> bool {
        self.numbers.knows(number)
    }

    /// Whether something of `site` still holds that was made when `seen` was known.
    #[must_use]
    pub fn judge(&self, seen: &Seen, site: &str, of: Of<'_>) -> Holds {
        let Since::After(after) = self.numbers.since(seen) else { return Holds::No };
        let is_touched = self.everything.is_after(&after)
            || self.sites.get(site).is_some_and(|touched| {
                let named = |last: Option<&Last>| last.is_some_and(|last| last.is_after(&after));
                touched.all.is_after(&after)
                    || match of {
                        Of::Page(page) => touched.shown.is_after(&after) || named(touched.pages.get(page)),
                        Of::Answer(Tables::Known(tables)) => touched.every_table.is_after(&after) || tables.iter().any(|table| named(touched.tables.get(table))),
                        Of::Answer(Tables::Unknown) => touched.some_table.is_after(&after),
                    }
            });
        match (is_touched, self.numbers.has_gaps()) {
            (true, _) => Holds::No,
            (false, true) => Holds::Unsure,
            (false, false) => Holds::Yes,
        }
    }

    /// [`Changes::judge`] of an answer, for whoever has no use for the difference.
    #[must_use]
    pub fn is_good(&self, seen: &Seen, site: &str, tables: &Tables) -> bool {
        self.judge(seen, site, Of::Answer(tables)) == Holds::Yes
    }
}

#[cfg(test)]
#[path = "changes_test.rs"]
mod tests;
