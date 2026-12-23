//! The changes of each server by number, so that nobody misses one: what was told, what was heard, and what is missing. It knows no socket, no
//! clock and not what a line means (the program does).
//!
//! Each server numbers its own changes from 1 since its start (its `boot`, a random number). Who hears a number twice drops it. Who sees a gap
//! asks the server where it happened; when that one has the lines no more, or was started again, everything that was known of it before is old.
//!
//! [`Seen`] is what somebody knew at one moment: the last number of each server without a gap before it. What is made from a database carries
//! the `Seen` from before its first question, and [`Numbers::since`] says from which number on a change makes it old.
//!
//! A server speaks for itself alone. A [`Word`] does not say whose it is: that is the server that proved itself on the link over which it came
//! ([`crate::link::Link::peer`]). And what is remembered has an end, for each server and in all; what is over it is counted ([`Numbers::over`]).

use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write as _,
};

use crate::Id;

/// The own changes that are kept for a server that missed some, and the most of one word.
const MOST_KEPT: usize = 4_096;
pub const MOST_LINES: usize = 1_024;
/// The most bytes of a line.
pub const MOST_LINE_BYTES: usize = 32 * 1024;
/// The pieces behind a gap that are held for one server. One more is not taken: it is asked for with the gap.
const MOST_PIECES: usize = 64;
/// The other servers that are remembered, also the ones that left the network. When there are more in one run of the program, everything counts as old.
pub const MOST_OTHERS: usize = 256;

/// One change of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Number {
    pub origin: Id,
    pub boot: u64,
    pub number: u64,
}

/// Changes of one server in a row, the first one with the number `first`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub boot: u64,
    pub first: u64,
    pub lines: Vec<String>,
}

fn fits(line: &str) -> bool {
    !line.is_empty() && line.len() <= MOST_LINE_BYTES && !line.contains(['\n', '\r'])
}

impl Word {
    /// The number of the last line; `None` for a word that is none.
    #[must_use]
    pub fn last(&self) -> Option<u64> {
        let more = u64::try_from(self.lines.len()).ok()?.checked_sub(1)?;
        (self.first > 0).then(|| self.first.checked_add(more)).flatten()
    }

    /// `numbered BOOT FIRST LAST`, then a line for each number.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = format!("numbered {} {} {}\n", self.boot, self.first, self.last().unwrap_or(0));
        self.lines.iter().for_each(|line| {
            // drop: nothing fails that writes to a String
            let _ = writeln!(out, "{line}");
        });
        out
    }

    /// `None` for a text that is no such word: one line too many or too few, too.
    #[must_use]
    pub fn parse(text: &str) -> Option<Word> {
        let mut lines = text.strip_suffix('\n')?.split('\n');
        let mut head = lines.next()?.strip_prefix("numbered ")?.split(' ');
        let mut number = || head.next()?.parse::<u64>().ok();
        let (boot, first, last) = (number()?, number()?, number()?);
        if head.next().is_some() {
            return None;
        }
        let lines: Vec<String> = lines.take(MOST_LINES + 1).map(str::to_string).collect();
        let word = Word { boot, first, lines };
        (word.lines.len() <= MOST_LINES && word.last() == Some(last) && word.lines.iter().all(|line| fits(line))).then_some(word)
    }
}

/// Numbers of a server that are missing here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    pub origin: Id,
    pub boot: u64,
    pub first: u64,
    pub last: u64,
}

/// What was known at one moment: for each server its start and its last number without a gap before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen(BTreeMap<Id, (u64, u64)>);

impl Seen {
    /// `SERVER BOOT NUMBER` for each server, in one line.
    #[must_use]
    pub fn text(&self) -> String {
        self.0.iter().map(|(origin, (boot, number))| format!("{origin} {boot} {number}")).collect::<Vec<_>>().join(" ")
    }

