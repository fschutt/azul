//! The preview: what each found item is to the data that is there, and the files it would become. Nothing is written here.
//!
//! Every item has an id made from the service and the item's own id there ([`clean::stable_id`]), so the same item of a later export is
//! found again wherever the person moved it, the trash included. An item that is there is never written over:
//!
//! - [`State::New`]: nothing like it is there. It is imported.
//! - [`State::Same`]: it is there, as it is in the export: the whole of it is compared, a note with its pictures, a task with its steps.
//! - [`State::Changed`]: it was imported before and one of the two was changed since.
//! - [`State::Likely`]: something that looks the same is there (the same text, the same person).
//!
//! The last three stay out unless the person asks for them; `Changed` and `Likely` then become copies beside what is there.

use std::{
    collections::{HashMap, HashSet},
    io::Read,
    sync::Arc,
};

use azcal_core::{calendars, event};
use azcontacts_core::{contact::Contact, dupes, store as contact_store, vcard::Version};
use azul_appkit::job::{Stop, Token};
use azul_pim::{
    search::fold,
    task::{self, ListColor, TaskList},
    task_store,
};
use azul_storage::{cap::Cap, names, ops, xfer::repositories::heads, Drive, DriveError};

use crate::{
    archive::Bundle,
    clean::{self, file_name, notebook_name, split_ext, stable_id},
    limits::{KEEP_FREE, MAX_CONTACTS, MAX_EVENTS, MAX_FILES, MAX_NOTES, MAX_NOTE_BYTES, MAX_TASKS},
    model::{asset_mark, Asset, Body, ContactItem, EventItem, FileItem, Found, Kind, Left, NoteItem, Service, TaskItem, Why},
};

/// Where a file goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Root {
    /// The app's data folder.
    Data,
    Documents,
    Pictures,
}

impl Root {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Root::Data => "data",
            Root::Documents => "documents",
            Root::Pictures => "pictures",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Root> {
        [Root::Data, Root::Documents, Root::Pictures].into_iter().find(|r| r.word() == word)
    }
}

/// The drives of an import. `data` is the one the app itself reads and writes; the journal of the imports is on it too.
#[derive(Clone)]
pub struct Places {
    pub data: Arc<dyn Drive>,
    pub documents: Option<Arc<dyn Drive>>,
    pub pictures: Option<Arc<dyn Drive>>,
    pub shown: Shown,
}

/// What the app shows from an account on a server: it has no file here, and is there all the same.
#[derive(Clone, Default)]
pub struct Shown {
    pub events: Arc<Vec<event::Event>>,
    pub contacts: Arc<Vec<Contact>>,
}

impl Places {
    #[must_use]
    pub fn drive(&self, root: Root) -> Option<&Arc<dyn Drive>> {
        match root {
            Root::Data => Some(&self.data),
            Root::Documents => self.documents.as_ref(),
            Root::Pictures => self.pictures.as_ref(),
        }
    }
}

impl std::fmt::Debug for Places {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Places(documents: {}, pictures: {})", self.documents.is_some(), self.pictures.is_some())
    }
}

/// One file to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub root: Root,
    pub key: String,
    pub body: Body,
    pub crc: Option<u32>,
    /// The date the file gets.
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    New,
    Same,
    Changed,
    Likely,
}

/// One item: written whole or not at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub service: Service,
    pub title: String,
    pub state: State,
    /// Its files, the one that makes it show up last.
    pub writes: Vec<Write>,
    /// The list or calendar it is in, when that is not there yet (an index into [`Plan::holders`]).
    pub holder: Option<usize>,
}

/// The numbers of one kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub new: usize,
    pub same: usize,
    pub changed: usize,
    pub likely: usize,
}

impl Count {
    #[must_use]
    pub const fn total(&self) -> usize {
        self.new + self.same + self.changed + self.likely
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub items: Vec<Item>,
    /// The lists and calendars the items need.
    pub holders: Vec<Write>,
    pub left: Vec<Left>,
    /// What other apps take from the same export.
    pub others: Vec<(Kind, usize)>,
    pub services: Vec<Service>,
}

impl Plan {
    #[must_use]
    pub fn count(&self, kind: Kind) -> Count {
        let mut count = Count::default();
        for item in self.items.iter().filter(|i| i.kind == kind) {
            match item.state {
                State::New => count.new += 1,
                State::Same => count.same += 1,
                State::Changed => count.changed += 1,
                State::Likely => count.likely += 1,
            }
        }
        count
    }

    /// The items an import writes: the new ones, and with `copies` the changed and the likely ones too.
    pub fn chosen(&self, copies: bool) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| match i.state {
            State::New => true,
            State::Same => false,
            State::Changed | State::Likely => copies,
        })
    }

    #[must_use]
    pub fn bytes(&self, copies: bool) -> u64 {
        self.chosen(copies).flat_map(|i| &i.writes).fold(0u64, |sum, w| sum.saturating_add(w.body.size()))
    }
}

