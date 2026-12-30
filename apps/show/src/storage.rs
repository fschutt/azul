//! Decks are files, in the per-user layout the S3 bucket will have:
//! `show/<deck id>/deck.json` and the pictures under `show/<deck id>/media/`,
//! written through azlin-storage's [`Drive`] (a [`LocalDrive`] rooted at the
//! user's data folder today, an `S3Drive` later with no other change). The
//! blocking calls run on an azul `Thread` (see `lib.rs`), never in a
//! callback: [`run_job`] is the whole thread body, and it is tested here on
//! a `LocalDrive` in a temporary folder.
//!
//! A `.show` file (the export, what another device opens) is one JSON file: the deck's own JSON
//! and, in a `media` object beside it, each picture the deck uses (its `media/<name>` key, the
//! picture as base64), so that the file is the whole deck. The deck's reader does not know the
//! field and an older file has none; the pictures are read apart, within the caps of `limits`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use azul_appkit::safe_write::{write_new, Landed, Seen};
use azul_storage::{Drive, DriveError, LocalDrive};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

use crate::{
    limits,
    markdown::{ExportOptions, ImportOptions},
    md_files::{self, MarkdownExport, MarkdownImport},
    model::Deck,
    template::Template,
    template_store::{self, Pick, TemplateSummary},
};

/// The app's folder in the user's storage.
pub const APP_FOLDER: &str = "show";

/// `show/<id>/deck.json`.
#[must_use]
pub fn deck_key(id: &str) -> String {
    format!("{APP_FOLDER}/{id}/deck.json")
}

/// The deck id of a `show/<id>/deck.json` key; `None` for any other key (a
/// picture under `media/`, a stray file).
#[must_use]
pub fn deck_id_of(key: &str) -> Option<&str> {
    let id = key
        .strip_prefix(APP_FOLDER)?
        .strip_prefix('/')?
        .strip_suffix("/deck.json")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

/// `show/exports/<name>`: where an export (a PDF, a slide picture) lands -
/// in the data tree, through the drive, like every durable file.
#[must_use]
pub fn export_key(name: &str) -> String {
    format!("{APP_FOLDER}/exports/{name}")
}

/// `show/<id>/<media>`, `media` being an element's `media/<name>` key.
#[must_use]
pub fn media_key(id: &str, media: &str) -> String {
    format!("{APP_FOLDER}/{id}/{media}")
}

/// Whether `media` is a picture key this app keeps in the folder of deck `id`: `media/<name>`, one plain name, and a key the storage
/// layer takes as a path on this disk (no `..`, no backslash, nothing a Windows disk refuses). The pictures of a `.show` file are named
/// by a stranger, and a name that leads out of the deck's folder is never written.
#[must_use]
pub fn good_media_key(id: &str, media: &str) -> bool {
    media.strip_prefix("media/").is_some_and(|name| !name.is_empty() && !name.contains('/'))
        && azul_storage::key::check_path_key(&media_key(id, media)).is_ok()
}

/// A `.show` file as it is written: the deck's own JSON and, in `media`, each picture the deck uses (its `media/<name>` key and the
/// picture as base64), so that the file is the whole deck. `media` is left out when the deck has no picture.
#[derive(Serialize)]
struct ShowFile<'a> {
    #[serde(flatten)]
    deck: &'a Deck,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    media: BTreeMap<String, String>,
}

/// The pictures of a `.show` file as they are read: the deck's reader (`Deck::from_json`) does not know the field, an older file has none.
#[derive(Deserialize)]
struct Pictures {
    #[serde(default)]
    media: BTreeMap<String, String>,
}

/// The `.show` file of `deck`, for a copy that goes where the person chooses.
pub fn show_copy(drive: &dyn Drive, deck: &Deck) -> Result<Vec<u8>, String> {
    show_file(drive, deck, limits::MAX_FILE_PICTURE_BYTES)
}

/// The bytes of the `.show` file of `deck`: its JSON and each picture it uses, read from the deck's folder on `drive` (a picture the folder
/// lacks is a placeholder in the deck, as `Job::Load` treats it, and is left out of the file). `Err` when the pictures are more than `cap`
/// bytes together: such a file would be one that no AzShow opens (the kit refuses a file over `docs::MAX_OPEN_BYTES`).
fn show_file(drive: &dyn Drive, deck: &Deck, cap: usize) -> Result<Vec<u8>, String> {
    let mut media = BTreeMap::new();
    let mut total = 0_usize;
    for key in media_of(deck) {
        let Ok(bytes) = drive.get(&media_key(&deck.id, &key)) else {
            continue;
        };
        total = total.saturating_add(bytes.len());
        if total > cap {
            return Err(format!("the pictures of the deck do not fit one file (at most {} MiB of pictures)", cap >> 20));
        }
        media.insert(key, STANDARD.encode(&bytes));
    }
    serde_json::to_vec_pretty(&ShowFile { deck, media }).map_err(|e| format!("{}: {e}", deck.title))
}