    /// `None` for a text that is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Seen> {
        let words: Vec<&str> = text.split(' ').take(3 * (MOST_OTHERS + 1) + 1).collect();
        if words.len() % 3 != 0 || words.len() > 3 * (MOST_OTHERS + 1) {
            return None;
        }
        words.chunks_exact(3).map(|words| Some((Id::parse(words.first()?)?, (words.get(1)?.parse().ok()?, words.get(2)?.parse().ok()?)))).collect::<Option<_>>().map(Seen)
    }
}

/// What the changes since a [`Seen`] can say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Since {
    /// For each server: a change counts when its number is above this one.
    After(Vec<(Id, u64)>),
    /// A change was missed for good, or a server was started again: everything of that time is old.
    Lost,
}

/// Another server, as it is known here.
#[derive(Clone, Debug)]
struct Other {
    boot: u64,
    /// What the changes up to this number were is not known.
    floor: u64,
    /// Everything between `floor` and this one was heard.
    heard: u64,
    /// The pieces behind a gap: first and last number.
    pieces: BTreeMap<u64, u64>,
    /// The last number that the server says it has.
    said: u64,
    /// It was here before with another start: whoever knows nothing of it may have missed something.
    is_again: bool,
}

impl Other {
    fn new(boot: u64, floor: u64, is_again: bool) -> Other {
        Other { boot, floor, heard: floor, pieces: BTreeMap::new(), said: floor, is_again }
    }

    /// Takes the pieces in that no gap keeps apart any more.
    fn join(&mut self) {
        while let Some((first, last)) = self.pieces.first_key_value().map(|(first, last)| (*first, *last)) {
            if first > self.heard.saturating_add(1) {
                break;
            }
            self.heard = self.heard.max(last);
            self.pieces.pop_first();
        }
    }

    fn has(&self, number: u64) -> bool {
        number <= self.heard || self.pieces.range(..=number).next_back().is_some_and(|(_, last)| *last >= number)
    }
}

/// What was new in a word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct News {
    pub lines: Vec<(u64, String)>,
    pub turn: Turn,
}

/// What a word of a server means for what was known of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    Same,
    /// The server is new here and has changes that nobody told here: whatever is kept is to be judged again.
    Met,
    /// It was started again: the same, and what was noted of its numbers before means nothing any more.
    Again,
}

/// Why something that a server said about its changes was not taken.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotHeard {
    /// It is the one with the id of this server.
    Own,
    /// It has no lines, or numbers that cannot be.
    NoNumbers,
    /// [`MOST_OTHERS`] are remembered already.
    ManyServers,
}

impl std::fmt::Display for NotHeard {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotHeard::Own => out.write_str("this server hears nothing from itself"),
            NotHeard::NoNumbers => out.write_str("the changes have no numbers"),
            NotHeard::ManyServers => write!(out, "changes of more than {MOST_OTHERS} servers"),
        }
    }
}

impl std::error::Error for NotHeard {}

/// Why changes get no number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoWord {
    /// There are none.
    Empty,
    /// More than [`MOST_LINES`].
    TooMany,
    /// This one of them, counted from 0, is empty, too long, or no single line.
    Line(usize),
}

impl std::fmt::Display for NoWord {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoWord::Empty => out.write_str("there is no change to tell"),
            NoWord::TooMany => write!(out, "more than {MOST_LINES} changes at once"),
            NoWord::Line(at) => write!(out, "change {} is empty, too long, or more than one line", at + 1),
        }
    }
}

impl std::error::Error for NoWord {}

/// What a server can give to one that missed something.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missed {
    /// The first part of it. The rest is asked for again.
    Word(Word),
    /// It is not here any more, or is from before the last start: whoever missed it calls [`Numbers::give_up`].
    Gone,
    /// These are no numbers that this server has given.
    NotMine,
}

/// The numbers of this server and of all others.
#[derive(Debug)]
pub struct Numbers {
    own: Id,
    boot: u64,
    last: u64,
    kept: VecDeque<String>,
    others: BTreeMap<Id, Other>,
    over: u64,
    /// The changes of some server are not known here.
    is_deaf: bool,
}

