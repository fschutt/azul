//! The servers of a network hand each other what they counted, so that any one of them can show all.
//!
//! Each server asks each of the others now and then. This module has the questions and the answers; the connection belongs to the program
//! ([`Other`]), and so do the folders ([`Shelves`]: one for each site, or one for all jobs).
//!
//! | question | answer |
//! |---|---|
//! | `list` | `ok MEMBERS`, and for each folder its name, its id and the turn of its last change |
//! | `get NAME TURN` | `ok ID TURN more MEMBERS` or `ok ID TURN end MEMBERS`, and the cells that changed after TURN ([`Book`]) |
//!
//! The one who asks keeps the turn it got to, for each folder and server (`peers.txt` beside the numbers), and asks from there the next time: a
//! server that was away for a week gets the week. A question that is asked twice, an answer that comes late or a file of turns that is lost
//! only cost bytes, because joining a cell again changes nothing.
//!
//! **Whose numbers are taken from whom.** The numbers of a server come from that server. Another one is believed only about a server that is no
//! member of the network any more: what it counted stays on all the others, and a server that was away then gets it from them. So a server that
//! was taken over can make up its own numbers and those of servers that are gone, and not change those of its neighbours. Numbers of this server
//! are taken from nobody. And each server has room for [`MOST_CELLS`] cells of an hour or a day, so that nobody can fill the folders of the others.
//!
//! MEMBERS is a mark of the list of servers. Two servers whose lists differ would leave out other numbers than the ones the other expects, so
//! they wait until both have the same list. When the list changes, the turns begin anew: what was left out before, because its server was still
//! there to ask, comes now. They begin anew too after the clock of this server jumped: what was too old or too new for the wrong time was left
//! out.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

use super::{
    book::{Book, SENT_MEMORY},
    cell::{Key, ServerId, Span},
    shelf::{self, Shelf, Taken},
};
use crate::Refusal;

/// The most bytes of the cells of one answer, about; an answer is never over twice of it.
pub const PAGE: usize = 512 * 1024;
/// The most bytes of an answer that is read.
pub const MOST_ANSWER: usize = 4 * 1024 * 1024;
/// The pages of one folder in one round: the rest comes in the next one, so a server that starts anew does not hold up the others.
const PAGES: usize = 64;
/// The servers that are gone and that one page may speak of.
const MOST_GONE: usize = 64;
/// The cells of one server, and of all servers that are gone together, that are taken for one hour or day.
pub const MOST_CELLS: usize = 2_000;
/// After so many hours without news the turns begin anew: whether the clock of this server jumped meanwhile, nobody knows.
const TURNS_HOURS: u32 = 72;
/// The folders of one list that are read.
const MOST_NAMES: usize = 10_000;
static TURNS_FILE: &str = "peers.txt";
static TURNS_HEADER: &str = "azlin-shelf-peers 1";

/// Another server, as far as this module needs one.
pub trait Other {
    fn id(&self) -> ServerId;
    /// Asks a question and gives the first line and the body of the answer.
    ///
    /// # Errors
    ///
    /// Why the connection gave none.
    fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String>;
}

/// The folders of this server.
pub trait Shelves {
    /// Their names: without a space or a line break.
    fn names(&self) -> Vec<String>;
    /// Does `work` on a folder, alone. `false` when there is none of this name, or it cannot be opened.
    fn with(&self, name: &str, work: &mut dyn FnMut(&mut Shelf)) -> bool;
    /// Whether a cell of this subject belongs into the folders.
    fn fits(&self, subject: &str) -> bool;
}

/// The servers of the network: this one, and the others.
#[derive(Clone, Debug, Default)]
pub struct Members {
    pub own: ServerId,
    pub others: Vec<ServerId>,
}

impl Members {
    /// Tells this list of servers from another one; the same on every server of it. It keeps lists apart, it proves nothing.
    #[must_use]
    pub fn mark(&self) -> ServerId {
        let all: BTreeSet<ServerId> = self.others.iter().copied().chain([self.own]).collect();
        // FNV-1a, 64 bits.
        let hash = all.iter().flat_map(|id| id.0).fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3));
        ServerId(hash.to_be_bytes())
    }

    /// Whether `from` is believed about the numbers of `about`.
    fn believes(&self, from: ServerId, about: ServerId) -> bool {
        about != self.own && (about == from || !self.others.contains(&about))
    }
}

/// The turns this server got to: for each other server the id of its folder and the turn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Turns(BTreeMap<ServerId, ([u8; 8], u64)>);

