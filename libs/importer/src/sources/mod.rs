//! Which service wrote the files of a [`Bundle`], and what is in them.
//!
//! The readers go by CONTENT where they can: the folder names of a Takeout are in the language of its account ("Google Notizen",
//! "Aufgaben"), so a Keep note is a JSON file with Keep's fields, wherever it lies. Each reader takes the entries it understands; what no
//! reader takes stays a file, which AzDrive can keep. An entry is never dropped without a line in [`Found::left`].

pub mod chat;
pub mod google;
pub mod icloud;
pub mod notion;
pub mod photos;
pub mod plain;
pub mod telegram;
pub mod todoist;
pub mod trello;
pub mod whatsapp;

use azul_appkit::job::{Stop, Token};
use azul_storage::names::escaped;
use chrono::NaiveDateTime;
use serde_json::Value;

pub use notion::id_of as notion_id;
pub use todoist::project_of as todoist_project;
pub use whatsapp::chat_name;

use crate::{
    archive::{Bundle, Entry},
    clean::{base, extension},
    limits::{MAX_ALL_TEXT, MAX_JSON_WEIGHT, MAX_SMALL_BYTES, MAX_TEXT_BYTES},
    model::{Body, FileItem, Found, Kind, Left, NoteItem, Service, Why},
};

/// The few words the readers write into the data itself, in the language of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Words {
    /// The notebook and list of what was archived at the service.
    pub archive: String,
    /// A comment on a card or task.
    pub comments: String,
    /// The day a card or task may be begun.
    pub start: String,
    /// The day a note was written, when the export says it in words nobody can read as a date.
    pub created: String,
    /// The day it was last changed, in the same case.
    pub modified: String,
}

impl Default for Words {
    fn default() -> Self {
        Words { archive: String::from("Archive"), comments: String::from("Comments"), start: String::from("Start"), created: String::from("Created"), modified: String::from("Changed") }
    }
}

/// What the readers share.
pub struct Reader<'a> {
    pub bundle: &'a mut Bundle,
    pub token: &'a Token,
    /// Now, by the wall clock: a task without a date of its own was made then.
    pub now: NaiveDateTime,
    pub found: Found,
    pub words: &'a Words,
    /// The kinds the app takes: the information of 100,000 photos is not read for AzNotes.
    wanted: Vec<Kind>,
    taken: Vec<bool>,
    paths: std::collections::HashMap<String, usize>,
    text: u64,
}

