//! The folder of a document, served by the device it lies on ("join me"), and the other end of that.
//!
//! Somebody with a permission link who cannot read the drive asks the device of the person who invited them. A
//! [`Question`] names a thing of this one document by a number or a digest, never by a path, so there is nothing
//! to escape from. The desk looks up the right of whoever asks before each answer, answers with files only (a link
//! in the folder is none), and takes in two things: a line of the log that is the next one, holds, and is
//! signed by whoever brings it, and the word that they have the document open. Each guest has a budget of
//! questions, bytes and lines. When the device is gone, or the link is stopped, nothing opens.
//!
//! [`FarFolder`] is the guest's side: a drive that has this folder and nothing else.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use azul_storage::{ops::list_all, ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo, Precondition};

use crate::{
    documents::{is_snapshot_name, key_in, note_name, Document, KeyId, Writer, LINE_FILE_MAX, NOTES_MAX, NOTE_FILE_MAX},
    util::{create, denied, hex, invalid, unhex, Result},
};

/// The most bytes of one answer.
pub const PIECE_MAX: usize = 48 * 1024;
/// The longest question: a line with the names around it.
pub const QUESTION_MAX: usize = LINE_FILE_MAX as usize + 64;
/// The most devices of one link that say at the same time that they are here.
const WORDS_MAX: usize = 100;
/// How long such a word counts. (It is said again every minute.)
const WORD_FOR: Duration = Duration::from_secs(180);
/// The most guests a desk keeps the budget of.
const GUESTS_MAX: usize = 256;
/// All who come by one link may use as much as so many devices.
const LINK_DEVICES: f64 = 16.0;

/// Which key of the document a question is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhichKey {
    /// The one that is written under now. The guest does not know its number yet: that follows from the signed lists, which are asked for in the same moment.
    Newest,
    Number(KeyId),
}

impl WhichKey {
    fn bytes(&self) -> &[u8] {
        match self {
            WhichKey::Newest => &[],
            WhichKey::Number(id) => id,
        }
    }

    fn of_bytes(bytes: &[u8]) -> Option<WhichKey> {
        if bytes.is_empty() {
            return Some(WhichKey::Newest);
        }
        bytes.try_into().ok().map(WhichKey::Number)
    }
}

/// What a guest may ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// An entry of the people log.
    People(u64),
    /// An entry of the chain of the space.
    Chain(u64),
    /// The file for guests with a key of the document, as it is signed.
    Key(WhichKey),
    /// The same key for the link of whoever asks.
    LinkKey(WhichKey),
    Line(u64),
    /// The names of the snapshots.
    Snapshots,
    Snapshot(String),
    /// The names of the words of the devices that have it open.
    Notes,
    Note([u8; 16]),
    /// The next line of the log.
    AddLine(u64, Vec<u8>),
    /// The word of the device that asks.
    SayHere(Vec<u8>),
    SayGone,
}

/// What a guest hears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Bytes of it from where was asked, and how many it has in all.
    Piece { total: u64, bytes: Vec<u8> },
    /// It is not there.
    Nothing,
    /// It is done.
    Done,
    /// Something is there already: not written.
    Taken,
    /// No.
    Refused,
    /// Too much at once: ask again in a moment.
    Later,
}

impl Question {
    /// The question on the wire, `from` where to read on.
    #[must_use]
    pub fn encode(&self, from: u64) -> Vec<u8> {
        let mut out = Vec::new();
        let (kind, number, rest): (u8, u64, &[u8]) = match self {
            Question::People(n) => (1, *n, &[]),
            Question::Chain(n) => (2, *n, &[]),
            Question::Key(which) => (3, 0, which.bytes()),
            Question::LinkKey(which) => (4, 0, which.bytes()),
            Question::Line(n) => (5, *n, &[]),
            Question::Snapshots => (6, 0, &[]),
            Question::Snapshot(name) => (7, 0, name.as_bytes()),
            Question::Notes => (8, 0, &[]),
            Question::Note(name) => (9, 0, name),
            Question::AddLine(n, bytes) => (10, *n, bytes),
            Question::SayHere(bytes) => (11, 0, bytes),
            Question::SayGone => (12, 0, &[]),
        };
        out.push(kind);
        out.extend_from_slice(&number.to_le_bytes());
        out.extend_from_slice(&from.to_le_bytes());
        out.extend_from_slice(rest);
        out
    }