/// Makes the plan. `kinds` are the ones the app takes; the rest is counted in [`Plan::others`].
///
/// # Errors
///
/// The token said to stop, or the app's data could not be read: without it nothing can be told to be there already.
pub fn plan(found: Found, bundle: &mut Bundle, kinds: &[Kind], places: &Places, token: &Token) -> Result<Plan, Failed> {
    let mut plan = Plan { left: found.left.clone(), ..Plan::default() };
    plan.others = Kind::ALL.iter().filter(|k| !kinds.contains(k)).map(|k| (*k, found.count(*k))).filter(|(_, n)| *n > 0).collect();
    let Found { notes: found_notes, tasks: found_tasks, contacts: found_contacts, events: found_events, files: found_files, .. } = found;
    let wants = |kind: Kind| kinds.contains(&kind);
    if wants(Kind::Notes) && !found_notes.is_empty() {
        token.progress(0.55, "azimport-step-comparing");
        notes(&mut plan, found_notes, bundle, places, token)?;
    }
    if wants(Kind::Tasks) && !found_tasks.is_empty() {
        token.progress(0.65, "azimport-step-comparing");
        tasks(&mut plan, found_tasks, bundle, places, token)?;
    }
    if wants(Kind::Contacts) && !found_contacts.is_empty() {
        token.progress(0.7, "azimport-step-comparing");
        contacts(&mut plan, found_contacts, places, token)?;
    }
    if wants(Kind::Events) && !found_events.is_empty() {
        token.progress(0.75, "azimport-step-comparing");
        events(&mut plan, found_events, places, token)?;
    }
    if wants(Kind::Pictures) || wants(Kind::Files) {
        token.progress(0.8, "azimport-step-comparing");
        let wanted = found_files.into_iter().filter(|f| wants(if f.picture { Kind::Pictures } else { Kind::Files })).collect();
        files(&mut plan, wanted, bundle, places, token)?;
    }
    let mut services: Vec<Service> = plan.items.iter().map(|i| i.service).collect();
    services.sort();
    services.dedup();
    plan.services = services;
    Ok(plan)
}

/// Why there is no plan.
#[derive(Clone, Debug, PartialEq)]
pub enum Failed {
    Stopped(Stop),
    /// Another import of this app runs.
    Busy,
    /// The app's own data could not be read (the drive's words).
    Data(String),
}

impl From<Stop> for Failed {
    fn from(stop: Stop) -> Self {
        Failed::Stopped(stop)
    }
}

impl From<DriveError> for Failed {
    fn from(e: DriveError) -> Self {
        Failed::Data(e.to_string())
    }
}

/// Ids given out in this plan: two items of one export with one id (a broken export, a copied note) become two items.
#[derive(Default)]
struct Ids(HashMap<String, usize>);

impl Ids {
    /// The id's text with a number when it was given out before.
    fn unique(&mut self, source_id: &str) -> String {
        let n = self.0.entry(source_id.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            source_id.to_string()
        } else {
            format!("{source_id}\n#{n}")
        }
    }
}

/// The id of a copy beside something that was changed, and whether that very copy is there already. It is made from the content too, so that
/// the same copy is found again. `there` answers for an id: nothing has it (`None`), the content has it, or something else has it (the person
/// edited an older copy: then the next id is taken).
fn copy_id(kind: &str, service: Service, source_id: &str, content: &str, mut there: impl FnMut(&str) -> Option<bool>) -> (String, bool) {
    let hash = azul_storage::sigv4::sha256_hex(content.as_bytes());
    let mut id = String::new();
    for n in 0..1_000 {
        id = stable_id(kind, service, &format!("{source_id}\ncopy {hash} {n}"));
        match there(&id) {
            None => return (id, false),
            Some(true) => return (id, true),
            Some(false) => {}
        }
    }
    (id, false)
}

/// The same item twice in what was picked (two runs of the extension, an older and a newer export): one that is equal in every part is
/// taken once. Of two versions of an item whose service gives ids for life the newer one is taken, by the item's own date or by the day it was
/// copied; of two with the same words the one with more files; a copy without its text never; the others are named. When nothing tells which one is newer both are taken, and so
/// are two items with one id of a service without such ids.
struct Once<T> {
    items: Vec<T>,
    /// How many were equal to one that is taken.
    twice: usize,
    /// The titles of the other versions, and why each is not taken.
    others: Vec<(String, Why)>,
}

/// What [`once`] knows of an item.
struct Seen {
    service: Service,
    source_id: String,
    /// Its words.
    text: String,
    /// Everything that makes it what it is.
    content: String,
    modified: Option<u64>,
    exported: Option<u64>,
    doubt: u8,
    files: usize,
    title: String,
}

/// Whether `new` is to be taken and not `old`; `None`: nothing tells.
fn newer(new: &Seen, old: &Seen) -> Option<bool> {
    let later = |a: Option<u64>, b: Option<u64>| a.zip(b).filter(|(a, b)| a != b).map(|(a, b)| a > b);
    if new.doubt != old.doubt {
        return Some(new.doubt < old.doubt);
    }
    if new.text == old.text && new.files != old.files {
        return Some(new.files > old.files);
    }
    later(new.modified, old.modified).or_else(|| later(new.exported, old.exported))
}

fn once<T>(found: Vec<T>, token: &Token, mut seen: impl FnMut(&T) -> Seen) -> Result<Once<T>, Stop> {
    let mut kept: Vec<Option<(T, Seen)>> = Vec::new();
    let mut by_id: HashMap<(Service, String), Vec<usize>> = HashMap::new();
    let (mut twice, mut others) = (0, Vec::new());
    'next: for item in found {
        // what an item is may stand in files of many megabytes
        token.check()?;
        let s = seen(&item);
        let places = by_id.entry((s.service, s.source_id.clone())).or_default();
        if places.iter().any(|n| kept.get(*n).and_then(Option::as_ref).is_some_and(|(_, k)| k.content == s.content)) {
            twice += 1;
            continue;
        }
        if s.service.ids_for_life() {
            for n in places.iter() {
                let Some(have) = kept.get_mut(*n) else { continue };
                let Some(is_newer) = have.as_ref().map_or(Some(true), |(_, k)| newer(&s, k)) else { continue };
                let why = |one: u8, taken: u8| if one > taken { Why::BetterCopy } else { Why::OlderCopy };
                if is_newer {
                    let taken = s.doubt;
                    others.extend(have.replace((item, s)).map(|(_, k)| (k.title, why(k.doubt, taken))));
                } else {
                    let taken = have.as_ref().map_or(0, |(_, k)| k.doubt);
                    others.push((s.title, why(s.doubt, taken)));
                }
                continue 'next;
            }
        }
        places.push(kept.len());
        kept.push(Some((item, s)));
    }
    Ok(Once { items: kept.into_iter().flatten().map(|(item, _)| item).collect(), twice, others })
}