impl Reader<'_> {
    #[must_use]
    pub fn wants(&self, kind: Kind) -> bool {
        self.wanted.contains(&kind)
    }

    /// The entries nobody took yet, by index.
    #[must_use]
    pub fn free(&self) -> Vec<usize> {
        (0..self.bundle.entries().len()).filter(|i| !self.taken.get(*i).copied().unwrap_or(true)).collect()
    }

    #[must_use]
    pub fn entry(&self, index: usize) -> &Entry {
        &self.bundle.entries()[index]
    }

    /// The entry with this path, taken or not.
    #[must_use]
    pub fn by_path(&self, path: &str) -> Option<usize> {
        self.paths.get(path).copied()
    }

    pub fn take(&mut self, index: usize) {
        if let Some(taken) = self.taken.get_mut(index) {
            *taken = true;
        }
    }

    #[must_use]
    pub fn is_taken(&self, index: usize) -> bool {
        self.taken.get(index).copied().unwrap_or(true)
    }

    /// How much was found so far, the lines of the report included.
    fn total(&self) -> usize {
        let f = &self.found;
        f.notes.len() + f.tasks.len() + f.contacts.len() + f.events.len() + f.files.len() + f.left.len()
    }

    /// Lets `f` read the entry `index`. A file that gives neither an item nor a line of the report gets its line here: nothing a reader takes
    /// ends without a word.
    ///
    /// # Errors
    ///
    /// The token said to stop.
    fn reading(&mut self, index: usize, f: impl FnOnce(&mut Self) -> Result<(), Stop>) -> Result<(), Stop> {
        let before = self.total();
        f(self)?;
        if self.is_taken(index) && self.total() == before {
            let path = self.entry(index).path.clone();
            self.leave(&path, Why::Empty);
        }
        Ok(())
    }

    /// A name of at most `max` characters (a list's, a label's); a longer one is shortened and named.
    pub fn name(&mut self, text: &str, max: usize) -> String {
        let (short, full) = crate::clean::title(text, max);
        if let Some(full) = full {
            self.leave(&crate::clean::line(&full, 1_000), Why::Shortened);
        }
        short
    }

    /// Names something that is not taken over, or not as it was. A name of the archive is shown with its invisible characters written out.
    pub fn leave(&mut self, what: &str, why: Why) {
        self.found.left.push(Left::one(escaped(what), why));
    }

    pub fn leave_many(&mut self, what: &str, why: Why, count: usize) {
        if count > 0 {
            self.found.left.push(Left::many(escaped(what), why, count));
        }
    }

    /// The entry's text; what cannot be read is named and taken.
    pub fn text(&mut self, index: usize, limit: u64) -> Option<String> {
        match self.bundle.text(index, limit) {
            Ok(text) => Some(text),
            Err(why) => {
                let path = self.entry(index).path.clone();
                self.leave(&path, why);
                self.take(index);
                None
            }
        }
    }

    /// Adds a note, as long as all notes together stay under the memory limit.
    pub fn note(&mut self, note: NoteItem) {
        let inline: u64 = note.assets.iter().map(|a| if let Body::Bytes(b) = &a.body { b.len() as u64 } else { 0 }).sum();
        self.text = self.text.saturating_add(note.markdown.len() as u64).saturating_add(inline);
        if self.text > MAX_ALL_TEXT {
            self.leave(&note.title, Why::TooLarge { limit_mib: MAX_ALL_TEXT >> 20 });
            return;
        }
        self.found.notes.push(note);
    }
}

/// What a `.json` file is, by the fields at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Json {
    Keep,
    GoogleTasks,
    PhotoInfo,
    /// Perhaps an album's own file: its content decides.
    AlbumInfo,
    Trello,
    Telegram,
    DrainNote,
    DrainIndex,
    Other,
}

fn json_kind(path: &str, start: &str) -> Json {
    let has = |field: &str| start.contains(&format!("\"{field}\""));
    if base(path) == "drain.json" && has("azlin.drain") {
        Json::DrainIndex
    } else if path.ends_with(".note.json") && has("bodyHtml") {
        Json::DrainNote
    } else if has("photoTakenTime") {
        Json::PhotoInfo
    } else if base(path) == "metadata.json" && path.starts_with("Takeout/") && has("title") && has("date") {
        Json::AlbumInfo
    } else if has("tasks#taskLists") {
        Json::GoogleTasks
    } else if has("isTrashed") && (has("isPinned") || has("isArchived") || has("userEditedTimestampUsec")) {
        Json::Keep
    } else if has("idOrganization") || has("cards") && has("lists") || has("dateLastActivity") {
        Json::Trello
    } else if has("personal_information") || has("chats") || has("messages") && has("type") && has("name") {
        Json::Telegram
    } else {
        Json::Other
    }
}