    /// `None` for anything that is no question.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<(Question, u64)> {
        if bytes.len() > QUESTION_MAX {
            return None;
        }
        let (kind, rest) = bytes.split_first()?;
        let (number, rest) = rest.split_first_chunk::<8>()?;
        let (from, rest) = rest.split_first_chunk::<8>()?;
        let (n, from) = (u64::from_le_bytes(*number), u64::from_le_bytes(*from));
        let question = match kind {
            1 => Question::People(n),
            2 => Question::Chain(n),
            3 => Question::Key(WhichKey::of_bytes(rest)?),
            4 => Question::LinkKey(WhichKey::of_bytes(rest)?),
            5 => Question::Line(n),
            6 => Question::Snapshots,
            7 => Question::Snapshot(std::str::from_utf8(rest).ok().filter(|name| is_snapshot_name(name))?.to_string()),
            8 => Question::Notes,
            9 => Question::Note(rest.try_into().ok()?),
            10 => return Some((Question::AddLine(n, rest.to_vec()), from)),
            11 if rest.len() as u64 <= NOTE_FILE_MAX => return Some((Question::SayHere(rest.to_vec()), from)),
            12 => Question::SayGone,
            _ => return None,
        };
        let has_rest = matches!(question, Question::Snapshot(_) | Question::Note(_) | Question::Key(_) | Question::LinkKey(_));
        (has_rest || rest.is_empty()).then_some((question, from))
    }
}

impl Answer {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Answer::Piece { total, bytes } => [&[1][..], &total.to_le_bytes(), bytes].concat(),
            Answer::Nothing => vec![2],
            Answer::Done => vec![3],
            Answer::Taken => vec![4],
            Answer::Refused => vec![5],
            Answer::Later => vec![6],
        }
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Answer> {
        Some(match bytes.split_first()? {
            (1, rest) => {
                let (total, bytes) = rest.split_first_chunk::<8>()?;
                (bytes.len() <= PIECE_MAX).then_some(())?;
                Answer::Piece { total: u64::from_le_bytes(*total), bytes: bytes.to_vec() }
            }
            (2, []) => Answer::Nothing,
            (3, []) => Answer::Done,
            (4, []) => Answer::Taken,
            (5, []) => Answer::Refused,
            (6, []) => Answer::Later,
            _ => return None,
        })
    }
}

/// So much at once, and so much more each second.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    has: f64,
    most: f64,
    each: f64,
    at: u64,
}

impl Bucket {
    fn new(most: f64, each: f64, now: u64) -> Bucket {
        Bucket { has: most, most, each, at: now }
    }

    fn take(&mut self, much: f64, now: u64) -> bool {
        self.has = (self.has + now.saturating_sub(self.at) as f64 / 1000.0 * self.each).min(self.most);
        self.at = self.at.max(now);
        let there = self.has >= much;
        if there {
            self.has -= much;
        }
        there
    }
}

/// What a guest may still use.
#[derive(Clone, Copy, Debug)]
struct Budget {
    questions: Bucket,
    bytes: Bucket,
    lines: Bucket,
    line_bytes: Bucket,
    words: Bucket,
}

impl Budget {
    /// As much as `devices` of them may use.
    fn new(devices: f64, now: u64) -> Budget {
        let of = |most: f64, each: f64| Bucket::new(most * devices, each * devices, now);
        Budget {
            questions: of(1_000.0, 200.0),
            bytes: of(80e6, 4e6),
            lines: of(20.0, 1.0),
            line_bytes: of(4e6, 100e3),
            words: of(5.0, 0.2),
        }
    }