impl<T> Once<T> {
    /// The lines for what is not taken.
    fn name(&self, kind: Kind, left: &mut Vec<Left>) {
        if self.twice > 0 {
            left.push(Left::many(kind.app(), Why::TwiceInExport, self.twice));
        }
        left.extend(self.others.iter().map(|(title, why)| Left::one(names::escaped(title), why.clone())));
    }
}

/// The checksum of a body: the archive's own, or counted.
pub(crate) fn crc_of_body(bundle: &mut Bundle, body: &Body, known: Option<u32>) -> Option<u32> {
    known.or_else(|| match body {
        Body::Bytes(bytes) => Some(crc32fast::hash(bytes)),
        Body::Entry { index, .. } => match bundle.entries().get(*index).and_then(|e| e.crc) {
            Some(crc) => Some(crc),
            None => bundle.with_reader(*index, |r| crc_of(r)).ok().and_then(Result::ok),
        },
    })
}

// ==== Notes ====

/// The text of a note file for comparing: without the front matter and what an editor writes in another way (spaces, escapes, the marks of
/// bold and headings). The address of one of its own files holds the note's id, so a mark stands for it: a note with one picture more is
/// another text. What the files hold is compared apart ([`notes`]).
#[must_use]
pub fn note_text(file: &str) -> String {
    let body = match file.strip_prefix("---\n") {
        Some(rest) => rest.find("\n---\n").map_or(file, |end| &rest[end + 5..]),
        None => file,
    };
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find("](") {
        out.push_str(&rest[..at]);
        let target = &rest[at + 2..];
        let end = target.find(')').unwrap_or(target.len());
        out.push_str(if target[..end].contains("/assets/") { "\u{fffc}" } else { &target[..end] });
        rest = target.get(end + 1..).unwrap_or_default();
    }
    out.push_str(rest);
    out.retain(|c| !c.is_whitespace() && !matches!(c, '\\' | '*' | '_' | '~' | '#' | '[' | '!'));
    out
}

/// A YAML string in double quotes, as AzNotes reads one.
fn yaml(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t"))
}

/// The file name of a note's asset: AzNotes' own form, letters, digits and `._-`, a number first.
fn asset_file(n: usize, name: &str) -> String {
    let clean: String = file_name(name).as_str().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).collect();
    let (stem, ext) = split_ext(&clean);
    let stem: String = stem.chars().take(60).collect();
    if ext.is_empty() {
        format!("{}-{stem}", n + 1)
    } else {
        format!("{}-{stem}.{ext}", n + 1)
    }
}

/// The file of `note` under the id `id`: its text, and its assets' files.
fn note_file(note: &NoteItem, id: &str) -> (String, Vec<(String, Asset)>) {
    let mut body = note.markdown.clone();
    let mut assets = Vec::new();
    for (n, asset) in note.assets.iter().enumerate() {
        let file = asset_file(n, &asset.name);
        body = body.replace(&asset_mark(n), &format!("{id}/assets/{file}"));
        assets.push((file, asset.clone()));
    }
    let body = body.replace('\u{1}', "");
    let mut text = String::from("---\n");
    text.push_str(&format!("title: {}\n", yaml(&note.title)));
    let tags: Vec<String> = note.tags.iter().map(|t| yaml(t)).collect();
    text.push_str(&format!("tags: [{}]\npinned: {}\n", tags.join(", "), note.pinned));
    for (key, at) in [("created", note.created), ("modified", note.modified.or(note.created))] {
        if let Some(at) = at {
            text.push_str(&format!("{key}: {}\n", azul_storage::time::iso8601(at)));
        }
    }
    text.push_str(&format!("source: {}\n", note.service.slug()));
    for line in &note.front {
        // a line that would end the front matter is none
        if !matches!(line.trim_end(), "---" | "...") {
            text.push_str(line);
            text.push('\n');
        }
    }
    text.push_str("---\n\n");
    if !note.title.is_empty() {
        text.push_str(&format!("# {}\n\n", crate::html::escape(&note.title)));
    }
    text.push_str(body.trim());
    text.push('\n');
    (text, assets)
}

/// A note that is there.
#[derive(Default)]
struct There {
    text: String,
    /// The keys and sizes of its files.
    files: Vec<(String, u64)>,
    tags: HashSet<String>,
    pinned: bool,
}

/// The tags of a note file, in small letters, and whether it is pinned.
fn tags_of(file: &str) -> (HashSet<String>, bool) {
    let front = file.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n")).map_or("", |(front, _)| front);
    let field = |name: &str| front.lines().find_map(|l| l.strip_prefix(name)).unwrap_or_default().trim();
    // a comma inside of quotes belongs to the tag
    let (mut tags, mut one, mut quote, mut escaped) = (HashSet::new(), String::new(), None, false);
    for c in field("tags:").trim_matches(['[', ']']).chars().chain([',']) {
        match (quote, c) {
            (Some(_), c) if escaped => {
                one.push(c);
                escaped = false;
            }
            (Some('"'), '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') if one.trim().is_empty() => quote = Some(c),
            (None, ',') => {
                let tag = std::mem::take(&mut one).trim().to_lowercase();
                if !tag.is_empty() {
                    tags.insert(tag);
                }
            }
            (_, c) => one.push(c),
        }
    }
    (tags, field("pinned:") == "true")
}