/// Reads everything the bundle holds. `wanted` are the kinds the app takes; the others are counted, not read in full.
///
/// # Errors
///
/// The token said to stop.
pub fn read(bundle: &mut Bundle, wanted: &[Kind], words: &Words, now: NaiveDateTime, token: &Token) -> Result<Found, Stop> {
    let count = bundle.entries().len();
    let left = std::mem::take(&mut bundle.left);
    let paths = bundle.entries().iter().enumerate().map(|(i, e)| (e.path.clone(), i)).collect();
    let mut r = Reader {
        bundle,
        token,
        now,
        found: Found { left, ..Found::default() },
        words,
        wanted: wanted.to_vec(),
        taken: vec![false; count],
        paths,
        text: 0,
    };
    system_files(&mut r);
    drive_files(&mut r);

    // The JSON files say what they are.
    let mut keep = Vec::new();
    let mut infos = Vec::new();
    let mut albums = Vec::new();
    let mut ticker = token.ticker(64);
    for index in r.free() {
        ticker.tick()?;
        let entry = r.entry(index);
        if extension(&entry.path) != "json" {
            continue;
        }
        let path = entry.path.clone();
        let start = r.bundle.peek(index, 128 * 1024);
        let start = String::from_utf8_lossy(&start).into_owned();
        match json_kind(&path, &start) {
            Json::Keep => keep.push(index),
            Json::PhotoInfo => infos.push(index),
            Json::AlbumInfo => albums.push(index),
            Json::GoogleTasks => r.reading(index, |r| google::tasks(r, index))?,
            Json::Trello => r.reading(index, |r| trello::board(r, index))?,
            Json::Telegram => r.reading(index, |r| telegram::history(r, index))?,
            Json::DrainNote => r.reading(index, |r| icloud::note(r, index))?,
            // the list of a run that went well says nothing new
            Json::DrainIndex => icloud::index(&mut r, index)?,
            Json::Other => {}
        }
        token.progress(ratio(index, count) * 0.5, "azimport-step-reading");
    }
    google::keep(&mut r, &keep)?;
    photos::read(&mut r, &infos, &albums)?;
    todoist::read(&mut r)?;
    whatsapp::read(&mut r)?;
    icloud::apple_export(&mut r)?;
    plain::contacts_and_calendars(&mut r)?;
    notion::read(&mut r)?;
    plain::markdown(&mut r)?;
    files(&mut r);
    Ok(r.found)
}

fn ratio(n: usize, of: usize) -> f32 {
    if of == 0 {
        1.0
    } else {
        n as f32 / of as f32
    }
}

/// What macOS and Windows leave in archives: no file of the person. One line says how many.
fn system_files(r: &mut Reader<'_>) {
    let mut count = 0;
    for index in r.free() {
        let path = &r.entry(index).path;
        let name = base(path);
        if path.starts_with("__MACOSX/") || path.contains("/__MACOSX/") || matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") || name.starts_with("._") {
            r.take(index);
            count += 1;
        }
    }
    r.leave_many(".DS_Store, Thumbs.db", Why::SystemFile, count);
}

/// The files of a Google Drive are the person's own, whatever their names and contents look like: no reader opens them.
fn drive_files(r: &mut Reader<'_>) {
    let own = r.free().into_iter().filter(|i| ["Takeout/Drive/", "Takeout/Google Drive/"].iter().any(|d| r.entry(*i).path.starts_with(d))).collect();
    as_files(r, own);
}

/// Everything nobody read is a file, under the service that wrote it.
fn files(r: &mut Reader<'_>) {
    let rest = r.free();
    as_files(r, rest);
}

fn as_files(r: &mut Reader<'_>, entries: Vec<usize>) {
    for index in entries {
        let entry = r.entry(index).clone();
        let mut names: Vec<String> = entry.path.split('/').map(str::to_string).collect();
        let name = names.pop().unwrap_or_default();
        let service = if names.first().is_some_and(|n| n == "Takeout") {
            names.remove(0);
            Service::Google
        } else {
            Service::Plain
        };
        r.take(index);
        r.found.files.push(FileItem {
            service,
            picture: false,
            folders: names,
            name,
            body: Body::Entry { index, size: entry.size },
            crc: entry.crc,
            modified: entry.modified,
        });
    }
}

/// A file of the export that stays one, in `folders` of its service.
pub(crate) fn file_item(r: &mut Reader<'_>, index: usize, service: Service, folders: Vec<String>, picture: bool) -> FileItem {
    let entry = r.entry(index).clone();
    r.take(index);
    FileItem {
        service,
        picture,
        folders,
        name: base(&entry.path).to_string(),
        body: Body::Entry { index, size: entry.size },
        crc: entry.crc,
        modified: entry.modified,
    }
}