    /// Whether `question` may be asked now. `is_there`: whether the line that it wants to add has a number that is taken.
    fn take(&mut self, question: &Question, is_there: impl Fn() -> bool, now: u64) -> bool {
        self.questions.take(1.0, now)
            && match question {
                // (Whoever comes too late for a number has added nothing.)
                Question::AddLine(..) if is_there() => true,
                Question::AddLine(_, bytes) => self.lines.take(1.0, now) && self.line_bytes.take(bytes.len() as f64, now),
                Question::SayHere(_) => self.words.take(1.0, now),
                _ => self.bytes.take(PIECE_MAX as f64, now),
            }
    }
}

/// The desk of the device a document lies on.
#[derive(Debug)]
pub struct Desk {
    doc: Document,
    guests: BTreeMap<[u8; 32], Budget>,
    /// What all who come by one link may still use together. A guest makes the key of their device themselves: with a new key for each question the budget
    /// of a device would stop nobody.
    links: BTreeMap<[u8; 16], Budget>,
    /// The devices that said that they are here, the link they came by, and when they said it last.
    words: BTreeMap<[u8; 32], (Option<[u8; 16]>, Instant)>,
}

fn link_of(by: &Writer) -> Option<[u8; 16]> {
    match by {
        Writer::Link { link, .. } => Some(*link),
        Writer::Device(_) => None,
    }
}

impl Desk {
    /// Serves the folder of `doc`, opened by a member on the device it lies on.
    #[must_use]
    pub fn new(doc: Document) -> Desk {
        Desk { doc, guests: BTreeMap::new(), links: BTreeMap::new(), words: BTreeMap::new() }
    }

    /// The document, to read what changed.
    pub fn document(&mut self) -> &mut Document {
        &mut self.doc
    }

    /// The answer to `question` of `by`, who proved it on the connection from `device`. `now` is milliseconds.
    pub fn answer(&mut self, by: &Writer, device: &[u8; 32], question: &Question, from: u64, now: u64) -> Answer {
        if self.doc.right_now(by).is_none() {
            return Answer::Refused;
        }
        if self.guests.len() >= GUESTS_MAX && !self.guests.contains_key(device) {
            // Whoever was quiet for the longest time begins anew when they come back.
            let quiet = self.guests.iter().min_by_key(|(_, budget)| budget.questions.at).map(|(device, _)| *device);
            quiet.map(|device| self.guests.remove(&device));
        }
        let doc = &self.doc;
        let is_there = || matches!(question, Question::AddLine(number, _) if doc.has_line(*number));
        // The device first: what is too much for one device takes nothing from the others of its link.
        let fits = self.guests.entry(*device).or_insert_with(|| Budget::new(1.0, now)).take(question, is_there, now)
            && link_of(by).is_none_or(|link| self.links.entry(link).or_insert_with(|| Budget::new(LINK_DEVICES, now)).take(question, is_there, now));
        if !fits {
            return Answer::Later;
        }
        self.do_it(by, device, question, from).unwrap_or(Answer::Later)
    }