impl Numbers {
    #[must_use]
    pub fn new(own: &Id, boot: u64) -> Numbers {
        Numbers { own: *own, boot, last: 0, kept: VecDeque::new(), others: BTreeMap::new(), over: 0, is_deaf: false }
    }

    #[must_use]
    pub fn own(&self) -> &Id {
        &self.own
    }

    /// The start and the last number of this server, for its health answer.
    #[must_use]
    pub fn says(&self) -> (u64, u64) {
        (self.boot, self.last)
    }

    /// Numbers changes that happened here. The word is what the others are told.
    ///
    /// # Errors
    ///
    /// [`NoWord`]; nothing is numbered then.
    pub fn note(&mut self, lines: Vec<String>) -> Result<Word, NoWord> {
        if lines.is_empty() {
            return Err(NoWord::Empty);
        }
        if lines.len() > MOST_LINES {
            return Err(NoWord::TooMany);
        }
        if let Some(at) = lines.iter().position(|line| !fits(line)) {
            return Err(NoWord::Line(at));
        }
        let first = self.last + 1;
        self.last += lines.len() as u64;
        self.kept.extend(lines.iter().cloned());
        self.kept.drain(..self.kept.len().saturating_sub(MOST_KEPT));
        Ok(Word { boot: self.boot, first, lines })
    }

    /// What another server missed of this one.
    pub fn missed(&self, gap: &Gap) -> Missed {
        let oldest = self.last - self.kept.len() as u64 + 1;
        if gap.origin != self.own || gap.first == 0 || gap.first > gap.last {
            return Missed::NotMine;
        }
        if gap.boot != self.boot || gap.first < oldest {
            return Missed::Gone;
        }
        if gap.last > self.last {
            return Missed::NotMine;
        }
        let from = usize::try_from(gap.first - oldest).unwrap_or(usize::MAX);
        let count = usize::try_from(gap.last - gap.first).map_or(MOST_LINES, |more| more.saturating_add(1).min(MOST_LINES));
        Missed::Word(Word { boot: self.boot, first: gap.first, lines: self.kept.iter().skip(from).take(count).cloned().collect() })
    }

    /// The server as it is known, made new when it is not, or when it was started again. `before` is the last number that nobody told here.
    fn other(&mut self, from: &Id, boot: u64, before: u64) -> Result<(&mut Other, Turn), NotHeard> {
        if *from == self.own {
            return Err(NotHeard::Own);
        }
        let known = self.others.get(from).map(|other| other.boot);
        let turn = match known {
            Some(known) if known != boot => Turn::Again,
            None if self.others.len() >= MOST_OTHERS => {
                self.over = self.over.saturating_add(1);
                self.is_deaf = true;
                return Err(NotHeard::ManyServers);
            }
            None if before > 0 => Turn::Met,
            Some(_) | None => Turn::Same,
        };
        if turn == Turn::Again {
            self.others.insert(*from, Other::new(boot, before, true));
        }
        Ok((self.others.entry(*from).or_insert_with(|| Other::new(boot, before, false)), turn))
    }

    /// The server `from`, which is the one that proved itself on the link, tells what changed there. The lines that were not known come back, each once.
    ///
    /// # Errors
    ///
    /// [`NotHeard`]: it was not taken, and what is known of that server is as it was.
    pub fn hear(&mut self, from: &Id, word: &Word) -> Result<News, NotHeard> {
        let last = word.last().ok_or(NotHeard::NoNumbers)?;
        let (other, turn) = self.other(from, word.boot, word.first - 1)?;
        other.said = other.said.max(last);
        let is_behind_a_gap = word.first > other.heard.saturating_add(1);
        if is_behind_a_gap && other.pieces.len() >= MOST_PIECES {
            self.over = self.over.saturating_add(1);
            return Ok(News { lines: Vec::new(), turn });
        }
        let lines = (word.first..=last).zip(&word.lines).filter(|(number, _)| !other.has(*number)).map(|(number, line)| (number, line.clone())).collect();
        if last > other.heard {
            let held = other.pieces.entry(word.first).or_insert(last);
            *held = (*held).max(last);
            other.join();
        }
        Ok(News { lines, turn })
    }