/// Whether the files of the note that is there are, byte for byte, the ones of the export: their number, sizes and checksums.
fn same_files(drive: &dyn Drive, there: &[(String, u64)], new: &[(u64, Option<u32>)]) -> bool {
    let sizes = |mut s: Vec<u64>| {
        s.sort_unstable();
        s
    };
    if sizes(there.iter().map(|(_, size)| *size).collect()) != sizes(new.iter().map(|(size, _)| *size).collect()) {
        return false;
    }
    let mut have: Vec<(u64, Option<u32>)> = there.iter().map(|(key, size)| (*size, crc_of_key(drive, key))).collect();
    let mut want = new.to_vec();
    have.sort_unstable();
    want.sort_unstable();
    have == want && want.iter().all(|(_, crc)| crc.is_some())
}

fn notes(plan: &mut Plan, found: Vec<NoteItem>, bundle: &mut Bundle, places: &Places, token: &Token) -> Result<(), Failed> {
    let drive = &*places.data;
    // what is there: the notes by their file's name, and the ids by the notes' text
    let mut there: HashMap<String, There> = HashMap::new();
    let mut texts: HashMap<String, String> = HashMap::new();
    let mut ticker = token.ticker(64);
    let mut count = 0;
    for info in ops::list_all(drive, "notes/")? {
        ticker.tick()?;
        if info.key.starts_with("notes/.history/") {
            continue;
        }
        if let Some((note, _)) = info.key.split_once("/assets/") {
            there.entry(clean::base(note).to_string()).or_default().files.push((info.key.clone(), info.size));
            continue;
        }
        let Some(stem) = info.key.strip_suffix(".md") else { continue };
        count += 1;
        let id = clean::base(stem).to_string();
        // a note that cannot be read is there all the same: it is like nothing in the export
        let (text, (tags, pinned)) = match (info.size <= MAX_NOTE_BYTES as u64).then(|| drive.get(&info.key)) {
            Some(Ok(bytes)) => {
                let file = String::from_utf8_lossy(&bytes);
                (note_text(&file), tags_of(&file))
            }
            _ => (String::from("\u{fffd}"), Default::default()),
        };
        texts.insert(azul_storage::sigv4::sha256_hex(text.as_bytes()), id.clone());
        let there = there.entry(id).or_default();
        (there.text, there.tags, there.pinned) = (text, tags, pinned);
    }
    // the files of a deleted note may be there without it: they are no note
    let known = |there: &HashMap<String, There>, id: &str| there.get(id).is_some_and(|t| !t.text.is_empty() || t.files.is_empty());
    let mut files_of = |note: &NoteItem| -> Vec<(u64, Option<u32>)> { note.assets.iter().map(|a| (a.body.size(), crc_of_body(bundle, &a.body, None))).collect() };
    let mut picked = once(found, token, |note| {
        let text = note_text(&note_file(note, "").0);
        Seen {
            service: note.service,
            source_id: note.source_id.clone(),
            content: format!("{text}\n{:?}\n{}", files_of(note), note.notebook),
            text,
            modified: note.modified,
            exported: note.exported,
            doubt: note.doubt,
            files: note.assets.len(),
            title: note.title.clone(),
        }
    })?;
    picked.name(Kind::Notes, &mut plan.left);
    let mut ids = Ids::default();
    let mut over = 0;
    for note in std::mem::take(&mut picked.items) {
        ticker.tick()?;
        let source_id = ids.unique(&note.source_id);
        let own_id = stable_id("note", note.service, &source_id);
        let (text, _) = note_file(&note, &own_id);
        if text.len() > MAX_NOTE_BYTES {
            plan.left.push(Left::one(names::escaped(&note.title), Why::TooLarge { limit_mib: (MAX_NOTE_BYTES >> 20) as u64 }));
            continue;
        }
        let content = note_text(&text);
        let files = files_of(&note);
        let is_it = |id: &str| -> Option<bool> { known(&there, id).then(|| there.get(id).is_some_and(|t| t.text == content && same_files(drive, &t.files, &files))) };
        let (state, id) = match is_it(&own_id) {
            Some(true) => (State::Same, own_id),
            Some(false) => {
                let (id, there) = copy_id("note", note.service, &source_id, &format!("{content}\n{files:?}"), is_it);
                (if there { State::Same } else { State::Changed }, id)
            }
            None => {
                // an empty text is like every other empty text: that says nothing
                let like = (!content.is_empty()).then(|| texts.get(&azul_storage::sigv4::sha256_hex(content.as_bytes()))).flatten();
                (if like.is_some_and(|id| is_it(id) == Some(true)) { State::Likely } else { State::New }, own_id)
            }
        };
        // the words are the same and stay as they are: a label or a pin that is new at the service is named
        if let Some(have) = there.get(&id).filter(|_| state == State::Same) {
            let mut new: Vec<String> = note.tags.iter().filter(|t| !have.tags.contains(&t.to_lowercase())).cloned().collect();
            if note.pinned && !have.pinned {
                new.push(String::from("pinned"));
            }
            if !new.is_empty() {
                plan.left.push(Left::one(names::escaped(&note.title), Why::FieldsLeft(names::escaped(&new.join(", ")))));
            }
        }
        let (text, assets) = note_file(&note, &id);
        let notebook = if note.notebook.is_empty() { note.service.label().to_string() } else { format!("{}/{}", note.service.label(), note.notebook) };
        let notebook: Vec<String> = notebook.split('/').take(8).map(notebook_name).collect();
        let notebook = notebook.join("/");
        let mut writes: Vec<Write> = assets
            .into_iter()
            .zip(&files)
            .map(|((file, asset), (_, crc))| Write { root: Root::Data, key: format!("notes/{notebook}/{id}/assets/{file}"), body: asset.body, crc: *crc, modified: None })
            .collect();
        writes.push(Write { root: Root::Data, key: format!("notes/{notebook}/{id}.md"), body: Body::Bytes(text.into_bytes()), crc: None, modified: note.modified.or(note.created) });
        if state != State::Same {
            if count >= MAX_NOTES {
                over += 1;
                continue;
            }
            count += 1;
        }
        plan.items.push(Item { kind: Kind::Notes, service: note.service, title: note.title, state, writes, holder: None });
    }
    if over > 0 {
        plan.left.push(Left::many(Kind::Notes.app(), Why::TooMany { limit: MAX_NOTES }, over));
    }
    Ok(())
}