    fn do_it(&mut self, by: &Writer, device: &[u8; 32], question: &Question, from: u64) -> Result<Answer> {
        let drive = std::sync::Arc::clone(self.doc.drive());
        let folder = |doc: &Document, name: &str| format!("s/{}/d/{}/{name}", hex(doc.space_id().as_bytes()), hex(&doc.id()));
        let names = |prefix: String, most: usize| -> Result<Vec<u8>> {
            let all = list_all(drive.as_ref(), &prefix)?;
            let names: Vec<&str> = all.iter().filter_map(|o| o.key.strip_prefix(&prefix)).take(most).collect();
            Ok(names.join("\n").into_bytes())
        };
        let key = match question {
            Question::People(n) => format!("people/{n:012}.json"),
            Question::Chain(n) => format!("s/{}/c/{n:012}.json", hex(self.doc.space_id().as_bytes())),
            Question::Key(which) | Question::LinkKey(which) => {
                let id = match which {
                    WhichKey::Number(id) => Some(*id),
                    WhichKey::Newest => self.doc.newest_key(),
                };
                let Some(id) = id else { return Ok(Answer::Nothing) };
                match (question, by) {
                    (Question::LinkKey(_), Writer::Link { link, .. }) => folder(&self.doc, &format!("k/{}-{}.box", hex(&id), hex(link))),
                    (Question::LinkKey(_), Writer::Device(_)) => return Ok(Answer::Refused),
                    _ => folder(&self.doc, &format!("k/{}.json", hex(&id))),
                }
            }
            Question::Line(n) => folder(&self.doc, &format!("l/{n:012}.rec")),
            Question::Snapshot(name) if is_snapshot_name(name) => folder(&self.doc, &format!("n/{name}")),
            Question::Snapshot(_) => return Ok(Answer::Refused),
            Question::Note(name) => folder(&self.doc, &format!("h/{}", hex(name))),
            Question::Snapshots => return Ok(piece(&names(folder(&self.doc, "n/"), 64)?, from)),
            Question::Notes => return Ok(piece(&names(folder(&self.doc, "h/"), NOTES_MAX)?, from)),
            Question::AddLine(number, bytes) => {
                let key = folder(&self.doc, &format!("l/{number:012}.rec"));
                if drive.head(&key).is_ok() {
                    // The answer to the first time it was sent may be lost.
                    let same = plain_file(drive.as_ref(), &key) && drive.get(&key).is_ok_and(|there| there == *bytes);
                    return Ok(if same { Answer::Done } else { Answer::Taken });
                }
                self.doc.refresh()?;
                if !self.doc.is_next_line(*number, bytes, by)? {
                    return Ok(Answer::Refused);
                }
                return Ok(if create(drive.as_ref(), &key, bytes)? { Answer::Done } else { Answer::Taken });
            }
            Question::SayHere(bytes) => {
                // So many devices for one link say that they are here, and no more: the list is read by everybody.
                // (Whoever left without a word is forgotten.)
                self.words.retain(|_, (_, at)| at.elapsed() < WORD_FOR);
                let others = self.words.iter().filter(|(d, (link, _))| *d != device && *link == link_of(by)).count();
                if others >= WORDS_MAX {
                    return Ok(Answer::Refused);
                }
                self.words.insert(*device, (link_of(by), Instant::now()));
                drive.put(&folder(&self.doc, &format!("h/{}", note_name(device))), bytes)?;
                return Ok(Answer::Done);
            }
            Question::SayGone => {
                self.words.remove(device);
                drive.delete(&folder(&self.doc, &format!("h/{}", note_name(device))))?;
                return Ok(Answer::Done);
            }
        };
        if !plain_file(drive.as_ref(), &key) {
            return Ok(Answer::Nothing);
        }
        let total = match drive.head(&key) {
            Ok(info) => info.size,
            Err(DriveError::NotFound { .. }) => return Ok(Answer::Nothing),
            Err(e) => return Err(e),
        };
        if from >= total {
            return Ok(Answer::Piece { total, bytes: Vec::new() });
        }
        let end = (from + PIECE_MAX as u64).min(total) - 1;
        Ok(Answer::Piece { total, bytes: drive.get_range(&key, ByteRange { start: from, end: Some(end) })? })
    }
}

fn piece(all: &[u8], from: u64) -> Answer {
    let rest = usize::try_from(from).ok().and_then(|from| all.get(from..)).unwrap_or(&[]);
    Answer::Piece { total: all.len() as u64, bytes: rest.get(..PIECE_MAX).unwrap_or(rest).to_vec() }
}

/// Whether the object is a file of the folder itself: on a disk, no part of its name is a link to somewhere else.
fn plain_file(drive: &dyn Drive, key: &str) -> bool {
    let Some(path) = drive.local_path(key) else { return true };
    let mut parts = path.ancestors().take(key.split('/').count());
    let kind = |path: Option<&std::path::Path>| path.and_then(|p| std::fs::symlink_metadata(p).ok()).map(|m| m.file_type());
    match kind(parts.next()) {
        // Not there: the drive says so.
        None => return true,
        Some(kind) if !kind.is_file() => return false,
        Some(_) => {}
    }
    parts.all(|path| kind(Some(path)).is_some_and(|kind| kind.is_dir()))
}