/// The pictures of a `.show` file that the deck uses (`media_of`), in the deck's order, decoded: one whose key is no `media/<name>` of a
/// folder (`good_media_key`), whose text is no base64, or that is over `cap` bytes together with the ones before it is left out, and
/// the deck draws a placeholder in its place, as it does for a picture its folder lacks. What the deck does not use is not read at all.
fn pictures_in(deck: &Deck, mut media: BTreeMap<String, String>, cap: usize) -> Vec<(String, Vec<u8>)> {
    let mut pictures = Vec::new();
    let mut total = 0_usize;
    for key in media_of(deck) {
        if !good_media_key(&deck.id, &key) {
            continue;
        }
        let Some(text) = media.remove(&key) else {
            continue;
        };
        let Ok(bytes) = STANDARD.decode(text.as_bytes()) else {
            continue;
        };
        total = total.saturating_add(bytes.len());
        if total > cap {
            break;
        }
        pictures.push((key, bytes));
    }
    pictures
}

/// How many pictures `deck` uses that are not among the `arrived` ones (a file of an older version has none inside, a damaged one has
/// some unreadable, a stranger's has keys that lead out of the folder): each is a placeholder in the window, and the person is told how many.
#[must_use]
pub fn pictures_missing(deck: &Deck, arrived: &[(String, Vec<u8>)]) -> usize {
    media_of(deck).len().saturating_sub(arrived.len())
}

/// A deck as the Open page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckSummary {
    pub id: String,
    pub title: String,
    pub slides: usize,
    /// Seconds since 1970, when the backend knows.
    pub modified: Option<u64>,
}

/// What the storage thread does.
#[derive(Debug, Clone)]
pub enum Job {
    /// Writes `deck.json`. `own_title`: what the deck is called if it has to become one of its own, because another device changed the file.
    Save { deck: Box<Deck>, own_title: String },
    /// Reads a deck and every picture it uses.
    Load { id: String },
    /// Lists the decks.
    List,
    /// Stores a picture under the deck's `media/` as `name`.
    PutMedia { deck: String, name: String, bytes: Vec<u8> },
    /// Reads a picture the user picked and stores it under the deck's
    /// `media/` (a fresh name, the file's extension).
    ImportFile { deck: String, path: PathBuf },
    /// Writes an export (`name` with its extension) to `show/exports/`.
    Export { name: String, bytes: Vec<u8> },
    /// Writes the `.show` file of `deck` (`name` with its extension) to `show/exports/`: the deck's JSON and the pictures it uses,
    /// read from the deck's folder, so that the file is the whole deck.
    ExportDeck { name: String, deck: Box<Deck> },
    /// Writes the `.pptx` file of `deck` (`name` with its extension) to `show/exports/`: the shapes, the notes, the pictures read from the
    /// deck's folder.
    ExportPptx { name: String, deck: Box<Deck> },
    /// Reads a `.show` file from outside the data tree as a deck of its own, with the id `id`
    /// (the file's own id may be one of a deck that is open already); the pictures inside the file are written to the new deck's folder.
    ImportDeck { path: PathBuf, id: String },
    /// Reads a Markdown file from outside the data tree as a deck of its own, with the pictures beside it; the template the file names is
    /// looked for among the saved ones and the ones the app brings.
    ImportMarkdown { path: PathBuf, options: ImportOptions },
    /// Writes `deck` as Markdown with its pictures beside it, a folder in `show/exports/`.
    ExportMarkdown { deck: Box<Deck>, options: ExportOptions },
    /// Lists the templates of the data folder.
    ListTemplates,
    /// Adds a template file (`.azshowtpl`) to the templates of the data folder.
    ImportTemplate { path: PathBuf },
    /// Writes the saved template `id` as a file to `show/exports/`.
    ExportTemplate { id: String },
    /// Reads the saved template `id` and copies its pictures into the folder of deck `deck`.
    ReadyTemplate { deck: String, id: String },
}

/// A deck made from a Markdown file, and what became of the template the file names.
#[derive(Debug, Clone)]
pub struct MarkdownDeck {
    pub import: MarkdownImport,
    /// The name of a template the file asks for that there is none of.
    pub template_missing: Option<String>,
}

/// A template that is ready for a deck: the copy the deck keeps, its pictures in the deck's folder already.
#[derive(Debug, Clone)]
pub struct ReadyTemplate {
    pub deck: String,
    pub template: Box<Template>,
    /// The pictures (key in the deck, bytes), for the window to decode.
    pub pictures: Vec<(String, Vec<u8>)>,
}

/// A deck read from its folder with its pictures (media key, bytes).
pub type LoadedDeck = (Box<Deck>, Vec<(String, Vec<u8>)>);

/// What came back.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// The deck's id, or the id of the deck that was not written and why.
    Saved(Result<String, (String, String)>),
    /// Another device changed the deck `from` since the app saw it. That file stays, and the deck of this device is written as `to`, a deck
    /// of its own.
    Parted { from: String, to: String, title: String },
    /// The deck and its pictures (media key, bytes), or why not.
    Loaded(Result<LoadedDeck, String>),
    /// The decks, newest first, or why not.
    Listed(Result<Vec<DeckSummary>, String>),
    /// The deck the picture went to, the picture's media key (`media/<name>`) and its bytes, or
    /// why not.
    MediaStored(Result<(String, String, Vec<u8>), azul_appkit::phrase::Text>),
    /// The export's key (`show/exports/<name>`), or why not.
    Exported(Result<String, String>),
    /// The deck a `.show` file holds and the pictures inside it (media key, bytes; they are in the deck's folder already), or why it is
    /// not a deck.
    Imported(Result<LoadedDeck, String>),
    /// The deck a PowerPoint file made (written to the data tree like an imported `.show`), or why the file was not opened.
    ImportedOffice(Result<OfficeImport, azul_appkit::phrase::Text>),
    /// The deck a Markdown file made (written to the data tree already), or why the file was not opened.
    ImportedMarkdown(Result<Box<MarkdownDeck>, String>),
    /// The Markdown file that was written, or why not.
    ExportedMarkdown(Result<MarkdownExport, String>),
    /// The templates of the data folder, or why not.
    Templates(Result<Vec<TemplateSummary>, String>),
    /// The name of the template that was added, or why it was not.
    TemplateAdded(Result<String, azul_appkit::phrase::Text>),
    /// A template for a deck, or why not.
    TemplateReady(Result<ReadyTemplate, String>),
}