// ==== Tasks ====

/// A task as compared: everything of it but its id, its place and the times it was made, changed, done and reminded at.
fn task_content(task: &task::Task) -> String {
    let mut task = task.clone();
    let day = chrono::NaiveDateTime::default();
    (task.id, task.order, task.created, task.changed, task.reminded) = (String::new(), 0, day, None, None);
    task.completed = task.completed.map(|_| day);
    task.started = task.started.map(|_| day);
    for (n, step) in task.subtasks.iter_mut().enumerate() {
        step.id = format!("s{n}");
    }
    task.notes = task.notes.split_whitespace().collect::<Vec<_>>().join(" ");
    task.title = task.title.trim().to_string();
    task::task_to_json(&task)
}

fn tasks(plan: &mut Plan, found: Vec<TaskItem>, bundle: &mut Bundle, places: &Places, token: &Token) -> Result<(), Failed> {
    let loaded = task_store::load_all(&*places.data)?;
    // a file that does not read may be the very task: its id is taken
    let mut there: HashMap<String, Option<&task::Task>> = loaded.tasks.iter().map(|t| (t.id.clone(), Some(t))).collect();
    for skipped in &loaded.skipped {
        if let task::KeyKind::Task { task, .. } = task::parse_key(&skipped.key) {
            there.entry(task).or_insert(None);
        }
    }
    let like = |t: &task::Task| (fold(t.title.trim()), t.due, t.notes.split_whitespace().collect::<Vec<_>>().join(" "));
    let alike: HashSet<_> = loaded.tasks.iter().map(like).collect();
    let mut order = loaded.lists.iter().map(|l| l.order).max().unwrap_or(0);
    let lists: HashSet<&str> = loaded.lists.iter().map(|l| l.id.as_str()).collect();
    let mut holders: HashMap<String, usize> = HashMap::new();
    let mut ids = Ids::default();
    let mut count = loaded.tasks.len();
    let mut over = 0;
    let mut ticker = token.ticker(64);
    let mut picked = once(found, token, |item| Seen {
        service: item.service,
        source_id: item.source_id.clone(),
        text: format!("{}\n{}", item.list_id, task_content(&item.task)),
        exported: None,
        doubt: 0,
        content: format!("{}\n{}\n{:?}", item.list_id, task_content(&item.task), item.assets.iter().map(|a| (&a.name, crc_of_body(bundle, &a.body, None))).collect::<Vec<_>>()),
        modified: item.task.changed.and_then(|at| u64::try_from(at.timestamp()).ok()),
        files: item.assets.len(),
        title: item.task.title.clone(),
    })?;
    picked.name(Kind::Tasks, &mut plan.left);
    for item in std::mem::take(&mut picked.items) {
        ticker.tick()?;
        let source_id = ids.unique(&item.source_id);
        let list_id = stable_id("list", item.service, &item.list_id);
        let mut task = item.task;
        task.id = stable_id("task", item.service, &source_id);
        task.list = list_id.clone();
        if task.title.is_empty() {
            task.title = clean::line(&task.notes, 100);
        }
        // the files belong to what is compared: their names and sizes stand in the task
        let names: Vec<String> = item.assets.iter().enumerate().map(|(n, asset)| asset_file(n, &asset.name)).collect();
        task.attachments = names.iter().zip(&item.assets).map(|(name, asset)| task::Attachment { name: name.clone(), size: asset.body.size() }).collect();
        let content = task_content(&task);
        let is_it = |id: &str| -> Option<bool> { there.get(id).map(|have| have.is_some_and(|have| task_content(have) == content)) };
        let state = match is_it(&task.id) {
            Some(true) => State::Same,
            Some(false) => {
                let (id, there) = copy_id("task", item.service, &source_id, &content, is_it);
                task.id = id;
                if there { State::Same } else { State::Changed }
            }
            None if alike.contains(&like(&task)) => State::Likely,
            None => State::New,
        };
        if state != State::Same {
            if count >= MAX_TASKS {
                over += 1;
                continue;
            }
            count += 1;
        }
        let mut writes = Vec::new();
        for (name, asset) in names.iter().zip(&item.assets) {
            if let Some(key) = task::attachment_key(&task.list, &task.id, name) {
                let crc = crc_of_body(bundle, &asset.body, None);
                writes.push(Write { root: Root::Data, key, body: asset.body.clone(), crc, modified: None });
            }
        }
        writes.push(Write { root: Root::Data, key: task.key(), body: Body::Bytes(task::task_to_json(&task).into_bytes()), crc: None, modified: None });
        let holder = if lists.contains(list_id.as_str()) {
            None
        } else {
            Some(*holders.entry(list_id.clone()).or_insert_with(|| {
                order += 1;
                let name = if item.list_name.is_empty() { item.service.label().to_string() } else { item.list_name.clone() };
                let mut list = TaskList::new(list_id.clone(), name, order);
                list.group = item.group.clone();
                list.color = ListColor::ALL[plan.holders.len() % ListColor::ALL.len()];
                plan.holders.push(Write { root: Root::Data, key: list.key(), body: Body::Bytes(task::list_to_json(&list).into_bytes()), crc: None, modified: None });
                plan.holders.len() - 1
            }))
        };
        plan.items.push(Item { kind: Kind::Tasks, service: item.service, title: task.title, state, writes, holder });
    }
    if over > 0 {
        plan.left.push(Left::many(Kind::Tasks.app(), Why::TooMany { limit: MAX_TASKS }, over));
    }
    Ok(())
}