/// How a guest's program asks: it sends the question and waits for the answer.
pub type Ask = std::sync::Arc<dyn Fn(&Question, u64) -> Result<Answer> + Send + Sync>;

/// So many things of each kind are asked for at once when a document is opened.
const EARLY: u64 = 6;
/// So many entries of a list are asked for at once while it is read.
const AHEAD: u64 = 12;
/// The most bytes of an entry of the lists or of a key that is taken along.
const EARLY_MAX: u64 = 1 << 20;
/// How long an answer that came early counts.
const EARLY_FOR: Duration = Duration::from_secs(2);

/// An answer that came before it was needed.
struct Early {
    question: Question,
    /// `None` for a thing that is not there.
    file: Option<Vec<u8>>,
    at: Instant,
}

impl Early {
    fn is_fresh(&self) -> bool {
        self.at.elapsed() < EARLY_FOR
    }
}

/// The folder of a document on somebody else's device, as a drive.
pub struct FarFolder {
    space: [u8; 16],
    folder: [u8; 16],
    ask: Ask,
    /// A document is opened by reading one small file after the other, and each would be a way to the other device and back. So the first question takes the
    /// next ones along, and an entry of a list the ones behind it. Example: a list of 30 entries takes 3 ways and not 30. `None` before the first question.
    early: Mutex<Option<Vec<Early>>>,
}

impl std::fmt::Debug for FarFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FarFolder({})", hex(&self.folder))
    }
}

impl FarFolder {
    /// The folder the permission link `secret` is for.
    ///
    /// # Errors
    ///
    /// It is no such link.
    pub fn of_link(secret: &str, ask: Ask) -> Result<FarFolder> {
        let ticket = crate::documents::Ticket::read(secret)?;
        Ok(FarFolder { space: ticket.space, folder: ticket.folder, ask, early: Mutex::new(None) })
    }

    /// The answer to `question` that came early. It counts for a moment ([`EARLY_FOR`]), also when the same file is read again.
    fn early(&self, question: &Question) -> Option<Option<Vec<u8>>> {
        if !matches!(question, Question::People(_) | Question::Chain(_) | Question::Key(_) | Question::LinkKey(_) | Question::Line(_)) {
            return None;
        }
        let mut early = self.early.lock().unwrap_or_else(PoisonError::into_inner);
        let there = match early.as_mut() {
            Some(there) => {
                there.retain(Early::is_fresh);
                there
            }
            None => {
                let few = |from: u64| from..from + EARLY;
                let mut all: Vec<Question> = few(0).map(Question::People).chain(few(0).map(Question::Chain)).collect();
                all.extend([Question::Key(WhichKey::Newest), Question::LinkKey(WhichKey::Newest)]);
                all.extend(few(1).map(Question::Line));
                early.insert(self.with_number(self.at_once(all)))
            }
        };
        let answer = |there: &[Early]| there.iter().find(|early| early.question == *question).map(|early| early.file.clone());
        if answer(there).is_none() {
            // The entry before this one was read just now: the list is being read, and there may be many more.
            let is_read = |before: &Question| there.iter().any(|early| early.question == *before && early.file.is_some());
            let more: Vec<Question> = match question {
                Question::People(n) if *n > 0 && is_read(&Question::People(n - 1)) => (*n..n + AHEAD).map(Question::People).collect(),
                Question::Chain(n) if *n > 0 && is_read(&Question::Chain(n - 1)) => (*n..n + AHEAD).map(Question::Chain).collect(),
                _ => Vec::new(),
            };
            there.extend(self.at_once(more));
        }
        answer(there)
    }