    /// The server `from`, which is the one that proved itself on the link, says its start and its last number.
    ///
    /// # Errors
    ///
    /// As [`Numbers::hear`].
    pub fn hear_of(&mut self, from: &Id, boot: u64, last: u64) -> Result<Turn, NotHeard> {
        let (other, turn) = self.other(from, boot, last)?;
        other.said = other.said.max(last);
        Ok(turn)
    }

    /// How often something was not taken because too much is remembered already: more than [`MOST_OTHERS`] servers, or too many pieces behind a gap of one, which are
    /// asked for with the gap.
    #[must_use]
    pub const fn over(&self) -> u64 {
        self.over
    }

    /// What is missing first, for each server.
    #[must_use]
    pub fn gaps(&self) -> Vec<Gap> {
        self.others
            .iter()
            .filter(|(_, other)| other.said > other.heard)
            .map(|(origin, other)| Gap { origin: *origin, boot: other.boot, first: other.heard + 1, last: other.pieces.first_key_value().map_or(other.said, |(first, _)| first - 1) })
            .collect()
    }

    /// The server has the lines of this gap no more, or cannot be reached: everything from before it is old. Without this a server that is gone
    /// for good would leave everything unsure.
    pub fn give_up(&mut self, gap: &Gap) {
        if let Some(other) = self.others.get_mut(&gap.origin).filter(|other| other.boot == gap.boot && other.heard < gap.last) {
            (other.floor, other.heard) = (gap.last, gap.last);
            other.join();
        }
    }

    /// The servers that `is_there` does not name left the network. What they changed still counts, so they are not forgotten; what is missing of
    /// them comes no more.
    pub fn keep(&mut self, is_there: impl Fn(&Id) -> bool) {
        for (_, other) in self.others.iter_mut().filter(|(origin, other)| other.said > other.heard && !is_there(origin)) {
            (other.floor, other.heard) = (other.said, other.said);
            other.pieces.clear();
        }
    }

    #[must_use]
    pub fn seen(&self) -> Seen {
        let others = self.others.iter().map(|(origin, other)| (*origin, (other.boot, other.heard)));
        Seen(others.chain([(self.own, (self.boot, self.last))]).collect())
    }

    /// Whether this server knows of the change: a visitor who made it may be answered from memory here.
    #[must_use]
    pub fn knows(&self, number: &Number) -> bool {
        if number.origin == self.own {
            // One from before the start of this server: nothing of that time counts any more.
            return number.boot != self.boot || number.number <= self.last;
        }
        self.others.get(&number.origin).is_some_and(|other| other.boot == number.boot && other.heard >= number.number)
    }

    /// Whether changes are missing that were announced.
    #[must_use]
    pub fn has_gaps(&self) -> bool {
        self.others.values().any(|other| other.said > other.heard)
    }

    /// From which numbers on a change makes old what was made when `seen` was known.
    #[must_use]
    pub fn since(&self, seen: &Seen) -> Since {
        if self.is_deaf {
            return Since::Lost;
        }
        let mut after = Vec::with_capacity(self.others.len() + 1);
        match seen.0.get(&self.own) {
            Some((boot, number)) if *boot == self.boot => after.push((self.own, *number)),
            // Another server made it, and knew nothing of this one yet.
            None => after.push((self.own, 0)),
            Some(_) => return Since::Lost,
        }
        for (origin, other) in &self.others {
            let number = match seen.0.get(origin) {
                Some((boot, number)) if *boot == other.boot => *number,
                None if !other.is_again => 0,
                _ => return Since::Lost,
            };
            if number < other.floor {
                return Since::Lost;
            }
            after.push((*origin, number));
        }
        Since::After(after)
    }
}

#[cfg(test)]
#[path = "tell_test.rs"]
mod tests;