/// A deck made from a PowerPoint file.
#[derive(Debug, Clone)]
pub struct OfficeImport {
    /// The deck and its pictures, written to the deck's folder already.
    pub loaded: LoadedDeck,
    /// What the file has that the deck does not keep.
    pub lost: azoffice::report::Report,
    /// Slides past the deck limit that were left out.
    pub slides_cut: usize,
    /// How the file was read: as a package, an old binary file read through a conversion, or a file whose end was missing.
    pub origin: azoffice::open::Origin,
}

fn why(e: DriveError) -> String {
    e.to_string()
}

/// The bytes of a file that the person picked: at most `limit`, so a film that is picked as a picture is refused by its size and not held in
/// memory.
///
/// # Errors
/// Why the file was not read, as the kit says it ([`azul_appkit::arrive::Refusal::phrase`]).
pub fn read_picked(path: &Path, limit: usize) -> Result<Vec<u8>, azul_appkit::phrase::Text> {
    azul_appkit::arrive::read_bytes(path, limit as u64).map_err(|refusal| refusal.phrase(&azul_appkit::arrive::file_label(path)).into())
}

/// A `.show` file read as a deck of its own: through the kit's one way to read a file outside the
/// data tree, as UTF-8 JSON, refused when it is no deck (`Deck::from_json`); the deck takes `id`.
/// The pictures inside the file (`pictures_in`) are written to the new deck's folder on `drive`, as
/// a deck made here has them, then the deck itself (`deck.json`, last: a deck that is listed has its
/// pictures); the deck and its pictures are given back for the window to show, written already.
fn import_deck(drive: &dyn Drive, path: &Path, id: String) -> Result<LoadedDeck, String> {
    let bytes = azul_appkit::files::read_outside(path)?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut deck = Deck::from_json(&text)?;
    deck.id = id;
    let inside: Pictures = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let pictures = pictures_in(&deck, inside.media, limits::MAX_FILE_PICTURE_BYTES);
    for (key, bytes) in &pictures {
        drive.put(&media_key(&deck.id, key), bytes).map_err(why)?;
    }
    drive.put(&deck_key(&deck.id), deck.to_json().as_bytes()).map_err(why)?;
    Ok((Box::new(deck), pictures))
}

/// The PowerPoint file a deck was made from, kept in the deck's folder (`show/<id>/original.pptx`), and the deck's JSON as it was made
/// (`show/<id>/imported.json`). A deck that is the same as it was made is saved as the file it came from, with everything the app does not
/// show (masters, animations, charts, notes pages, themes). So is a deck whose only change is the text of runs: the text is changed in the
/// file, on its slides ([`crate::text_edit`]).
const ORIGINAL_PPTX: &str = "original.pptx";
const IMPORTED_JSON: &str = "imported.json";

/// The file `deck` was made from, with the changes of the deck made in it when the deck is the same as it was made or only its text has
/// changed.
fn kept_original(drive: &dyn Drive, deck: &Deck) -> Option<Vec<u8>> {
    let original = drive.get(&media_key(&deck.id, ORIGINAL_PPTX)).ok()?;
    let imported = drive.get(&media_key(&deck.id, IMPORTED_JSON)).ok()?;
    if imported == deck.to_json().as_bytes() {
        return Some(original);
    }
    let before = Deck::from_json(std::str::from_utf8(&imported).ok()?).ok()?;
    crate::text_edit::patched(&original, &before, deck)
}

/// Whether `deck` was made from a PowerPoint file that the folder still has, and is changed so that a save is written from the deck and
/// leaves out what the app does not show: `Some(true)` for that, `Some(false)` when the save is the file itself (with the text changes made
/// in it), `None` when the deck has no such file.
#[must_use]
pub fn rewritten_from_deck(drive: &dyn Drive, deck: &Deck) -> Option<bool> {
    drive.get(&media_key(&deck.id, ORIGINAL_PPTX)).ok()?;
    Some(kept_original(drive, deck).is_none())
}