    /// Asks all of this at the same time. What got no answer is not among the answers and is asked again when it is needed.
    fn at_once(&self, all: Vec<Question>) -> Vec<Early> {
        let most = |q: &Question| if matches!(q, Question::Line(_)) { LINE_FILE_MAX } else { EARLY_MAX };
        let answers = std::thread::scope(|scope| {
            let all: Vec<_> = all.iter().map(|q| scope.spawn(move || self.all("early", q, most(q)))).collect();
            all.into_iter().map(|t| t.join().ok()).collect::<Vec<_>>()
        });
        let there = all.into_iter().zip(answers).filter_map(|(question, answer)| match answer {
            Some(Ok(bytes)) => Some((question, Some(bytes))),
            Some(Err(DriveError::NotFound { .. })) => Some((question, None)),
            _ => None,
        });
        there.map(|(question, file)| Early { question, file, at: Instant::now() }).collect()
    }

    /// The same answers, and those about the newest key under its number: it is in the file with the key, and it is what the document asks for next.
    fn with_number(&self, mut there: Vec<Early>) -> Vec<Early> {
        let number = there.iter().find_map(|early| match (&early.question, &early.file) {
            (Question::Key(WhichKey::Newest), Some(file)) => key_in(&self.space, &self.folder, file),
            _ => None,
        });
        for early in &mut there {
            if let (Question::Key(which) | Question::LinkKey(which), Some(number)) = (&mut early.question, number) {
                *which = WhichKey::Number(number);
            }
        }
        there
    }

    /// The question for the object `key`; `None`: this folder has no such name.
    fn question(&self, key: &str) -> Option<Question> {
        fn number(text: &str, digits: usize, ends: &str) -> Option<u64> {
            let text = text.strip_suffix(ends)?;
            (text.len() == digits && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
        }
        if let Some(rest) = key.strip_prefix("people/") {
            return number(rest, 12, ".json").map(Question::People);
        }
        let rest = key.strip_prefix(&format!("s/{}/", hex(&self.space)))?;
        if let Some(rest) = rest.strip_prefix("c/") {
            return number(rest, 12, ".json").map(Question::Chain);
        }
        let rest = rest.strip_prefix(&format!("d/{}/", hex(&self.folder)))?;
        let (kind, name) = rest.split_once('/')?;
        match kind {
            "k" => {
                let id = |text: &str| unhex::<16>("a key", text).ok().map(WhichKey::Number);
                match (name.strip_suffix(".json"), name.split_once('-')) {
                    (Some(name), _) => id(name).map(Question::Key),
                    (None, Some((name, _))) => id(name).map(Question::LinkKey),
                    (None, None) => None,
                }
            }
            "l" => number(name, 12, ".rec").map(Question::Line),
            "n" => is_snapshot_name(name).then(|| Question::Snapshot(name.to_string())),
            "h" => unhex::<16>("a word", name).ok().map(Question::Note),
            _ => None,
        }
    }

    fn is_of_lists(&self, prefix: &str) -> bool {
        prefix.starts_with("people/") || prefix.starts_with(&format!("s/{}/c/", hex(&self.space)))
    }

    fn missing(key: &str) -> DriveError {
        DriveError::NotFound { key: key.to_string() }
    }

    fn put_question(&self, key: &str, bytes: &[u8]) -> Result<Question> {
        match self.question(key) {
            Some(Question::Line(n)) => Ok(Question::AddLine(n, bytes.to_vec())),
            Some(Question::Note(_)) => Ok(Question::SayHere(bytes.to_vec())),
            _ => Err(denied("a guest writes lines and nothing else")),
        }
    }

    fn write(&self, key: &str, bytes: &[u8]) -> Result<bool> {
        let question = self.put_question(key, bytes)?;
        if matches!(question, Question::AddLine(..)) {
            // What was not there a moment ago is there now.
            if let Some(there) = self.early.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                there.retain(|early| !matches!(early.question, Question::Line(_)));
            }
        }
        match (self.ask)(&question, 0)? {
            Answer::Done => Ok(true),
            Answer::Taken => Ok(false),
            Answer::Later => Err(DriveError::Transport(String::from("too much at once"))),
            _ => Err(denied("the device that has the document does not take it")),
        }
    }