impl Turns {
    /// The turns of the folder `dir`, as long as it is the folder `id`, the network has the same servers and the clock did not jump. `now` is
    /// the hour.
    fn load(dir: &Path, id: [u8; 8], members: ServerId, now: u32) -> Turns {
        let read = || {
            let mut text = String::new();
            fs::File::open(dir.join(TURNS_FILE)).ok()?.take(256 * 1024).read_to_string(&mut text).ok()?;
            let mut lines = text.lines();
            let kept = |line: Option<&str>, word: &str| ServerId::parse(line?.strip_prefix(word)?.trim());
            if lines.next()? != TURNS_HEADER || kept(lines.next(), "folder ")?.0 != id || kept(lines.next(), "members ")? != members {
                return None;
            }
            let hour: u32 = lines.next()?.strip_prefix("hour ")?.parse().ok()?;
            if now < hour || now - hour > TURNS_HOURS {
                return None;
            }
            let one = |line: &str| {
                let words: Vec<&str> = line.strip_prefix("server ")?.split(' ').collect();
                let [server, folder, turn] = words[..] else { return None };
                Some((ServerId::parse(server)?, (ServerId::parse(folder)?.0, turn.parse().ok()?)))
            };
            lines.map(one).collect::<Option<_>>().map(Turns)
        };
        read().unwrap_or_default()
    }

    fn save(&self, dir: &Path, id: [u8; 8], members: ServerId, now: u32) -> Result<(), String> {
        let mut text = format!("{TURNS_HEADER}\nfolder {}\nmembers {}\nhour {now}\n", ServerId(id).text(), members.text());
        for (server, (folder, turn)) in &self.0 {
            text.push_str(&format!("server {} {} {turn}\n", server.text(), ServerId(*folder).text()));
        }
        shelf::write(&dir.join(TURNS_FILE), text.as_bytes()).map_err(|refusal| refusal.to_string())
    }
}

fn none() -> (String, Vec<u8>) {
    ("none".to_string(), Vec::new())
}

/// What this server answers to a question of the server `from`, a member of the network.
#[must_use]
pub fn reply(shelves: &dyn Shelves, members: &Members, from: ServerId, words: &[&str]) -> (String, Vec<u8>) {
    match words {
        ["list"] => {
            let mut text = String::new();
            for name in shelves.names() {
                shelves.with(&name, &mut |shelf| text.push_str(&format!("{name} {} {}\n", ServerId(shelf.id()).text(), shelf.turn())));
            }
            (format!("ok {}", members.mark().text()), text.into_bytes())
        }
        ["get", name, turn] => {
            let Ok(turn) = turn.parse::<u64>() else { return none() };
            let mut answer = none();
            shelves.with(name, &mut |shelf| {
                let Ok(page) = shelf.since(turn, PAGE) else { return };
                let mut book = page.book;
                // What the other one would not believe anyway stays here.
                book.cells.retain(|key, _| key.server != from && (key.server == members.own || !members.others.contains(&key.server)));
                only_known(&mut book);
                answer = (format!("ok {} {} {} {}", ServerId(shelf.id()).text(), page.turn, if page.more { "more" } else { "end" }, members.mark().text()), book.to_bytes());
            });
            answer
        }
        _ => ("unknown".to_string(), Vec::new()),
    }
}

/// Leaves only the names of servers that have a cell.
fn only_known(book: &mut Book) {
    let known: BTreeSet<ServerId> = book.cells.keys().map(|key| key.server).collect();
    book.servers.retain(|server, _| known.contains(server));
}

/// Leaves only what `from` is believed about.
fn believed(mut book: Book, shelves: &dyn Shelves, members: &Members, from: ServerId) -> Book {
    let mut gone: BTreeSet<ServerId> = BTreeSet::new();
    book.cells.retain(|key, _| {
        shelves.fits(&key.subject) && members.believes(from, key.server) && {
            let is_known = key.server == from || gone.contains(&key.server);
            is_known || (gone.len() < MOST_GONE && gone.insert(key.server))
        }
    });
    only_known(&mut book);
    book
}

/// Leaves the cells for which their server still has room in the folder ([`MOST_CELLS`]).
fn within_share(shelf: &Shelf, mut book: Book, members: &Members) -> Result<Book, Refusal> {
    let starts = || book.cells.keys().map(|key| key.start);
    let (Some(from), Some(to)) = (starts().min(), starts().max()) else { return Ok(book) };
    let held = shelf.read(from, to.saturating_add(24))?;
    // Servers that are gone share one place: anybody can make up as many as it likes.
    let place = |key: &Key| (if members.others.contains(&key.server) { key.server } else { ServerId::default() }, key.span, key.start);
    let mut counts: BTreeMap<(ServerId, Span, u32), usize> = BTreeMap::new();
    for key in held.cells.keys().filter(|key| key.server != members.own) {
        *counts.entry(place(key)).or_default() += 1;
    }
    book.cells.retain(|key, _| {
        held.cells.contains_key(key) || {
            let count = counts.entry(place(key)).or_default();
            *count += 1;
            *count <= MOST_CELLS
        }
    });
    Ok(book)
}