/// The deck as a `.pptx` file: its pictures read from the deck's folder, the deck mapped (`office::to_office`), the file written. A deck
/// that is as it was when it was made from a PowerPoint file is that file, and one with only its text changed is that file with the text changed.
///
/// # Errors
/// The words of the failure, English (a worker has no language).
pub fn pptx_file(drive: &dyn Drive, deck: &Deck) -> Result<Vec<u8>, String> {
    if let Some(original) = kept_original(drive, deck) {
        return Ok(original);
    }
    let mut pictures = std::collections::HashMap::new();
    for key in media_of(deck) {
        if let Ok(bytes) = drive.get(&media_key(&deck.id, &key)) {
            pictures.insert(key, bytes);
        }
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    azoffice::pptx::write(&crate::office::to_office(deck, now, &|key| pictures.get(key).cloned()))
}

/// The extensions of the PowerPoint files the app opens: presentations, macro-enabled files, slide shows, templates, the old binary form, and
/// OpenDocument presentations.
const POWERPOINT_EXTENSIONS: [&str; 11] = ["pptx", "pptm", "ppsx", "ppsm", "potx", "potm", "ppt", "pps", "pot", "odp", "otp"];

/// Whether `path` names a PowerPoint file (by its extension).
#[must_use]
pub fn is_pptx(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| POWERPOINT_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether `path` names a Markdown file (by its extension).
#[must_use]
pub fn is_markdown(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["md", "markdown"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A Markdown file read as a deck of its own (`md_files::import_markdown`) in the template it names: the deck takes it when there is one
/// of that name, and is written again with it.
fn import_md(drive: &dyn Drive, path: &Path, options: &ImportOptions) -> Result<Box<MarkdownDeck>, String> {
    let mut import = md_files::import_markdown(drive, path, options)?;
    let Some(name) = import.template.clone() else {
        return Ok(Box::new(MarkdownDeck { import, template_missing: None }));
    };
    let (deck, pictures) = &mut import.loaded;
    let saved = template_store::list_templates(drive).unwrap_or_default();
    // a template that is there and cannot be read is no reason to refuse the file: the deck keeps the look of a new one
    let taken = match template_store::find_by_name(&name, &saved, deck.size) {
        Some(Pick::Built(id)) => template_store::built_in(deck.size, &id).map(|template| {
            deck.apply_template(&template);
            Vec::new()
        }),
        Some(Pick::Saved(id)) => template_store::load_template(drive, &id)
            .and_then(|file| template_store::apply_to_deck(drive, deck, &file))
            .ok()
            .map(|applied| applied.pictures),
        None => None,
    };
    let template_missing = match taken {
        Some(more) => {
            pictures.extend(more);
            drive.put(&deck_key(&deck.id), deck.to_json().as_bytes()).map_err(why)?;
            None
        }
        None => Some(name),
    };
    Ok(Box::new(MarkdownDeck { import, template_missing }))
}

/// The title of a deck made from the file at `path`: the file's name without its extension.
#[must_use]
pub fn title_of_path(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A PowerPoint file that was read.
pub struct PptxRead {
    /// The deck, made from the file.
    pub imported: crate::office::Imported,
    /// What the file has that the deck does not keep.
    pub lost: azoffice::report::Report,
    /// How the file was read: as a package, an old binary file read through a conversion, or a file whose end was missing.
    pub origin: azoffice::open::Origin,
}

/// Whether the file itself is kept as what a save of the unchanged deck gives back. An old binary file was written again as a package, which
/// is not the file to give back, and a file whose end was missing would give back the damaged file.
#[must_use]
pub const fn keeps_original(origin: azoffice::open::Origin) -> bool {
    !matches!(origin, azoffice::open::Origin::Legacy | azoffice::open::Origin::Recovered)
}

/// A PowerPoint file in `bytes` read as a deck with the id `id` and the title `title`: the file is checked (`azoffice::open`: a package, an
/// old binary file or one with a default password), read, and mapped (`office::from_office`). Nothing is written. The report says what the
/// file has that the deck does not keep.
///
/// # Errors
/// The sentence the person reads: the file is no PowerPoint file, too big, a bomb, protected, or damaged.
pub fn read_pptx(bytes: &[u8], title: String, id: &str) -> Result<PptxRead, azul_appkit::phrase::Text> {
    read_pptx_with(bytes, title, id, None).map_err(|refusal| azul_appkit::phrase::Text::from(azul_appkit::office::refusal_phrase(&refusal)))
}

/// [`read_pptx`] with the password of a protected file, and the refusal as it is: the window asks for the password when it is
/// [`Refusal::Encrypted`] or [`Refusal::WrongPassword`] (`azul_appkit::office_password`), and says the sentence of any other.
///
/// # Errors
/// What `azoffice` refuses with.
pub fn read_pptx_with(bytes: &[u8], title: String, id: &str, password: Option<&str>) -> Result<PptxRead, azoffice::package::Refusal> {
    let opened = azoffice::open::open(bytes, &azoffice::package::STANDARD, password)?;
    if opened.family != azoffice::open::Family::PowerPoint {
        return Err(azoffice::package::Refusal::WrongKind { found: opened.family.kind() });
    }
    let origin = opened.origin;
    let read = azoffice::pptx_read::read(&opened.package, &azoffice::package::STANDARD)?;
    let mut deck_in = read.deck;
    deck_in.title = title;
    Ok(PptxRead { imported: crate::office::from_office(&deck_in, id, &mut azul_storage::ids::new_uuid), lost: read.report, origin })
}

/// Writes an imported deck into the data tree: its pictures first, then (`original`) the file itself and the deck as it was made, then
/// `deck.json` (a deck that is listed has its pictures). The file itself is for a save that loses nothing; an old binary file has none (it
/// was written again as a package, which is not the file to give back). The token is looked at between the files: a job that was cancelled
/// leaves no deck behind (at most some files, which no deck names).
///
/// # Errors
/// [`Failure::Stopped`] after a cancel, else the drive's words.
pub fn store_imported(
    drive: &dyn Drive,
    id: &str,
    imported: &crate::office::Imported,
    original: Option<&[u8]>,
    token: &azul_appkit::job::Token,
) -> Result<(), azul_appkit::job::Failure> {
    use azul_appkit::{job::Failure, phrase::Text};
    let put = |key: String, bytes: &[u8]| drive.put(&key, bytes).map_err(|e| Failure::from(Text::plain(why(e))));
    for (key, bytes) in &imported.media {
        token.check()?;
        put(media_key(id, key), bytes)?;
    }
    let json = imported.deck.to_json();
    if let Some(file) = original {
        token.check()?;
        put(media_key(id, ORIGINAL_PPTX), file)?;
        put(media_key(id, IMPORTED_JSON), json.as_bytes())?;
    }
    token.check()?;
    put(deck_key(id), json.as_bytes())
}

/// A PowerPoint file read as a deck of its own with the id `id`: the file is read, checked and mapped (`read_pptx`), its pictures are
/// written to the new deck's folder, then the deck itself (`deck.json`, last: a deck that is listed has its pictures).
fn import_pptx(drive: &dyn Drive, path: &Path, id: String) -> Result<OfficeImport, azul_appkit::phrase::Text> {
    use azul_appkit::{job::{Failure, Token}, phrase::Text};
    let bytes = azul_appkit::files::read_outside(path).map_err(Text::plain)?;
    let read = read_pptx(&bytes, title_of_path(path), &id)?;
    store_imported(drive, &id, &read.imported, keeps_original(read.origin).then_some(bytes.as_slice()), &Token::free()).map_err(|failure| match failure {
        Failure::Said(text) => text,
        Failure::Stopped(stop) => Text::plain(stop.key()),
    })?;
    let PptxRead { imported, lost, origin } = read;
    Ok(OfficeImport { loaded: (Box::new(imported.deck), imported.media), lost, slides_cut: imported.slides_cut, origin })
}

/// The media keys a deck uses (pictures and videos, in groups too, the pictures behind its slides and the pictures of its template).
#[must_use]
pub fn media_of(deck: &Deck) -> Vec<String> {
    use crate::model::{Element, ElementKind};
    fn walk(e: &Element, out: &mut Vec<String>) {
        match &e.kind {
            ElementKind::Image { media, .. } | ElementKind::Video { media } => {
                if !media.is_empty() && !out.contains(media) {
                    out.push(media.clone());
                }
            }
            ElementKind::Group { children } => {
                for c in children {
                    walk(c, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    // the pictures of the template the deck keeps a copy of: its grounds and its fixed pictures
    for key in deck.layouts.as_ref().map(|l| l.media_keys()).unwrap_or_default() {
        if !out.contains(&key) {
            out.push(key);
        }
    }
    for slide in &deck.slides {
        if let Some(background) = &slide.background_image {
            if !background.media.is_empty() && !out.contains(&background.media) {
                out.push(background.media.clone());
            }
        }
        for e in &slide.elements {
            walk(e, &mut out);
        }
    }
    out
}

/// Writes `deck` when its file is still the one the app saw (`seen`), else as a deck of its own.
fn save_seen(drive: &dyn Drive, seen: &Seen, deck: &Deck, own_title: &str, number: u64) -> Outcome {
    let failed = |e: String| Outcome::Saved(Err((deck.id.clone(), e)));
    // sent before the window knew that its deck is another one now
    if let Some(own) = seen.parted(&deck_key(&deck.id), number).and_then(|key| deck_id_of(&key).map(str::to_string)) {
        // it was named when it became one
        let named = drive.get(&deck_key(&own)).ok().and_then(|b| String::from_utf8(b).ok()).and_then(|j| Deck::from_json(&j).ok());
        let title = named.map_or_else(|| own_title.to_string(), |d| d.title);
        let copy = Deck { id: own.clone(), title: title.clone(), ..deck.clone() };
        return match seen.write(drive, &deck_key(&own), copy.to_json().as_bytes(), number) {
            Ok(_) => Outcome::Parted { from: deck.id.clone(), to: own, title },
            Err(e) => failed(why(e)),
        };
    }
    match seen.write(drive, &deck_key(&deck.id), deck.to_json().as_bytes(), number) {
        Ok(Landed::Written(_)) => Outcome::Saved(Ok(deck.id.clone())),
        Ok(Landed::Changed(_)) => match part(drive, seen, &Deck { title: own_title.to_string(), ..deck.clone() }, number) {
            Ok(to) => Outcome::Parted { from: deck.id.clone(), to, title: own_title.to_string() },
            Err(e) => failed(e),
        },
        Err(e) => failed(why(e)),
    }
}

/// `deck` as a new deck: everything in its folder is copied, `deck.json` is written last. Gives the new id.
fn part(drive: &dyn Drive, seen: &Seen, deck: &Deck, number: u64) -> Result<String, String> {
    let id = azul_storage::ids::new_uuid();
    let here = deck_key(&deck.id);
    // said first: a second save in the meantime goes to the same copy
    let there = seen.part(&here, &deck_key(&id), number);
    if let Some(first) = deck_id_of(&there).filter(|first| *first != id) {
        let copy = Deck { id: first.to_string(), ..deck.clone() };
        seen.write(drive, &there, copy.to_json().as_bytes(), number).map_err(why)?;
        return Ok(first.to_string());
    }
    let copied = copy_folder(drive, seen, deck, &id, number);
    if copied.is_err() {
        seen.not_parted(&here);
    }
    copied.map(|()| id)
}

/// Copies everything in the folder of `deck` into the folder of the deck `id`, and writes `deck` there under that id.
fn copy_folder(drive: &dyn Drive, seen: &Seen, deck: &Deck, id: &str, number: u64) -> Result<(), String> {
    let folder = format!("{APP_FOLDER}/{}/", deck.id);
    let own = |json: &str| Deck::from_json(json).map(|d| Deck { id: id.to_string(), ..d }.to_json());
    for object in azul_storage::ops::list_all(drive, &folder).map_err(why)? {
        let Some(name) = object.key.strip_prefix(&folder).filter(|name| format!("{folder}{name}") != deck_key(&deck.id)) else { continue };
        let bytes = drive.get(&object.key).map_err(why)?;
        // the deck as it was made from a PowerPoint file has the deck's id in it
        let bytes = if name == IMPORTED_JSON { std::str::from_utf8(&bytes).ok().and_then(|j| own(j).ok()).map_or(bytes, String::into_bytes) } else { bytes };
        drive.put(&media_key(id, name), &bytes).map_err(why)?;
    }
    let copy = Deck { id: id.to_string(), ..deck.clone() };
    seen.write(drive, &deck_key(id), copy.to_json().as_bytes(), number).map_err(why)?;
    Ok(())
}

/// The whole storage thread of a window: one blocking job on `drive`. A save writes over no deck that another device changed since the window
/// saw it (`seen`). `number`: the number of the job among all of the window ([`Seen::number`]).
#[must_use]
pub fn run_job_seen(drive: &dyn Drive, seen: &Seen, job: Job, number: u64) -> Outcome {
    match job {
        Job::Save { deck, own_title } => save_seen(drive, seen, &deck, &own_title, number),
        Job::Load { id } => {
            // looked at before it is read: a change between the two is a change since
            let before = drive.get(&deck_key(&id));
            let outcome = run_job(drive, Job::Load { id: id.clone() });
            if let (Outcome::Loaded(Ok(_)), Ok(bytes)) = (&outcome, before) {
                seen.saw(&deck_key(&id), &bytes);
            }
            outcome
        }
        job => run_job(drive, job),
    }
}

/// One blocking job on `drive`, whatever the window saw.
#[must_use]
pub fn run_job(drive: &dyn Drive, job: Job) -> Outcome {
    match job {
        Job::Save { deck, .. } => Outcome::Saved(
            drive
                .put(&deck_key(&deck.id), deck.to_json().as_bytes())
                .map(|()| deck.id.clone())
                .map_err(|e| (deck.id.clone(), why(e))),
        ),
        Job::Load { id } => Outcome::Loaded((|| -> Result<LoadedDeck, String> {
            let bytes = drive.get(&deck_key(&id)).map_err(why)?;
            let text = String::from_utf8(bytes).map_err(|e| format!("deck.json: {e}"))?;
            let deck = Deck::from_json(&text)?;
            let mut media = Vec::new();
            for key in media_of(&deck) {
                // A missing picture is drawn as a placeholder, not an error.
                if let Ok(bytes) = drive.get(&media_key(&id, &key)) {
                    media.push((key, bytes));
                }
            }
            Ok((Box::new(deck), media))
        })()),
        Job::List => Outcome::Listed((|| -> Result<Vec<DeckSummary>, String> {
            // Every page of the listing (a bucket answers a thousand keys a
            // page); a deck is a `show/<id>/deck.json`, its date comes with
            // the listing (no extra round trip per deck).
            let prefix = format!("{APP_FOLDER}/");
            let objects = azul_storage::ops::list_all(drive, &prefix).map_err(why)?;
            let mut decks = Vec::new();
            for object in objects {
                let Some(id) = deck_id_of(&object.key) else {
                    continue;
                };
                let Ok(bytes) = drive.get(&object.key) else {
                    continue;
                };
                let Ok(deck) = Deck::from_json(&String::from_utf8_lossy(&bytes)) else {
                    continue;
                };
                decks.push(DeckSummary {
                    id: id.to_string(),
                    title: deck.title.clone(),
                    slides: deck.slides.len(),
                    modified: object.modified,
                });
            }
            decks.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.title.cmp(&b.title)));
            Ok(decks)
        })()),
        // (more than a deck's file carries of pictures, one picture need not be)
        Job::ImportFile { deck, path } => match read_picked(&path, limits::MAX_FILE_PICTURE_BYTES) {
            Ok(bytes) => {
                // letters and digits only: the name is a key (`good_media_key`) and a `.show` file carries the picture by it
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase())
                    .filter(|e| !e.is_empty())
                    .unwrap_or_else(|| String::from("png"));
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect::<String>())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| String::from("picture"));
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos())
                    .unwrap_or(0);
                let name = format!("{stem}-{nanos:08x}.{ext}");
                run_job(drive, Job::PutMedia { deck, name, bytes })
            }
            Err(why) => Outcome::MediaStored(Err(why)),
        },
        Job::Export { name, bytes } => {
            let key = export_key(&name);
            Outcome::Exported(write_new(drive, &key, &bytes).map_err(why))
        }
        Job::ExportDeck { name, deck } => {
            let key = export_key(&name);
            Outcome::Exported(
                show_file(drive, &deck, limits::MAX_FILE_PICTURE_BYTES)
                    .and_then(|bytes| write_new(drive, &key, &bytes).map_err(why)),
            )
        }
        Job::ExportPptx { name, deck } => {
            let key = export_key(&name);
            Outcome::Exported(pptx_file(drive, &deck).and_then(|bytes| write_new(drive, &key, &bytes).map_err(why)))
        }
        Job::PutMedia { deck, name, bytes } => {
            let media = format!("media/{name}");
            Outcome::MediaStored(
                drive
                    .put(&media_key(&deck, &media), &bytes)
                    .map(|()| (deck, media, bytes))
                    .map_err(|e| why(e).into()),
            )
        }
        Job::ImportDeck { path, id } => {
            if is_pptx(&path) {
                Outcome::ImportedOffice(import_pptx(drive, &path, id))
            } else {
                Outcome::Imported(import_deck(drive, &path, id))
            }
        }
        Job::ImportMarkdown { path, options } => Outcome::ImportedMarkdown(import_md(drive, &path, &options)),
        Job::ExportMarkdown { deck, options } => Outcome::ExportedMarkdown(md_files::export_markdown(drive, &deck, &options)),
        Job::ListTemplates => Outcome::Templates(template_store::list_templates(drive)),
        Job::ImportTemplate { path } => {
            Outcome::TemplateAdded(template_store::import_template_file(drive, &path).map(|file| file.template.name))
        }
        Job::ExportTemplate { id } => Outcome::Exported(template_store::export_template_file(drive, &id)),
        Job::ReadyTemplate { deck, id } => Outcome::TemplateReady(
            template_store::load_template(drive, &id)
                .and_then(|file| template_store::store_for_deck(drive, &deck, &file))
                .map(|(template, applied)| ReadyTemplate { deck, template: Box::new(template), pictures: applied.pictures }),
        ),
    }
}

/// The drive the app writes to: a folder under `root`.
#[must_use]
pub fn local_drive(root: PathBuf) -> LocalDrive {
    LocalDrive::new(root)
}


#[cfg(test)]
mod tests {
    use azul_storage::ListRequest;

    use super::*;
    use crate::model::{sample_deck, Element, ElementKind, Frame, ImageFit, Theme};

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("azshow-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp folder");
        dir
    }

    #[test]
    fn a_deck_made_from_a_powerpoint_file_is_saved_as_that_file_until_it_changes() {
        let _words = crate::l10n::in_english();
        let bytes = include_bytes!("../e2e_files/marlow_pitch.pptx");
        let root = temp_root("pptx-identity");
        let drive = local_drive(root.clone());
        let file = root.join("pitch.pptx");
        std::fs::write(&file, bytes).expect("the file is written");
        let made = import_pptx(&drive, &file, String::from("deck-pptx")).expect("the deck is made");
        let (mut deck, _) = made.loaded;
        assert_eq!(pptx_file(&drive, &deck).expect("the deck is saved"), bytes.to_vec(), "unchanged: the file it came from");
        // the name of the deck is not in the file: a rename leaves the file as it was
        deck.title = String::from("Another title");
        assert_eq!(pptx_file(&drive, &deck).expect("the deck is saved"), bytes.to_vec(), "renamed: still the file it came from");
        // a moved shape is not text: the file is written from the deck
        deck.slides.iter_mut().flat_map(|slide| slide.elements.iter_mut()).next().expect("a shape").frame.x += 10.0;
        let changed = pptx_file(&drive, &deck).expect("the deck is saved");
        assert_ne!(changed, bytes.to_vec(), "changed: written from the deck");
        assert!(changed.starts_with(b"PK"));
    }

    #[test]
    fn a_saved_deck_lies_at_show_its_id_deck_json_and_loads_back_with_its_pictures() {
        let root = temp_root("save");
        let drive = local_drive(root.clone());
        let mut deck = sample_deck("deck-1", Theme::office());
        let id = deck.mint();
        deck.slides[1].elements.push(Element::new(
            id,
            Frame::new(10.0, 10.0, 100.0, 100.0),
            ElementKind::Image {
                media: String::from("media/cat.png"),
                fit: ImageFit::Contain,
            },
        ));
        match run_job(
            &drive,
            Job::PutMedia {
                deck: String::from("deck-1"),
                name: String::from("cat.png"),
                bytes: vec![1, 2, 3],
            },
        ) {
            Outcome::MediaStored(Ok((deck, key, bytes))) => {
                assert_eq!(deck, "deck-1");
                assert_eq!(key, "media/cat.png");
                assert_eq!(bytes, vec![1, 2, 3]);
            }
            other => panic!("{other:?}"),
        }
        match run_job(&drive, Job::Save { deck: Box::new(deck.clone()), own_title: String::new() }) {
            Outcome::Saved(Ok(id)) => assert_eq!(id, "deck-1"),
            other => panic!("{other:?}"),
        }
        assert!(root.join("show/deck-1/deck.json").is_file(), "the file the S3 bucket will hold");
        assert!(root.join("show/deck-1/media/cat.png").is_file());
        match run_job(&drive, Job::Load { id: String::from("deck-1") }) {
            Outcome::Loaded(Ok((back, media))) => {
                assert_eq!(*back, deck);
                assert_eq!(media, vec![(String::from("media/cat.png"), vec![1, 2, 3])]);
            }
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_open_page_lists_every_deck_by_title() {
        let root = temp_root("list");
        let drive = local_drive(root.clone());
        for (id, title) in [("a", "Alpha"), ("b", "Beta")] {
            let mut deck = sample_deck(id, Theme::office());
            deck.title = title.to_string();
            assert!(matches!(run_job(&drive, Job::Save { deck: Box::new(deck), own_title: String::new() }), Outcome::Saved(Ok(_))));
        }
        std::fs::create_dir_all(root.join("show/not-a-deck")).expect("a stray folder");
        match run_job(&drive, Job::List) {
            Outcome::Listed(Ok(decks)) => {
                let mut titles: Vec<String> = decks.iter().map(|d| d.title.clone()).collect();
                titles.sort();
                assert_eq!(titles, vec![String::from("Alpha"), String::from("Beta")]);
                assert!(decks.iter().all(|d| d.slides == 11));
            }
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// A drive that answers two entries per page (an S3 bucket answers a
    /// thousand): a listing that reads one page misses the rest.
    struct TwoPerPage(LocalDrive);

    impl Drive for TwoPerPage {
        fn list(&self, request: &ListRequest) -> Result<azul_storage::ListPage, DriveError> {
            self.0.list(&request.clone().with_max_keys(2))
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
            self.0.get(key)
        }
        fn get_range(&self, key: &str, range: azul_storage::ByteRange) -> Result<Vec<u8>, DriveError> {
            self.0.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
            self.0.put(key, bytes)
        }
        fn delete(&self, key: &str) -> Result<(), DriveError> {
            self.0.delete(key)
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, DriveError> {
            self.0.head(key)
        }
    }

    /// DEDUP_OFFICE N2 / D4 (an S3 blocker): `Job::List` read ONE page, so
    /// on a bucket the decks past the first thousand keys vanished from
    /// File > Open.
    #[test]
    fn the_open_page_lists_every_deck_past_the_first_page_of_the_listing() {
        let root = temp_root("pages");
        let drive = TwoPerPage(local_drive(root.clone()));
        for i in 0..5 {
            let deck = sample_deck(&format!("deck-{i}"), Theme::office());
            assert!(matches!(run_job(&drive, Job::Save { deck: Box::new(deck), own_title: String::new() }), Outcome::Saved(Ok(_))));
        }
        let picture = Job::PutMedia {
            deck: String::from("deck-0"),
            name: String::from("a.png"),
            bytes: vec![1, 2, 3],
        };
        assert!(matches!(run_job(&drive, picture), Outcome::MediaStored(Ok(_))), "a picture is no deck");
        match run_job(&drive, Job::List) {
            Outcome::Listed(Ok(decks)) => {
                let mut ids: Vec<String> = decks.iter().map(|d| d.id.clone()).collect();
                ids.sort();
                assert_eq!(ids, vec!["deck-0", "deck-1", "deck-2", "deck-3", "deck-4"]);
                assert!(decks.iter().all(|d| d.modified.is_some()), "the date comes with the listing");
            }
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// User ruling 2026-10-02: every durable write - exports included - goes
    /// INTO the data tree through the drive (the PDF / PNG went to a save
    /// dialog's path, outside the tree a later S3 sync diffs).
    #[test]
    fn an_export_is_written_into_show_exports_in_the_data_tree() {
        let root = temp_root("export");
        let drive = local_drive(root.clone());
        match run_job(
            &drive,
            Job::Export {
                name: String::from("Azlin Workspace.pdf"),
                bytes: vec![b'%', b'P', b'D', b'F'],
            },
        ) {
            Outcome::Exported(Ok(key)) => assert_eq!(key, "show/exports/Azlin Workspace.pdf"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            std::fs::read(root.join("show/exports/Azlin Workspace.pdf")).expect("the file"),
            b"%PDF".to_vec()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_deck_is_an_error_not_a_panic() {
        let root = temp_root("missing");
        let drive = local_drive(root.clone());
        assert!(matches!(
            run_job(&drive, Job::Load { id: String::from("nope") }),
            Outcome::Loaded(Err(_))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_keys_of_a_deck_its_media_and_an_export() {
        assert_eq!(deck_key("x"), "show/x/deck.json");
        assert_eq!(deck_id_of("show/x/deck.json"), Some("x"));
        assert_eq!(deck_id_of("show/x/media/deck.json"), None);
        assert_eq!(deck_id_of("show/exports/a.pdf"), None);
        assert_eq!(export_key("a.pdf"), "show/exports/a.pdf");
        assert_eq!(media_key("x", "media/a.png"), "show/x/media/a.png");
    }
}

#[cfg(test)]
#[path = "storage_test.rs"]
mod storage_test;