/// The JSON of a small file, or `None` with the reason named.
///
/// # Errors
///
/// The token said to stop.
pub(crate) fn json(r: &mut Reader<'_>, index: usize) -> Result<Option<Value>, Stop> {
    if !weighed(r, index, MAX_SMALL_BYTES, MAX_JSON_WEIGHT)? {
        return Ok(None);
    }
    let Some(text) = r.text(index, MAX_SMALL_BYTES) else { return Ok(None) };
    match serde_json::from_str(&text) {
        Ok(value) => Ok(Some(value)),
        Err(e) => {
            let path = r.entry(index).path.clone();
            r.leave(&path, Why::Unreadable(e.to_string()));
            r.take(index);
            Ok(None)
        }
    }
}

/// Whether the JSON of `index` is small enough for the memory, by its bytes and by what they become; one that is not is named and taken.
fn weighed(r: &mut Reader<'_>, index: usize, bytes: u64, weight: u64) -> Result<bool, Stop> {
    let entry = r.entry(index);
    let (path, size) = (entry.path.clone(), entry.size);
    let why = if size > bytes {
        Some(Why::TooLarge { limit_mib: bytes >> 20 })
    } else if size.saturating_mul(20) <= weight {
        // every byte an object would still be light enough: no need to count
        None
    } else {
        match r.bundle.json_weight(index, r.token) {
            Ok(Ok(count)) if count > weight => Some(Why::Suspicious),
            Ok(Ok(_)) => None,
            Ok(Err(stop)) => return Err(stop),
            Err(why) => Some(why),
        }
    };
    if let Some(why) = why {
        r.leave(&path, why);
        r.take(index);
        return Ok(false);
    }
    Ok(true)
}

/// The JSON of a big file (a board, a history), read into `T` without the fields `T` does not name.
///
/// # Errors
///
/// The token said to stop.
pub(crate) fn big_json<T: serde::de::DeserializeOwned>(r: &mut Reader<'_>, index: usize, weight: u64) -> Result<Option<T>, Stop> {
    let path = r.entry(index).path.clone();
    if !weighed(r, index, MAX_TEXT_BYTES, weight)? {
        return Ok(None);
    }
    let read = r.bundle.with_reader(index, |reader| serde_json::from_reader::<_, T>(std::io::BufReader::with_capacity(256 * 1024, reader)));
    r.take(index);
    match read {
        Ok(Ok(value)) => Ok(Some(value)),
        Ok(Err(e)) => {
            r.leave(&path, Why::Unreadable(e.to_string()));
            Ok(None)
        }
        Err(why) => {
            r.leave(&path, why);
            Ok(None)
        }
    }
}

/// The names of the fields of `v` that hold something and that `known` does not name: what a reader does not carry over.
pub(crate) fn unread(v: &Value, known: &[&str], into: &mut std::collections::BTreeMap<String, usize>) {
    let holds = |v: &Value| match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    };
    for (name, value) in v.as_object().into_iter().flatten() {
        if !known.contains(&name.as_str()) && holds(value) && (into.len() < 100 || into.contains_key(name)) {
            *into.entry(crate::clean::line(name, 60)).or_insert(0) += 1;
        }
    }
}

/// One line for the fields that stay behind: their names, and how many items had one.
pub(crate) fn leave_fields(r: &mut Reader<'_>, what: &str, fields: &std::collections::BTreeMap<String, usize>) {
    if let Some(most) = fields.values().max() {
        let names = fields.keys().cloned().collect::<Vec<_>>().join(", ");
        r.leave_many(what, Why::FieldsLeft(names), *most);
    }
}

/// A text field.
pub(crate) fn str_of<'a>(v: &'a Value, field: &str) -> &'a str {
    v.get(field).and_then(Value::as_str).unwrap_or_default()
}

/// A flag; a missing one is off.
pub(crate) fn flag(v: &Value, field: &str) -> bool {
    v.get(field).and_then(Value::as_bool).unwrap_or(false)
}

/// The entries of a list field.
pub(crate) fn list<'a>(v: &'a Value, field: &str) -> &'a [Value] {
    v.get(field).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// A number written as one or as text (Google writes both).
pub(crate) fn number(v: &Value, field: &str) -> Option<u64> {
    let v = v.get(field)?;
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f as u64))
}

#[cfg(test)]
#[path = "../sources_test.rs"]
mod sources_test;