/// Puts a page of the server `from` into the folder. `Ok(None)` when this is not the folder `id` any more.
fn put(shelf: &mut Shelf, id: [u8; 8], book: Book, members: &Members, from: ServerId, (folder, turn): ([u8; 8], u64), now: u32) -> Result<Option<Taken>, String> {
    let taken = within_share(shelf, book, members).and_then(|book| shelf.put(&book, now)).map_err(|refusal| refusal.to_string())?;
    if shelf.id() != id {
        return Ok(None);
    }
    // With cells that are ahead the clock here, or there, is wrong: the same ones are asked for again until their time has come.
    if taken.ahead == 0 {
        // First the cells, then the turn: after a crash in between the same cells come again.
        let mut turns = Turns::load(shelf.dir(), id, members.mark(), now);
        turns.0.insert(from, (folder, turn));
        turns.save(shelf.dir(), id, members.mark(), now)?;
    }
    Ok(Some(taken))
}

/// One round with one other server: the folders that changed there since the last time. `now` is the hour. Returns how many cells are new.
///
/// # Errors
///
/// The connection broke, the disk said no, or the answer is none of this kind. What was taken before stays.
pub fn round(shelves: &dyn Shelves, members: &Members, other: &dyn Other, now: u32) -> Result<usize, String> {
    let (word, body) = other.ask("list")?;
    if word == "unknown" {
        return Err("its program is too old to share numbers: update it".to_string());
    }
    let mark = word.strip_prefix("ok ").and_then(ServerId::parse).ok_or("its list cannot be read")?;
    if mark != members.mark() {
        return Ok(0);
    }
    let text = String::from_utf8(body).map_err(|_| "its list cannot be read")?;
    let (mut fresh, mut done) = (0, BTreeSet::new());
    for line in text.lines().take(MOST_NAMES) {
        let words: Vec<&str> = line.split(' ').collect();
        let [name, folder, turn] = words[..] else { continue };
        let (Some(folder), Ok(turn)) = (ServerId::parse(folder), turn.parse::<u64>()) else { continue };
        // Each folder once, however often the list names it.
        if !done.insert(name) {
            continue;
        }
        fresh += folder_of(shelves, name, members, other, (folder.0, turn), now)?;
    }
    Ok(fresh)
}

/// Gets what changed on the other server in one folder. One that is not here is left out.
fn folder_of(shelves: &dyn Shelves, name: &str, members: &Members, other: &dyn Other, there: ([u8; 8], u64), now: u32) -> Result<usize, String> {
    let (from, bad) = (other.id(), || format!("{name}: its answer cannot be read"));
    let mut fresh = 0;
    for _ in 0..PAGES {
        let mut here: Option<([u8; 8], Turns)> = None;
        shelves.with(name, &mut |shelf| here = Some((shelf.id(), Turns::load(shelf.dir(), shelf.id(), members.mark(), now))));
        let Some((id, turns)) = here else { return Ok(fresh) };
        let have = turns.0.get(&from).filter(|(folder, _)| *folder == there.0).map_or(0, |(_, turn)| *turn);
        // Not "or more": a folder that went back to an earlier state has a smaller turn than the one that was got to, and gives all it has.
        if have == there.1 {
            break;
        }
        // Nothing is locked while the other server answers: it may be asking the same of this one.
        let (word, body) = other.ask(&format!("get {name} {have}"))?;
        let words: Vec<&str> = word.split(' ').collect();
        let ["ok", folder, turn, more, mark] = words[..] else { return Err(bad()) };
        let (Some(folder), Ok(turn), Some(mark)) = (ServerId::parse(folder), turn.parse::<u64>(), ServerId::parse(mark)) else { return Err(bad()) };
        let book = Book::within(&body, SENT_MEMORY).map_err(|refusal| format!("{name}: its numbers cannot be read: {refusal}"))?;
        if folder.0 != there.0 || mark != members.mark() {
            // Its folder is a new one since the list was made, or it has another list of servers now: the next round begins with that.
            break;
        }
        let book = believed(book, shelves, members, from);
        let mut result = None;
        shelves.with(name, &mut |shelf| result = Some(put(shelf, id, book.clone(), members, from, (folder.0, turn), now)));
        let Some(result) = result else { return Ok(fresh) };
        let Some(taken) = result.map_err(|why| format!("{name}: {why}"))? else { break };
        fresh += taken.changed;
        if taken.ahead > 0 {
            break;
        }
        if more != "more" {
            break;
        }
    }
    Ok(fresh)
}