    fn all(&self, key: &str, question: &Question, most: u64) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            match (self.ask)(question, out.len() as u64)? {
                Answer::Piece { total, .. } if total > most => return Err(invalid(format!("\"{key}\" is too large"))),
                Answer::Piece { total, bytes } => {
                    let more = !bytes.is_empty();
                    out.extend_from_slice(&bytes);
                    if out.len() as u64 >= total {
                        return Ok(out);
                    }
                    if !more {
                        return Err(DriveError::Protocol(format!("\"{key}\" ends too early")));
                    }
                }
                Answer::Nothing => return Err(Self::missing(key)),
                Answer::Later => return Err(DriveError::Transport(String::from("too much at once"))),
                _ => return Err(denied("the device that has the document does not give it")),
            }
        }
    }
}

impl Drive for FarFolder {
    fn list(&self, request: &ListRequest) -> Result<ListPage> {
        let folder = format!("s/{}/d/{}/", hex(&self.space), hex(&self.folder));
        let question = match request.prefix.strip_prefix(&folder) {
            Some("n/") => Question::Snapshots,
            Some("h/") => Question::Notes,
            // The two signed lists are read place by place; what a member's device finds behind a gap by listing
            // them, to fix it, a guest does not see.
            None if self.is_of_lists(&request.prefix) => return Ok(ListPage { folders: Vec::new(), objects: Vec::new(), next: None }),
            _ => return Err(denied("a guest lists nothing else")),
        };
        let names = String::from_utf8(self.all(&request.prefix, &question, 1 << 20)?)
            .map_err(|_| DriveError::Protocol(String::from("a list that is no text")))?;
        let object = |name: &str| ObjectInfo { key: format!("{}{name}", request.prefix), size: 0, modified: None, etag: None };
        // (Only names that a question can be made of.)
        let objects = names.lines().take(NOTES_MAX).map(object).filter(|o| self.question(&o.key).is_some()).collect();
        Ok(ListPage { folders: Vec::new(), objects, next: None })
    }

    fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.get_limited(key, azul_storage::Limit::new("an object of a document", crate::documents::SNAPSHOT_MAX))
    }

    fn get_limited(&self, key: &str, limit: azul_storage::Limit) -> Result<Vec<u8>> {
        let question = self.question(key).ok_or_else(|| Self::missing(key))?;
        match self.early(&question) {
            Some(Some(bytes)) if bytes.len() as u64 <= limit.max => Ok(bytes),
            Some(None) => Err(Self::missing(key)),
            _ => self.all(key, &question, limit.max),
        }
    }

    fn get_range(&self, key: &str, _range: ByteRange) -> Result<Vec<u8>> {
        Err(DriveError::Unsupported(format!("a part of \"{key}\"")))
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        if matches!(self.question(key), Some(Question::Note(_))) && self.write(key, bytes)? {
            return Ok(());
        }
        Err(denied("a guest writes lines and nothing else"))
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        if *condition != Precondition::Absent {
            return Err(DriveError::Unsupported(format!("writing \"{key}\" over what is there")));
        }
        if self.write(key, bytes)? { Ok(None) } else { Err(DriveError::Conflict { key: key.to_string() }) }
    }

    fn delete(&self, key: &str) -> Result<()> {
        match self.question(key) {
            Some(Question::Note(_)) => (self.ask)(&Question::SayGone, 0).map(|_| ()),
            _ => Err(denied("a guest deletes nothing")),
        }
    }

    fn head(&self, key: &str) -> Result<ObjectInfo> {
        let question = self.question(key).ok_or_else(|| Self::missing(key))?;
        match (self.ask)(&question, u64::MAX)? {
            Answer::Piece { total, .. } => Ok(ObjectInfo { key: key.to_string(), size: total, modified: None, etag: None }),
            Answer::Nothing => Err(Self::missing(key)),
            Answer::Later => Err(DriveError::Transport(String::from("too much at once"))),
            _ => Err(denied("the device that has the document does not give it")),
        }
    }

    fn conditional_writes(&self) -> bool {
        true
    }
}