// ==== Contacts ====

fn contacts(plan: &mut Plan, found: Vec<ContactItem>, places: &Places, token: &Token) -> Result<(), Failed> {
    let mut ticker = token.ticker(64);
    let mut files = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    for info in ops::list_all(&*places.data, "contacts/")? {
        let Some(uid) = contact_store::uid_of_key(&info.key) else { continue };
        taken.insert(uid);
        files.push((info.key.clone(), places.data.get(&info.key)?));
    }
    let (mut book, _) = contact_store::load(&files);
    drop(files);
    let on_server: HashSet<&str> = places.shown.contacts.iter().map(|c| c.uid.as_str()).collect();
    book.extend(places.shown.contacts.iter().cloned());
    // the people there by what makes two cards one person
    let mut buckets: HashMap<String, Vec<usize>> = HashMap::new();
    let keys = |c: &Contact| -> Vec<String> {
        let mut keys = vec![dupes::name_key(c)];
        keys.extend(c.emails.iter().map(|e| dupes::normalize_email(&e.value)));
        keys.extend(c.phones.iter().filter_map(|p| dupes::normalize_phone(&p.value)));
        keys.retain(|k| !k.is_empty());
        keys
    };
    for (n, contact) in book.iter().enumerate() {
        for key in keys(contact) {
            buckets.entry(key).or_default().push(n);
        }
    }
    let by_uid: HashMap<&str, usize> = book.iter().enumerate().map(|(n, c)| (c.uid.as_str(), n)).collect();
    // a card without its id and the times a program stamps on it: the same person exported twice
    let card = |c: &Contact| {
        let mut c = c.clone();
        c.uid = String::new();
        c.extra.retain(|p| !matches!(p.name.to_ascii_uppercase().as_str(), "REV" | "PRODID" | "UID"));
        c.to_vcf(Version::V4)
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut twice = 0;
    let mut count = book.len();
    let mut over = 0;
    for ContactItem { service, mut contact } in found {
        ticker.tick()?;
        let text = card(&contact);
        if !seen.insert(text.clone()) {
            // Google writes everybody once per group: the second card of one person says nothing new
            twice += 1;
            continue;
        }
        let made = stable_id("contact", service, &text);
        // a card with the id of one in an account is that person: it never gets a file of the same id beside it
        let theirs = on_server.contains(contact.uid.as_str());
        let own = contact_store::is_safe_uid(&contact.uid).then(|| contact.uid.clone()).filter(|uid| !theirs && (!taken.contains(uid) || by_uid.contains_key(uid.as_str())));
        let known = own.as_deref().and_then(|uid| by_uid.get(uid)).or_else(|| by_uid.get(made.as_str())).map(|n| &book[*n]);
        let state = match known {
            Some(have) if card(have) == text => State::Same,
            Some(_) => State::Changed,
            None => {
                let mut near: Vec<usize> = keys(&contact).iter().filter_map(|k| buckets.get(k)).flatten().copied().collect();
                near.sort_unstable();
                near.dedup();
                // the exact same card under another id is there already
                if near.iter().any(|n| card(&book[*n]) == text) {
                    State::Same
                } else if theirs || near.iter().take(500).any(|n| dupes::similarity(&contact, &book[*n]).0 >= dupes::THRESHOLD) {
                    State::Likely
                } else {
                    State::New
                }
            }
        };
        let state = match state {
            State::New | State::Likely => {
                contact.uid = own.unwrap_or(made);
                state
            }
            State::Same => state,
            State::Changed => {
                let (uid, there) = copy_id("contact", service, own.as_deref().unwrap_or(&made), &text, |uid| {
                    by_uid.get(uid).map(|n| card(&book[*n]) == text).or_else(|| taken.contains(uid).then_some(false))
                });
                contact.uid = uid;
                if there { State::Same } else { State::Changed }
            }
        };
        if state != State::Same {
            if count >= MAX_CONTACTS {
                over += 1;
                continue;
            }
            count += 1;
            if !taken.insert(contact.uid.clone()) {
                // two people of one export with one id
                let (uid, _) = copy_id("contact", service, &contact.uid, &text, |uid| taken.contains(uid).then_some(false));
                contact.uid = uid;
                taken.insert(contact.uid.clone());
            }
        }
        let (key, bytes) = contact_store::file_of(&contact);
        let title = contact.display_name();
        plan.items.push(Item { kind: Kind::Contacts, service, title, state, writes: vec![Write { root: Root::Data, key, body: Body::Bytes(bytes), crc: None, modified: None }], holder: None });
    }
    if twice > 0 {
        plan.left.push(Left::many(Kind::Contacts.app(), Why::TwiceInExport, twice));
    }
    if over > 0 {
        plan.left.push(Left::many(Kind::Contacts.app(), Why::TooMany { limit: MAX_CONTACTS }, over));
    }
    Ok(())
}

// ==== Events ====

fn events(plan: &mut Plan, found: Vec<EventItem>, places: &Places, token: &Token) -> Result<(), Failed> {
    let mut ticker = token.ticker(64);
    // a listing that fails must not read as "no events": the loader answers with nothing then
    ops::list_all(&*places.data, "events/")?;
    let (there, skipped) = event::load(&*places.data);
    let mut taken: HashSet<String> = there.iter().map(|e| e.id.clone()).collect();
    taken.extend(skipped.iter().filter_map(|s| event::id_of_file_name(clean::base(&s.key)).map(str::to_string)));
    let by_uid: HashMap<String, &event::Event> = there.iter().map(|e| (e.ical_uid(), e)).collect();
    let by_id: HashMap<&str, &event::Event> = there.iter().map(|e| (e.id.as_str(), e)).collect();
    // the events of accounts, by their UID and by what a person knows them by
    let on_server: HashSet<String> = places.shown.events.iter().map(event::Event::ical_uid).collect();
    let known_by = |title: &str, date: chrono::NaiveDate, start: chrono::NaiveTime| (fold(title.trim()), date, start);
    let looks: HashSet<_> = places.shown.events.iter().map(|e| known_by(&e.title, e.date, e.start)).collect();
    let mut calendars = calendars::load(&*places.data);
    let mut holders: HashMap<String, usize> = HashMap::new();
    let mut ids = Ids::default();
    let mut added = 0;
    let mut over = 0;
    let mut seen: HashSet<String> = HashSet::new();
    let mut twice = 0;
    for EventItem { service, calendar, event: found } in found {
        ticker.tick()?;
        // the same calendar picked twice
        if !seen.insert(azul_storage::sigv4::sha256_hex(format!("{calendar}\n{found:?}").as_bytes())) {
            twice += 1;
            continue;
        }
        let calendar_id = stable_id("calendar", service, &calendar);
        let source = if found.uid.is_empty() { format!("{calendar}/{}/{}/{}", found.title, found.date, found.start) } else { found.uid.clone() };
        let source_id = ids.unique(&source);
        let first = source_id == source;
        let have = if found.uid.is_empty() || !first { None } else { by_uid.get(&found.uid).copied() };
        let id = stable_id("event", service, &source_id);
        let have = have.or_else(|| by_id.get(id.as_str()).copied());
        let state = match have {
            Some(have) => match found.to_event(&have.id, &have.calendar) {
                Ok(made) if made == *have => State::Same,
                _ => State::Changed,
            },
            None if taken.contains(&id) => State::Changed,
            // the account shows it as it is there now; a moved day ("uid#20261224") belongs to its series
            None if on_server.contains(&found.uid) || found.uid.rsplit_once('#').is_some_and(|(series, _)| on_server.contains(series)) => State::Same,
            None if looks.contains(&known_by(&found.title, found.date, found.start)) => State::Likely,
            None => State::New,
        };
        let (state, id) = if state == State::Changed {
            let (id, there) = copy_id("event", service, &source_id, &format!("{found:?}"), |id| {
                // a copy has no UID of the service: two events with one UID are one event to every calendar program
                let same = by_id.get(id).map(|have| found.to_event(&have.id, &have.calendar).is_ok_and(|made| event::Event { uid: String::new(), ..made } == **have));
                same.or_else(|| taken.contains(id).then_some(false))
            });
            (if there { State::Same } else { State::Changed }, id)
        } else {
            (state, id)
        };
        let mut made = match found.to_event(&id, &calendar_id) {
            Ok(made) => made,
            Err(e) => {
                plan.left.push(Left::one(names::escaped(&found.title), Why::Unreadable(e.to_string())));
                continue;
            }
        };
        if state == State::Changed {
            // two events with one UID are one event to every calendar program: the copy gets its own
            made.uid = String::new();
        }
        if state != State::Same {
            if added >= MAX_EVENTS {
                over += 1;
                continue;
            }
            added += 1;
        }
        let holder = if calendars.iter().any(|c| c.id == calendar_id) && !holders.contains_key(&calendar_id) {
            None
        } else {
            Some(*holders.entry(calendar_id.clone()).or_insert_with(|| {
                let made = calendars::Calendar { id: calendar_id.clone(), name: calendar.clone(), colour: calendars::next_colour(&calendars) };
                plan.holders.push(Write { root: Root::Data, key: calendars::object_key(&made.id), body: Body::Bytes(calendars::to_json(&made).into_bytes()), crc: None, modified: None });
                calendars.push(made);
                plan.holders.len() - 1
            }))
        };
        plan.items.push(Item {
            kind: Kind::Events,
            service,
            title: made.title.clone(),
            state,
            writes: vec![Write { root: Root::Data, key: event::object_key(&id), body: Body::Bytes(event::to_json(&made).into_bytes()), crc: None, modified: None }],
            holder,
        });
    }
    if twice > 0 {
        plan.left.push(Left::many(Kind::Events.app(), Why::TwiceInExport, twice));
    }
    if over > 0 {
        plan.left.push(Left::many(Kind::Events.app(), Why::TooMany { limit: MAX_EVENTS }, over));
    }
    Ok(())
}

// ==== Files ====

/// The CRC-32 of everything `reader` yields.
///
/// # Errors
///
/// The reader's.
pub fn crc_of(reader: &mut dyn Read) -> std::io::Result<u32> {
    let mut hasher = crc32fast::Hasher::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(hasher.finalize()),
            Ok(n) => hasher.update(&buffer[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// The CRC-32 of the file at `key`, `None` when it cannot be read.
fn crc_of_key(drive: &dyn Drive, key: &str) -> Option<u32> {
    if let Some(path) = drive.local_path(key) {
        return crc_of(&mut std::fs::File::open(path).ok()?).ok();
    }
    Some(crc32fast::hash(&drive.get(key).ok()?))
}

/// `name (2).ext`.
fn numbered(name: &str, n: usize) -> String {
    let (stem, ext) = split_ext(name);
    if ext.is_empty() {
        format!("{stem} ({n})")
    } else {
        format!("{stem} ({n}).{ext}")
    }
}

/// Whether the folder is one of Google Photos' years: every picture is in one, and in its albums again.
fn is_year(folder: &str) -> bool {
    let words: Vec<&str> = folder.split_whitespace().collect();
    words.len() >= 2 && words.last().is_some_and(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()) && (w.starts_with("19") || w.starts_with("20")))
}

/// The folder of a file and its name there, as the export has them.
fn place_of(file: &FileItem) -> (String, String) {
    let mut parts: Vec<String> = vec![file.service.label().to_string()];
    parts.extend(file.folders.iter().filter(|f| !f.trim().is_empty()).map(|f| file_name(f).into()));
    (parts.join("/"), file_name(&file.name).into())
}

/// The files that git takes for the `HEAD` of a repository. An export can hold a folder that somebody else shared, with a `config` that names a program, and
/// git starts it when the person opens the folder. All files of such a folder come, and its `HEAD` gets another name, as in the copy of an archived drive.
fn heads_of(found: &[FileItem]) -> HashSet<String> {
    let ways: Vec<String> = found.iter().filter(|file| !file.picture).map(place_of).map(|(dir, name)| format!("{dir}/{name}")).collect();
    heads(ways.iter().map(String::as_str)).into_iter().map(str::to_string).collect()
}

fn files(plan: &mut Plan, mut found: Vec<FileItem>, bundle: &mut Bundle, places: &Places, token: &Token) -> Result<(), Failed> {
    // the albums first: a picture that is in one is not needed in its year
    found.sort_by_key(|f| f.service == Service::GooglePhotos && f.folders.last().is_some_and(|d| is_year(d)));
    let mut planned: HashMap<(Root, String), (u64, Option<u32>)> = HashMap::new();
    let mut in_albums: HashSet<(u64, u32)> = HashSet::new();
    let mut twice = 0;
    let mut over = 0;
    let mut ticker = token.ticker(64);
    let mut room: HashMap<Root, u64> = HashMap::new();
    let mut no_room = 0;
    let heads = heads_of(&found);
    let volume = names::Volume { case_insensitive: true, norm_insensitive: true, ..names::Volume::default() };
    for file in found {
        ticker.tick()?;
        let root = if file.picture { Root::Pictures } else { Root::Documents };
        let Some(drive) = places.drive(root).cloned() else {
            plan.left.push(Left::one(names::escaped(&file.name), Why::NotWritten(String::from("no folder"))));
            continue;
        };
        let size = file.body.size();
        let mut crc = file.crc;
        let mut known_crc = |crc: &mut Option<u32>| -> Option<u32> {
            *crc = crc_of_body(bundle, &file.body, *crc);
            *crc
        };
        let album = file.folders.last().cloned().unwrap_or_default();
        if file.service == Service::GooglePhotos {
            if is_year(&album) {
                if known_crc(&mut crc).is_some_and(|c| in_albums.contains(&(size, c))) {
                    twice += 1;
                    continue;
                }
            } else if let Some(c) = known_crc(&mut crc) {
                in_albums.insert((size, c));
            }
        }
        let (dir, name) = place_of(&file);
        let is_head = root == Root::Documents && heads.contains(&format!("{dir}/{name}"));
        let name = if is_head { format!("_{name}") } else { name };
        let mut state = State::New;
        let mut key = format!("{dir}/{name}");
        let mut again = false;
        for n in 2..=1_000 {
            let folded = (root, names::fold(&key, &volume));
            let taken = match planned.get(&folded) {
                // a file of this import has the name: the same file twice, or another one
                Some((have, have_crc)) => {
                    let same = *have == size && known_crc(&mut crc).is_some() && *have_crc == crc;
                    again = same;
                    Some(same)
                }
                None => match drive.head(&key) {
                    Ok(info) => {
                        let same = info.size == size && known_crc(&mut crc).is_some_and(|c| crc_of_key(&*drive, &key) == Some(c));
                        if same {
                            state = State::Same;
                        }
                        Some(same)
                    }
                    Err(DriveError::NotFound { .. }) => None,
                    // a folder of this name, or a name that cannot be looked at: another name is taken
                    Err(_) => Some(false),
                },
            };
            match taken {
                None | Some(true) => break,
                Some(false) => key = format!("{dir}/{}", numbered(&name, n)),
            }
        }
        if again {
            twice += 1;
            continue;
        }
        if state == State::New {
            if plan.items.len() >= MAX_FILES {
                over += 1;
                continue;
            }
            let free = room.entry(root).or_insert_with(|| {
                // the folder itself may not be there yet: its nearest parent is on the same disk
                let mut at = drive.local_path("x").and_then(|p| p.parent().map(std::path::Path::to_path_buf));
                while at.as_ref().is_some_and(|p| !p.exists()) {
                    at = at.and_then(|p| p.parent().map(std::path::Path::to_path_buf));
                }
                match at.map(|p| azul_storage::beneath::free_space(&p)) {
                    Some(Cap::Known(bytes)) => bytes.saturating_sub(KEEP_FREE),
                    // the write itself will say when the disk is full
                    _ => u64::MAX,
                }
            });
            if size > *free {
                no_room += 1;
                continue;
            }
            *free -= size;
            if is_head {
                plan.left.push(Left::one(names::escaped(&dir), Why::GitHead));
            }
        }
        planned.insert((root, names::fold(&key, &volume)), (size, crc));
        plan.items.push(Item {
            kind: if file.picture { Kind::Pictures } else { Kind::Files },
            service: file.service,
            title: clean::base(&key).to_string(),
            state,
            writes: vec![Write { root, key, body: file.body.clone(), crc, modified: file.modified }],
            holder: None,
        });
    }
    let app = if plan.items.iter().any(|i| i.kind == Kind::Files) { Kind::Files.app() } else { Kind::Pictures.app() };
    for (count, why) in [(twice, Why::TwiceInExport), (over, Why::TooMany { limit: MAX_FILES }), (no_room, Why::NoRoom)] {
        if count > 0 {
            plan.left.push(Left::many(app, why, count));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod plan_test;
