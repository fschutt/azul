//! The library: every note with its notebook and tags, and what the note
//! list shows for a scope, a search and a sort.
//!
//! The files (the S3 split: durable data are files, one per note):
//!
//! ```text
//! notes/<notebook>/<uuid>.md            one note (front matter + Markdown)
//! notes/<notebook>/<uuid>/assets/<file> its pasted / dropped images
//! notes/<notebook>/.notebook            an empty notebook's marker
//! notes/.trash/<notebook>/<uuid>.md     a deleted note, restorable
//! notes/.history/<uuid>/<stamp>.md      a version, one per save
//! ```
//!
//! A notebook is a `/` path (`Work/Offsite`): nested notebooks are nested
//! folders. The note's body is azul's `RichTextDoc` (the shared rich-text
//! editor's document); nothing else here knows azul.

use std::collections::BTreeSet;

use azul::widgets::RichTextDoc;

use crate::markdown::{self, Meta};

/// `text` cut to `max` characters, with an ellipsis when cut.
#[must_use]
pub fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('\u{2026}');
    }
    out
}

/// AzNotes' folder in the data root (azlin-appkit's `app_folder`).
pub const APP_FOLDER: &str = "notes";
/// Every key of the app starts here.
pub const NOTES_ROOT: &str = "notes/";
/// The trash folder under the root; a trashed note keeps its notebook path
/// below it.
pub const TRASH: &str = ".trash";
/// The versions folder under the root.
pub const HISTORY: &str = ".history";
/// The marker object of a notebook without notes.
pub const NOTEBOOK_MARKER: &str = ".notebook";
/// Where a note goes when no notebook is chosen.
pub const DEFAULT_NOTEBOOK: &str = "Notes";
/// The title shown for a note without one.
pub const UNTITLED: &str = "Untitled";
/// What the window calls an untitled note (its file keeps [`UNTITLED`]).
pub const UNTITLED_KEY: &str = "aznotes-untitled";

/// One note in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// The file name without `.md` (a UUID for notes AzNotes created).
    pub id: String,
    /// `Work/Offsite`; a trashed note's starts with `.trash/`.
    pub notebook: String,
    pub meta: Meta,
    pub doc: RichTextDoc,
    /// The file as last read or written: an identical save is skipped, a
    /// different file on disk is an edit made elsewhere.
    pub saved: String,
    /// The key the file was last written under, when the note has moved
    /// since (the save deletes it).
    pub moved_from: Option<String>,
    /// Edited since the last save.
    pub dirty: bool,
    /// Bumped by every edit: a save that took generation `g` leaves the
    /// note dirty when an edit came in while it ran.
    pub generation: u64,
    /// The file's modified time (seconds) as last read or written: a
    /// rescan reads only files whose time differs.
    pub file_modified: u64,
    /// Title, text, tags and notebook, folded (the search's haystack).
    pub haystack: String,
    /// The first line of text that is not the title.
    pub preview: String,
}

impl Note {
    /// A new, empty note.
    #[must_use]
    pub fn new(id: &str, notebook: &str, now: u64) -> Note {
        let mut note = Note {
            id: id.to_string(),
            notebook: notebook.to_string(),
            meta: Meta {
                created: now,
                modified: now,
                ..Meta::default()
            },
            doc: RichTextDoc::create(),
            saved: String::new(),
            moved_from: None,
            dirty: true,
            generation: 1,
            file_modified: 0,
            haystack: String::new(),
            preview: String::new(),
        };
        note.refresh();
        note
    }

    /// The note of a file read from `key`; `None` when the key is not a
    /// note's.
    #[must_use]
    pub fn from_file(key: &str, text: &str, file_modified: u64) -> Option<Note> {
        let (notebook, id) = parse_note_key(key)?;
        let (meta, doc) = markdown::parse_note(text, file_modified);
        let mut note = Note {
            id,
            notebook,
            meta,
            doc,
            saved: text.to_string(),
            moved_from: None,
            dirty: false,
            generation: 0,
            file_modified,
            haystack: String::new(),
            preview: String::new(),
        };
        note.show_front_matter_in_text();
        note.adopt_text();
        Some(note)
    }

    /// The note of a text file that arrived from outside (dropped on the window, opened with the app,
    /// shared to it): `text` is Markdown with or without a front matter, as `from_file` reads it;
    /// `file_modified` is the file's own date where it has one. The note is NOT in the drive yet
    /// (`saved` is empty and it is dirty), so its first save writes it; it was modified `now`.
    #[must_use]
    pub fn arrived(id: &str, notebook: &str, text: &str, file_modified: Option<u64>, now: u64) -> Note {
        let (meta, doc) = markdown::parse_note(text, file_modified.unwrap_or(now));
        let mut note = Note {
            id: id.to_string(),
            notebook: notebook.to_string(),
            meta,
            doc,
            saved: String::new(),
            moved_from: None,
            dirty: true,
            generation: 1,
            file_modified: 0,
            haystack: String::new(),
            preview: String::new(),
        };
        note.show_front_matter_in_text();
        note.adopt_text();
        note.meta.modified = now.max(note.meta.created);
        note
    }

    /// The file this note is written as.
    #[must_use]
    pub fn to_file(&self) -> String {
        markdown::note_to_file(&self.meta, &self.doc)
    }

    #[must_use]
    pub fn key(&self) -> String {
        note_key(&self.notebook, &self.id)
    }

    /// Where its images go.
    #[must_use]
    pub fn assets_prefix(&self) -> String {
        assets_prefix(&self.notebook, &self.id)
    }

    /// The title, or "Untitled".
    #[must_use]
    pub fn display_title(&self) -> &str {
        let title = self.meta.title.trim();
        if title.is_empty() {
            UNTITLED
        } else {
            title
        }
    }

    /// The title as the window says it: a page without one is "Untitled" in the window's language.
    #[must_use]
    pub fn shown_title(&self) -> String {
        if self.meta.title.trim().is_empty() {
            azul_appkit::l10n::t(UNTITLED_KEY)
        } else {
            self.display_title().to_string()
        }
    }

    #[must_use]
    pub fn is_trashed(&self) -> bool {
        is_trash_path(&self.notebook)
    }

    /// The notebook without the trash prefix.
    #[must_use]
    pub fn home_notebook(&self) -> &str {
        self.notebook
            .strip_prefix(TRASH)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(&self.notebook)
    }

    /// Recomputes the search haystack and the preview (after any edit).
    pub fn refresh(&mut self) {
        let mut hay = String::new();
        hay.push_str(&self.meta.title);
        hay.push('\n');
        hay.push_str(self.doc.plain_text().as_str());
        hay.push('\n');
        for tag in &self.meta.tags {
            hay.push('#');
            hay.push_str(tag);
            hay.push(' ');
        }
        hay.push('\n');
        hay.push_str(self.home_notebook());
        self.haystack = azul_pim::search::fold(&hay);
        self.preview = self.doc.preview(self.meta.title.as_str()).as_str().to_string();
    }

    /// Takes the title and the tags from the text, as Apple Notes does: the
    /// first line is the title, every `#tag` in the text a tag. The front
    /// matter keeps writing both, for search and for other programs.
    pub fn adopt_text(&mut self) {
        self.meta.title = markdown::derived_title(&self.doc);
        self.meta.tags = markdown::inline_tags(self.doc.plain_text().as_str());
        self.refresh();
    }

    /// A note whose front matter holds a title or tags its text lacks (an
    /// older AzNotes wrote them there, as might another program): the
    /// title becomes its first line, the missing tags a line of inline tags
    /// at its end, so the text holds everything the note shows. The file
    /// changes with the next edit's save.
    fn show_front_matter_in_text(&mut self) {
        let title = self.meta.title.trim().to_string();
        let needs_title = !title.is_empty() && markdown::derived_title(&self.doc) != title;
        let present = markdown::inline_tags(self.doc.plain_text().as_str());
        let missing: Vec<String> = self
            .meta
            .tags
            .iter()
            .filter(|t| !present.iter().any(|p| p.to_lowercase() == t.to_lowercase()))
            .map(|t| format!("#{}", t.split_whitespace().collect::<Vec<_>>().join("-")))
            .collect();
        if !needs_title && missing.is_empty() {
            return;
        }
        let mut text = String::new();
        if needs_title {
            text.push_str("# ");
            text.push_str(&title);
            text.push_str("\n\n");
        }
        text.push_str(self.doc.to_markdown().as_str());
        if !missing.is_empty() {
            while !text.ends_with("\n\n") {
                text.push('\n');
            }
            text.push_str(&missing.join(" "));
            text.push('\n');
        }
        self.doc = RichTextDoc::create_from_markdown(text.as_str());
    }

    /// Marks the note as needing a save (without a new modified date: a
    /// pin, a move).
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.generation += 1;
    }

    /// Marks the note edited at `now`.
    pub fn touch(&mut self, now: u64) {
        self.meta.modified = now.max(self.meta.created);
        self.mark_dirty();
    }

    /// Moves the note to `notebook` (the next save deletes the old file).
    pub fn move_to(&mut self, notebook: &str) {
        if self.notebook == notebook {
            return;
        }
        if self.moved_from.is_none() && !self.saved.is_empty() {
            self.moved_from = Some(self.key());
        }
        self.notebook = notebook.to_string();
        self.mark_dirty();
        self.refresh();
    }

    /// Whether the note has `tag` (ignoring case).
    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        self.meta.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
    }

    /// Adds `tag` (cleaned; once). Returns whether it was added.
    pub fn add_tag(&mut self, tag: &str) -> bool {
        let tag = azul_pim::task::normalize_tag(tag);
        if tag.is_empty() || self.has_tag(&tag) {
            return false;
        }
        self.meta.tags.push(tag);
        self.refresh();
        true
    }

    /// Removes `tag`. Returns whether it was there.
    pub fn remove_tag(&mut self, tag: &str) -> bool {
        let before = self.meta.tags.len();
        self.meta.tags.retain(|t| !t.eq_ignore_ascii_case(tag));
        let removed = self.meta.tags.len() != before;
        if removed {
            self.refresh();
        }
        removed
    }
}

// ==== Keys ====

/// `notes/<notebook>/<id>.md` (`notes/<id>.md` without a notebook).
#[must_use]
pub fn note_key(notebook: &str, id: &str) -> String {
    if notebook.is_empty() {
        format!("{NOTES_ROOT}{id}.md")
    } else {
        format!("{NOTES_ROOT}{notebook}/{id}.md")
    }
}

/// `notes/<notebook>/<id>/assets/`.
#[must_use]
pub fn assets_prefix(notebook: &str, id: &str) -> String {
    if notebook.is_empty() {
        format!("{NOTES_ROOT}{id}/assets/")
    } else {
        format!("{NOTES_ROOT}{notebook}/{id}/assets/")
    }
}

/// `notes/<notebook>/.notebook`.
#[must_use]
pub fn marker_key(notebook: &str) -> String {
    format!("{NOTES_ROOT}{notebook}/{NOTEBOOK_MARKER}")
}

/// `notes/.history/<id>/`.
#[must_use]
pub fn history_prefix(id: &str) -> String {
    format!("{NOTES_ROOT}{HISTORY}/{id}/")
}

/// `notes/.history/<id>/<stamp>.md`; the stamp (`20260930T081000Z`) sorts
/// by time.
#[must_use]
pub fn history_key(id: &str, unix_secs: u64) -> String {
    format!("{}{}.md", history_prefix(id), azul_storage::time::amz_date(unix_secs))
}

/// The time of a version key, from its stamp.
#[must_use]
pub fn history_time(key: &str) -> Option<u64> {
    let stamp = key.rsplit('/').next()?.strip_suffix(".md")?;
    // 20260930T081000Z -> 2026-09-30T08:10:00Z
    if stamp.len() != 16 {
        return None;
    }
    let iso = format!(
        "{}-{}-{}T{}:{}:{}Z",
        stamp.get(0..4)?,
        stamp.get(4..6)?,
        stamp.get(6..8)?,
        stamp.get(9..11)?,
        stamp.get(11..13)?,
        stamp.get(13..15)?
    );
    azul_storage::time::parse_iso8601(&iso)
}

/// `(notebook, id)` of a note's key; `None` for anything else (an asset, a
/// version, a marker, a file that is not Markdown).
#[must_use]
pub fn parse_note_key(key: &str) -> Option<(String, String)> {
    let rest = key.strip_prefix(NOTES_ROOT)?;
    let stem = rest.strip_suffix(".md")?;
    if rest.starts_with(&format!("{HISTORY}/")) {
        return None;
    }
    let (notebook, id) = match stem.rfind('/') {
        Some(i) => (&stem[..i], &stem[i + 1..]),
        None => ("", stem),
    };
    if id.is_empty() || id.starts_with('.') {
        return None;
    }
    // A Markdown file inside a note's assets folder is an asset.
    if notebook.contains('/') && notebook.rsplit('/').next() == Some("assets") {
        return None;
    }
    Some((notebook.to_string(), id.to_string()))
}

/// The notebook of a marker key (`notes/Work/.notebook` -> `Work`).
#[must_use]
pub fn parse_marker_key(key: &str) -> Option<String> {
    let rest = key.strip_prefix(NOTES_ROOT)?;
    let notebook = rest.strip_suffix(&format!("/{NOTEBOOK_MARKER}"))?;
    (!notebook.is_empty() && !is_trash_path(notebook)).then(|| notebook.to_string())
}

/// A notebook path under the trash.
#[must_use]
pub fn is_trash_path(notebook: &str) -> bool {
    notebook == TRASH || notebook.starts_with(&format!("{TRASH}/"))
}

/// The trash path of `notebook`.
#[must_use]
pub fn trash_path(notebook: &str) -> String {
    if notebook.is_empty() {
        TRASH.to_string()
    } else {
        format!("{TRASH}/{notebook}")
    }
}

/// The longest name of ONE notebook, in characters: a folder name is read at a glance, and a file
/// system allows 255 bytes of it (a name of 80 characters of any script fits).
pub const MAX_NOTEBOOK_NAME_CHARS: usize = 80;

/// The deepest nesting of notebooks (`Work/Offsite/2027/...`): deeper is a filing system, not a
/// notebook, and the sidebar's tree indents each level.
pub const MAX_NOTEBOOK_DEPTH: usize = 8;

/// A notebook name the user typed, as a path: segments trimmed, no empty
/// segment, no `.` / `..`, nothing starting with `.` (the app's own
/// folders), no backslash or control character.
pub fn clean_notebook_path(name: &str) -> Result<String, &'static str> {
    let mut segments = Vec::new();
    for segment in name.split('/') {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if segment.starts_with('.') {
            return Err("aznotes-notebook-dot");
        }
        if segment.chars().count() > MAX_NOTEBOOK_NAME_CHARS {
            return Err("aznotes-notebook-too-long");
        }
        if segment.contains('\\') || segment.chars().any(char::is_control) {
            return Err("aznotes-notebook-backslash");
        }
        if segment == "assets" {
            return Err("aznotes-notebook-assets");
        }
        segments.push(segment.to_string());
    }
    if segments.is_empty() {
        return Err("aznotes-notebook-no-name");
    }
    if segments.len() > MAX_NOTEBOOK_DEPTH {
        return Err("aznotes-notebook-too-deep");
    }
    Ok(segments.join("/"))
}

/// The last segment of a notebook path (its name in the tree).
#[must_use]
pub fn notebook_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What the notebook at `path` is called on the screen: its last segment. The one new pages go into has the window's word for it as long
/// as it keeps the name its folder was made with: nobody chose that name.
#[must_use]
pub fn notebook_label(path: &str) -> String {
    if path == DEFAULT_NOTEBOOK {
        azul_appkit::l10n::t("aznotes-default-notebook")
    } else {
        notebook_name(path).to_string()
    }
}

/// Where a page is, on the screen: the notebooks from the outermost, `Work \u{203a} Offsite`.
#[must_use]
pub fn place_label(path: &str) -> String {
    if path == DEFAULT_NOTEBOOK {
        notebook_label(path)
    } else {
        path.replace('/', " \u{203a} ")
    }
}

/// The path `path` has once the notebook `from` is called `to`: `to` for `from` itself, `to/rest`
/// for the notebook `from/rest` inside it, and `None` for any other path (`Work2` is not inside `Work`).
#[must_use]
pub fn renamed_path(path: &str, from: &str, to: &str) -> Option<String> {
    if path == from {
        return Some(to.to_string());
    }
    path.strip_prefix(from)
        .and_then(|rest| rest.strip_prefix('/'))
        .map(|rest| format!("{to}/{rest}"))
}

/// Whether `inner` is `outer` or a notebook inside it.
#[must_use]
pub fn is_inside(inner: &str, outer: &str) -> bool {
    renamed_path(inner, outer, outer).is_some()
}

// ==== Queries ====

/// Which notes the list shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Pinned,
    /// A notebook and the notebooks inside it.
    Notebook(String),
    Tag(String),
    Trash,
}

impl Scope {
    /// The list's heading for the scope.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Scope::All => azul_appkit::l10n::t("aznotes-all-notes"),
            Scope::Pinned => azul_appkit::l10n::t("aznotes-pinned"),
            Scope::Notebook(path) => notebook_label(path),
            Scope::Tag(tag) => format!("#{tag}"),
            Scope::Trash => azul_appkit::l10n::t("aznotes-trash"),
        }
    }
}

/// What the list is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Modified,
    Created,
    Title,
}

impl SortKey {
    pub const ALL: [SortKey; 3] = [SortKey::Modified, SortKey::Created, SortKey::Title];

    /// The key's name in the window's language.
    #[must_use]
    pub fn label(self) -> String {
        azul_appkit::l10n::t(match self {
            SortKey::Modified => "aznotes-sort-modified",
            SortKey::Created => "aznotes-sort-created",
            SortKey::Title => "aznotes-title",
        })
    }

    /// The key's name in the settings file (as the bar's `/sort` takes it).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            SortKey::Modified => "modified",
            SortKey::Created => "created",
            SortKey::Title => "title",
        }
    }

    /// The key with this name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<SortKey> {
        SortKey::ALL.into_iter().find(|key| key.name() == name.trim())
    }

    /// The next key ("Arrange by" cycles).
    #[must_use]
    pub fn next(self) -> SortKey {
        match self {
            SortKey::Modified => SortKey::Created,
            SortKey::Created => SortKey::Title,
            SortKey::Title => SortKey::Modified,
        }
    }

    /// What the direction toggle says in this direction.
    #[must_use]
    pub fn direction_label(self, descending: bool) -> String {
        azul_appkit::l10n::t(match (self, descending) {
            (SortKey::Title, false) => "aznotes-sort-a-on-top",
            (SortKey::Title, true) => "aznotes-sort-z-on-top",
            (_, true) => "aznotes-sort-newest",
            (_, false) => "aznotes-sort-oldest",
        })
    }
}

/// The list's query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub scope: Scope,
    pub search: String,
    pub sort: SortKey,
    pub descending: bool,
}

impl Default for Query {
    fn default() -> Self {
        Query {
            scope: Scope::All,
            search: String::new(),
            sort: SortKey::Modified,
            descending: true,
        }
    }
}

impl Query {
    /// All pages in the order the settings file keeps (`by`: [`SortKey::name`], `down`: `true` or
    /// `false`); a missing or odd value keeps the default.
    #[must_use]
    pub fn sorted_as(by: Option<&str>, down: Option<&str>) -> Query {
        let mut query = Query::default();
        if let Some(sort) = by.and_then(SortKey::from_name) {
            query.sort = sort;
            query.descending = sort != SortKey::Title;
        }
        if let Some(down) = down.and_then(|d| d.trim().parse::<bool>().ok()) {
            query.descending = down;
        }
        query
    }
}

/// One row of the note list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    /// A section header ("Pinned", "Today").
    Section(String),
    /// A note: its index in [`Library::notes`].
    Note(usize),
}

/// The counts the navigation shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub all: usize,
    pub pinned: usize,
    pub trash: usize,
}

/// A notebook in the navigation tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookNode {
    pub name: String,
    pub path: String,
    /// Notes in it and in the notebooks inside it.
    pub count: usize,
    pub children: Vec<NotebookNode>,
}

/// Every note, and the notebooks that exist without notes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub notes: Vec<Note>,
    /// Notebooks with a marker (they show even when empty).
    pub notebooks: BTreeSet<String>,
}

/// Whether `note` is in `scope`.
#[must_use]
pub fn in_scope(note: &Note, scope: &Scope) -> bool {
    match scope {
        Scope::Trash => note.is_trashed(),
        _ if note.is_trashed() => false,
        Scope::All => true,
        Scope::Pinned => note.meta.pinned,
        Scope::Notebook(path) => {
            note.notebook == *path || note.notebook.starts_with(&format!("{path}/"))
        }
        Scope::Tag(tag) => note.has_tag(tag),
    }
}

/// Whether `note` matches every word of `search`: a word anywhere in the
/// title, text, tags or notebook; `#word` a tag that starts with it - in
/// any case, diacritics folded (azul_pim's search, as every Azlin app).
#[must_use]
pub fn matches_search(note: &Note, search: &str) -> bool {
    use azul_pim::search::{fold, Query};
    search.split_whitespace().all(|term| match term.strip_prefix('#') {
        Some(tag) if !tag.is_empty() => {
            let tag = fold(tag);
            note.meta.tags.iter().any(|t| fold(t).starts_with(&tag))
        }
        _ => Query::parse(term).matches_folded(&note.haystack),
    })
}

/// `tags` cleaned (azul_pim's `normalize_tag`, as AzTasks cleans them),
/// empty ones dropped, duplicates (ignoring case) once.
#[must_use]
pub fn clean_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = azul_pim::task::normalize_tag(tag);
        if !tag.is_empty() && !out.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
            out.push(tag);
        }
    }
    out
}

impl Library {
    #[must_use]
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.notes.iter().position(|n| n.id == id)
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    /// Adds `note`, or replaces the note with its id. Returns its index.
    pub fn upsert(&mut self, note: Note) -> usize {
        match self.index_of(&note.id) {
            Some(i) => {
                self.notes[i] = note;
                i
            }
            None => {
                self.notes.push(note);
                self.notes.len() - 1
            }
        }
    }

    /// Every notebook (outside the trash), parents included, sorted.
    #[must_use]
    pub fn notebook_paths(&self) -> Vec<String> {
        let mut all: BTreeSet<String> = BTreeSet::new();
        let mut add = |path: &str| {
            let mut so_far = String::new();
            for segment in path.split('/').filter(|s| !s.is_empty()) {
                if !so_far.is_empty() {
                    so_far.push('/');
                }
                so_far.push_str(segment);
                all.insert(so_far.clone());
            }
        };
        for note in self.notes.iter().filter(|n| !n.is_trashed()) {
            add(&note.notebook);
        }
        for notebook in &self.notebooks {
            add(notebook);
        }
        let mut paths: Vec<String> = all.into_iter().collect();
        paths.sort_by_key(|p| p.to_lowercase());
        paths
    }

    /// Whether a notebook is at `path`: it has a marker, a page, or a notebook inside it.
    #[must_use]
    pub fn has_notebook(&self, path: &str) -> bool {
        self.notebook_paths().iter().any(|p| p == path)
    }

    /// Calls the notebook `from` `to`, with everything in it: its pages (the Trash's too, so that a
    /// restored page finds its notebook under the new name) and its markers. Only the memory changes
    /// here; `store::rename_moves` moves the files. Returns how many pages moved.
    pub fn rename_notebook(&mut self, from: &str, to: &str) -> usize {
        let mut moved = 0;
        for note in &mut self.notes {
            let Some(home) = renamed_path(note.home_notebook(), from, to) else {
                continue;
            };
            note.notebook = if note.is_trashed() { trash_path(&home) } else { home };
            moved += 1;
        }
        self.notebooks = self
            .notebooks
            .iter()
            .map(|marker| renamed_path(marker, from, to).unwrap_or_else(|| marker.clone()))
            .collect();
        moved
    }

    /// Puts every page of the notebook `path` and of the notebooks inside it into the Trash and forgets
    /// their markers. Only the memory changes here; `store::trash_moves` moves the files. Returns how
    /// many pages moved.
    pub fn trash_notebook(&mut self, path: &str) -> usize {
        let mut moved = 0;
        for note in &mut self.notes {
            if note.is_trashed() || !is_inside(note.home_notebook(), path) {
                continue;
            }
            note.notebook = trash_path(note.home_notebook());
            moved += 1;
        }
        self.notebooks.retain(|marker| !is_inside(marker, path));
        moved
    }

    /// Notes in `path` and the notebooks inside it.
    #[must_use]
    pub fn count_in(&self, path: &str) -> usize {
        let scope = Scope::Notebook(path.to_string());
        self.notes.iter().filter(|n| in_scope(n, &scope)).count()
    }

    /// The notebooks as a tree, each with its count.
    #[must_use]
    pub fn notebook_tree(&self) -> Vec<NotebookNode> {
        fn build(lib: &Library, paths: &[String], parent: &str) -> Vec<NotebookNode> {
            paths
                .iter()
                .filter(|p| match p.rfind('/') {
                    Some(i) => &p[..i] == parent,
                    None => parent.is_empty(),
                })
                .map(|p| NotebookNode {
                    name: notebook_label(p),
                    path: p.clone(),
                    count: lib.count_in(p),
                    children: build(lib, paths, p),
                })
                .collect()
        }
        let paths = self.notebook_paths();
        build(self, &paths, "")
    }

    /// Every tag with its count (outside the trash), by name; tags that
    /// differ only in case are one.
    #[must_use]
    pub fn tags(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for note in self.notes.iter().filter(|n| !n.is_trashed()) {
            for tag in &note.meta.tags {
                match out.iter_mut().find(|(t, _)| t.eq_ignore_ascii_case(tag)) {
                    Some((_, n)) => *n += 1,
                    None => out.push((tag.clone(), 1)),
                }
            }
        }
        out.sort_by_key(|(t, _)| t.to_lowercase());
        out
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for note in &self.notes {
            if note.is_trashed() {
                counts.trash += 1;
            } else {
                counts.all += 1;
                if note.meta.pinned {
                    counts.pinned += 1;
                }
            }
        }
        counts
    }

    /// The indices of the notes `query` shows, in list order: pinned notes
    /// first (outside the trash), then by the sort key.
    #[must_use]
    pub fn matching(&self, query: &Query) -> Vec<usize> {
        let mut hits: Vec<usize> = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| in_scope(n, &query.scope) && matches_search(n, &query.search))
            .map(|(i, _)| i)
            .collect();
        let pin_first = !matches!(query.scope, Scope::Trash);
        hits.sort_by(|&a, &b| {
            let (na, nb) = (&self.notes[a], &self.notes[b]);
            let pinned = if pin_first {
                nb.meta.pinned.cmp(&na.meta.pinned)
            } else {
                core::cmp::Ordering::Equal
            };
            let key = match query.sort {
                SortKey::Modified => na.meta.modified.cmp(&nb.meta.modified),
                SortKey::Created => na.meta.created.cmp(&nb.meta.created),
                SortKey::Title => na
                    .display_title()
                    .to_lowercase()
                    .cmp(&nb.display_title().to_lowercase()),
            };
            let key = if query.descending { key.reverse() } else { key };
            pinned
                .then(key)
                .then_with(|| na.display_title().cmp(nb.display_title()))
                .then_with(|| na.id.cmp(&nb.id))
        });
        hits
    }

    /// The list's rows: [`Self::matching`] under section headers - "Pinned",
    /// then the date buckets of the sort key ("Today", "Yesterday",
    /// "Previous 7 days", "Previous 30 days", then months) when sorted by a
    /// date; by title, "Pinned" and "Notes" when there are pinned notes.
    /// `now` and `offset` (local time minus UTC, seconds) place the days.
    #[must_use]
    pub fn rows(&self, query: &Query, now: u64, offset: i64) -> Vec<ListRow> {
        let hits = self.matching(query);
        let pin_first = !matches!(query.scope, Scope::Trash | Scope::Pinned);
        let any_pinned = pin_first && hits.iter().any(|&i| self.notes[i].meta.pinned);
        let mut rows = Vec::with_capacity(hits.len() + 6);
        let mut current: Option<String> = None;
        for i in hits {
            let note = &self.notes[i];
            let section = if any_pinned && note.meta.pinned {
                Some(azul_appkit::l10n::t("aznotes-pinned"))
            } else {
                match query.sort {
                    SortKey::Title if any_pinned => Some(azul_appkit::l10n::t("aznotes-notes")),
                    SortKey::Title => None,
                    SortKey::Modified => Some(date_bucket(note.meta.modified, now, offset)),
                    SortKey::Created => Some(date_bucket(note.meta.created, now, offset)),
                }
            };
            if section.is_some() && section != current {
                if let Some(s) = &section {
                    rows.push(ListRow::Section(s.clone()));
                }
                current = section;
            }
            rows.push(ListRow::Note(i));
        }
        rows
    }
}

// ==== Dates ====

/// The local date-time of `unix` (UTC plus `offset` seconds).
fn local(unix: u64, offset: i64) -> Option<chrono::NaiveDateTime> {
    let secs = i64::try_from(unix).ok()?.saturating_add(offset);
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0).map(|d| d.naive_utc())
}

/// Days between `then` and `now` on the local calendar (0 = the same day).
fn days_ago(then: u64, now: u64, offset: i64) -> i64 {
    use chrono::Datelike;
    match (local(then, offset), local(now, offset)) {
        (Some(t), Some(n)) => i64::from(n.date().num_days_from_ce()) - i64::from(t.date().num_days_from_ce()),
        _ => 0,
    }
}

/// `date` in `style`, in the window's language.
fn said(style: azul_appkit::l10n::DateStyle, date: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    azul_appkit::l10n::date_text(style, date.year(), date.month(), date.day(), date.weekday().num_days_from_monday())
}

/// The kit's short weekday word of `date` ("Tue").
fn weekday_short_key(date: chrono::NaiveDate) -> &'static str {
    use chrono::Datelike;
    azul_pim::dates::weekday_short_message_id(date.weekday())
}

/// The section a note dated `then` sits in.
#[must_use]
pub fn date_bucket(then: u64, now: u64, offset: i64) -> String {
    match days_ago(then, now, offset) {
        i64::MIN..=0 => azul_appkit::l10n::t("kit-date-today"),
        1 => azul_appkit::l10n::t("kit-date-yesterday"),
        2..=6 => azul_appkit::l10n::t("aznotes-previous-7-days"),
        7..=29 => azul_appkit::l10n::t("aznotes-previous-30-days"),
        _ => local(then, offset)
            .map(|t| said(azul_appkit::l10n::DateStyle::MonthYear, t.date()))
            .unwrap_or_default(),
    }
}

/// A row's date: `09:14` today, `Yesterday`, a weekday this week, `Sep 30`
/// this year, `2025-09-30` before.
#[must_use]
pub fn short_date(then: u64, now: u64, offset: i64) -> String {
    use chrono::Datelike;
    let (Some(t), Some(n)) = (local(then, offset), local(now, offset)) else {
        return String::new();
    };
    match days_ago(then, now, offset) {
        i64::MIN..=0 => t.format("%H:%M").to_string(),
        1 => azul_appkit::l10n::t("kit-date-yesterday"),
        2..=6 => azul_appkit::l10n::t(crate::model::weekday_short_key(t.date())),
        _ if t.year() == n.year() => said(azul_appkit::l10n::DateStyle::DayShortMonth, t.date()),
        _ => t.format("%Y-%m-%d").to_string(),
    }
}

/// `Edited Tue 2026-09-30 08:10` style: the full local date and time (the weekday in the
/// window's language).
#[must_use]
pub fn long_date(then: u64, offset: i64) -> String {
    local(then, offset)
        .map(|t| format!("{} {}", azul_appkit::l10n::t(weekday_short_key(t.date())), t.format("%Y-%m-%d %H:%M")))
        .unwrap_or_default()
}

/// The note's text for the status bar: words and, for a checklist, how
/// much is done.
#[must_use]
pub fn status_text(note: &Note) -> String {
    let words = note.doc.word_count();
    let (done, total) = (note.doc.checklist_done(), note.doc.checklist_total());
    let mut out = azul_appkit::l10n::t_args("aznotes-words", &[("count", azul_appkit::l10n::Arg::from(words))]);
    if total > 0 {
        out.push_str(" | ");
        out.push_str(&azul_appkit::l10n::t_args(
            "aznotes-checked",
            &[("done", azul_appkit::l10n::Arg::from(done)), ("total", azul_appkit::l10n::Arg::from(total))],
        ));
    }
    out
}

/// One line of a comparison: kept, removed (only in the old text) or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Kept,
    Removed,
    Added,
}

/// The lines of `old` and `new` as a comparison (the longest common
/// subsequence of lines); `None` for texts too long to compare here.
#[must_use]
pub fn line_diff(old: &str, new: &str) -> Option<Vec<(Change, String)>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return None;
    }
    // lcs[i][j]: the common lines of a[i..] and b[j..].
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push((Change::Kept, a[i].to_string()));
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push((Change::Added, b[j].to_string()));
            j += 1;
        } else {
            out.push((Change::Removed, a[i].to_string()));
            i += 1;
        }
    }
    Some(out)
}

/// The preview line of a list row: the first line, else the tags.
#[must_use]
pub fn row_preview(note: &Note) -> String {
    if !note.preview.is_empty() {
        return note.preview.clone();
    }
    if !note.meta.tags.is_empty() {
        return truncate_chars(
            &note
                .meta
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" "),
            80,
        );
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_of_the_pages_is_read_back_from_the_settings() {
        for key in SortKey::ALL {
            assert_eq!(SortKey::from_name(key.name()), Some(key));
        }
        let kept = Query::sorted_as(Some("title"), Some("true"));
        assert_eq!((kept.sort, kept.descending), (SortKey::Title, true));
        assert_eq!(Query::sorted_as(None, None), Query::default());
        assert_eq!(Query::sorted_as(Some("size"), Some("yes")), Query::default());
    }

    const DAY: u64 = 86_400;
    /// 2026-09-30 12:00 UTC.
    const NOW: u64 = 1_790_769_600;

    fn note(id: &str, notebook: &str, title: &str, modified: u64) -> Note {
        let mut n = Note::new(id, notebook, modified);
        n.meta.title = title.to_string();
        n.dirty = false;
        n.refresh();
        n
    }

    #[test]
    fn the_first_line_of_a_note_is_its_title_and_its_hashtags_are_its_tags() {
        let n = Note::from_file("notes/Personal/a.md", "Groceries\n\nmilk and #Food, eggs #weekend\n", 0)
            .expect("a note");
        assert_eq!(n.display_title(), "Groceries");
        assert_eq!(n.meta.tags, vec!["Food".to_string(), "weekend".to_string()]);
        assert!(n.has_tag("food"));
    }

    #[test]
    fn editing_the_first_line_renames_the_note_and_a_new_hashtag_tags_it() {
        let mut n = Note::from_file("notes/Personal/a.md", "Old name\n\nbody\n", 0).expect("a note");
        n.doc = RichTextDoc::create_from_markdown("New name\n\nbody #ideas\n");
        n.adopt_text();
        assert_eq!(n.display_title(), "New name");
        assert_eq!(n.meta.tags, vec!["ideas".to_string()]);
    }

    #[test]
    fn a_note_with_a_title_and_tags_in_its_front_matter_shows_them_in_its_text() {
        let file = "---\ntitle: Offsite agenda\ntags: [planning, work]\n---\n\n# Goals\n\n- one\n";
        let n = Note::from_file("notes/Work/a.md", file, 0).expect("a note");
        let text = n.doc.plain_text().as_str().to_string();
        assert!(text.starts_with("Offsite agenda"), "the title is the first line: {text:?}");
        assert!(text.contains("#planning") && text.contains("#work"), "inline tags: {text:?}");
        assert_eq!(n.display_title(), "Offsite agenda");
        assert_eq!(n.meta.tags, vec!["planning".to_string(), "work".to_string()]);
    }

    #[test]
    fn a_file_that_arrives_is_a_new_unsaved_page_modified_now() {
        let n = Note::arrived("n1", "Inbox", "Ideas\n\nbuy a #boat\n", Some(NOW - 30 * DAY), NOW);
        assert_eq!(n.id, "n1");
        assert_eq!(n.notebook, "Inbox");
        assert_eq!(n.display_title(), "Ideas");
        assert_eq!(n.meta.tags, vec!["boat".to_string()]);
        // the file's own date is when the page was made, now is when it was last modified
        assert_eq!(n.meta.created, NOW - 30 * DAY);
        assert_eq!(n.meta.modified, NOW);
        // not in the drive yet: the first save writes it
        assert!(n.dirty);
        assert!(n.saved.is_empty());
        assert!(n.moved_from.is_none());
        assert_eq!(n.generation, 1);
        assert_ne!(n.to_file(), n.saved, "a save must find something to write");
    }

    #[test]
    fn a_file_without_a_date_arrives_made_and_modified_now() {
        let n = Note::arrived("n2", "Inbox", "Plain\n", None, NOW);
        assert_eq!((n.meta.created, n.meta.modified), (NOW, NOW));
    }

    #[test]
    fn a_file_with_a_front_matter_keeps_what_it_says() {
        let file = "---\ntitle: Offsite agenda\ntags: [planning]\npinned: true\n---\n\n# Goals\n";
        let n = Note::arrived("n3", "Work", file, Some(NOW - DAY), NOW);
        assert_eq!(n.display_title(), "Offsite agenda");
        assert!(n.meta.pinned);
        assert!(n.has_tag("planning"));
        let text = n.doc.plain_text().as_str().to_string();
        assert!(text.starts_with("Offsite agenda"), "the title is the first line: {text:?}");
    }

    #[test]
    fn an_empty_file_arrives_as_an_empty_page_that_is_still_written() {
        let n = Note::arrived("n4", "Inbox", "", None, NOW);
        assert!(n.dirty && n.saved.is_empty());
        assert!(!n.to_file().is_empty(), "the front matter is written");
    }

    fn library() -> Library {
        let mut offsite = note("a", "Work/Offsite", "Offsite agenda", NOW - 3600);
        offsite.meta.pinned = true;
        offsite.meta.tags = vec!["planning".to_string()];
        offsite.doc = RichTextDoc::create_from_markdown("# Offsite agenda\n\n- Bring laptops\n");
        offsite.refresh();
        let mut standup = note("b", "Work/Meetings", "Standup notes", NOW - 600);
        standup.meta.tags = vec!["Planning".to_string(), "daily".to_string()];
        standup.refresh();
        let recipe = note("c", "Personal/Recipes", "Pancakes", NOW - DAY);
        let old = note("d", "Personal", "Old idea", NOW - 40 * DAY);
        let mut gone = note("e", ".trash/Work", "Deleted", NOW - 2 * DAY);
        gone.refresh();
        let mut lib = Library {
            notes: vec![offsite, standup, recipe, old, gone],
            notebooks: BTreeSet::new(),
        };
        lib.notebooks.insert("Archive".to_string());
        lib
    }

    fn ids(lib: &Library, rows: &[ListRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                ListRow::Section(s) => format!("[{s}]"),
                ListRow::Note(i) => lib.notes[*i].id.clone(),
            })
            .collect()
    }

    #[test]
    fn keys_name_the_notebook_folder_and_parse_back() {
        assert_eq!(note_key("Work/Offsite", "abc"), "notes/Work/Offsite/abc.md");
        assert_eq!(
            parse_note_key("notes/Work/Offsite/abc.md"),
            Some(("Work/Offsite".to_string(), "abc".to_string()))
        );
        assert_eq!(parse_note_key("notes/abc.md"), Some((String::new(), "abc".to_string())));
        assert_eq!(parse_note_key("notes/.history/abc/20260930T081000Z.md"), None);
        assert_eq!(parse_note_key("notes/Work/abc/assets/readme.md"), None);
        assert_eq!(parse_note_key("notes/Work/abc/assets/pic.png"), None);
        assert_eq!(parse_note_key("notes/Work/.notebook"), None);
        assert_eq!(assets_prefix("Work", "abc"), "notes/Work/abc/assets/");
        assert_eq!(parse_marker_key("notes/Archive/.notebook"), Some("Archive".to_string()));
        assert_eq!(parse_marker_key("notes/.trash/Archive/.notebook"), None);
    }

    #[test]
    fn a_version_key_sorts_by_time_and_reads_its_time_back() {
        let key = history_key("abc", NOW);
        assert_eq!(key, "notes/.history/abc/20260930T120000Z.md");
        assert_eq!(history_time(&key), Some(NOW));
        assert!(history_key("abc", NOW - 1) < key);
    }

    #[test]
    fn notebook_names_are_cleaned_and_the_apps_folders_refused() {
        assert_eq!(clean_notebook_path(" Work / Offsite "), Ok("Work/Offsite".to_string()));
        assert!(clean_notebook_path(".trash").is_err());
        assert!(clean_notebook_path("a/../b").is_err());
        assert!(clean_notebook_path("  /  ").is_err());
        assert!(clean_notebook_path("x/assets").is_err());
        // limits: a name and a depth, each refused with its reason
        let longest = "n".repeat(MAX_NOTEBOOK_NAME_CHARS);
        assert_eq!(clean_notebook_path(&longest), Ok(longest.clone()));
        assert_eq!(clean_notebook_path(&format!("{longest}n")), Err("aznotes-notebook-too-long"));
        let deepest = ["d"; MAX_NOTEBOOK_DEPTH].join("/");
        assert_eq!(clean_notebook_path(&deepest), Ok(deepest.clone()));
        assert_eq!(clean_notebook_path(&format!("{deepest}/d")), Err("aznotes-notebook-too-deep"));
        // characters are counted, not bytes
        let wide = "\u{e4}".repeat(MAX_NOTEBOOK_NAME_CHARS);
        assert_eq!(clean_notebook_path(&wide), Ok(wide.clone()));
    }

    #[test]
    fn the_words_of_the_notebook_limits_name_the_limits() {
        for (file, text) in [("en", include_str!("../resources/en.ftl")), ("de", include_str!("../resources/de.ftl"))] {
            let line = |key: &str| text.lines().find(|l| l.starts_with(key)).unwrap_or_default();
            assert!(line("aznotes-notebook-too-long =").contains(&MAX_NOTEBOOK_NAME_CHARS.to_string()), "{file}");
            assert!(line("aznotes-notebook-too-deep =").contains(&MAX_NOTEBOOK_DEPTH.to_string()), "{file}");
        }
    }

    #[test]
    fn search_matches_every_word_in_title_text_tags_or_notebook() {
        let lib = library();
        let hit = |q: &str| -> Vec<String> {
            let query = Query {
                search: q.to_string(),
                ..Query::default()
            };
            let mut ids: Vec<String> = lib.matching(&query).iter().map(|&i| lib.notes[i].id.clone()).collect();
            ids.sort();
            ids
        };
        assert_eq!(hit("laptops"), vec!["a"]);
        assert_eq!(hit("LAPTOPS offsite"), vec!["a"], "every word, any case");
        assert_eq!(hit("#plan"), vec!["a", "b"], "a tag prefix, any case");
        assert_eq!(hit("recipes"), vec!["c"], "the notebook");
        assert_eq!(hit("deleted"), Vec::<String>::new(), "the trash is not searched outside it");
        assert_eq!(hit("").len(), 4);
    }

    /// The search box of every Azlin app folds diacritics (azul_pim::search): "kruger" finds Krüger, "#cafe" the tag "Café".
    #[test]
    fn search_folds_diacritics_in_words_and_tags() {
        let mut lib = library();
        let mut visit = note("f", "Personal", "Visit Krüger", NOW - 60);
        visit.meta.tags = vec!["Café".to_string()];
        visit.refresh();
        lib.notes.push(visit);
        let hit = |q: &str| -> Vec<String> {
            let query = Query {
                search: q.to_string(),
                ..Query::default()
            };
            lib.matching(&query).iter().map(|&i| lib.notes[i].id.clone()).collect()
        };
        assert_eq!(hit("kruger"), vec!["f"]);
        assert_eq!(hit("KRÜGER visit"), vec!["f"]);
        assert_eq!(hit("#cafe"), vec!["f"], "a tag prefix, diacritics folded");
    }

    /// Tags are cleaned as every Azlin app cleans them
    /// (azul_pim::task::normalize_tag).
    #[test]
    fn a_tag_is_cleaned_once_and_kept_once() {
        let mut n = note("g", "Work", "Tags", NOW);
        assert!(n.add_tag("  #Work "));
        assert!(!n.add_tag("work"), "ignoring case, once");
        assert!(!n.add_tag("#"), "nothing left");
        assert_eq!(n.meta.tags, vec!["Work".to_string()]);
        assert_eq!(
            clean_tags(["#Work", "work", " ideas ", "", "#"]),
            vec!["Work".to_string(), "ideas".to_string()]
        );
    }

    #[test]
    fn scopes_pick_pinned_notebooks_with_their_children_tags_and_the_trash() {
        let lib = library();
        let scope = |scope: Scope| -> Vec<String> {
            let query = Query {
                scope,
                ..Query::default()
            };
            lib.matching(&query).iter().map(|&i| lib.notes[i].id.clone()).collect()
        };
        assert_eq!(scope(Scope::Pinned), vec!["a"]);
        assert_eq!(scope(Scope::Notebook("Work".to_string())), vec!["a", "b"], "pinned first");
        assert_eq!(scope(Scope::Notebook("Personal".to_string())), vec!["c", "d"]);
        assert_eq!(scope(Scope::Tag("planning".to_string())), vec!["a", "b"]);
        assert_eq!(scope(Scope::Trash), vec!["e"]);
    }

    #[test]
    fn the_list_puts_pinned_notes_first_then_date_sections() {
        let _words = crate::l10n::in_english();
        let lib = library();
        let rows = lib.rows(&Query::default(), NOW, 0);
        assert_eq!(
            ids(&lib, &rows),
            vec!["[Pinned]", "a", "[Today]", "b", "[Yesterday]", "c", "[August 2026]", "d"]
        );
        let by_title = Query {
            sort: SortKey::Title,
            descending: false,
            ..Query::default()
        };
        assert_eq!(
            ids(&lib, &lib.rows(&by_title, NOW, 0)),
            vec!["[Pinned]", "a", "[Notes]", "d", "c", "b"]
        );
        let oldest_first = Query {
            descending: false,
            ..Query::default()
        };
        assert_eq!(
            ids(&lib, &lib.rows(&oldest_first, NOW, 0)),
            vec!["[Pinned]", "a", "[August 2026]", "d", "[Yesterday]", "c", "[Today]", "b"]
        );
    }

    #[test]
    fn the_navigation_counts_notebooks_with_their_children_and_tags_ignoring_case() {
        let lib = library();
        assert_eq!(
            lib.notebook_paths(),
            vec!["Archive", "Personal", "Personal/Recipes", "Work", "Work/Meetings", "Work/Offsite"]
        );
        let tree = lib.notebook_tree();
        let names: Vec<(&str, usize)> = tree.iter().map(|n| (n.name.as_str(), n.count)).collect();
        assert_eq!(names, vec![("Archive", 0), ("Personal", 2), ("Work", 2)]);
        assert_eq!(tree[2].children.len(), 2);
        assert_eq!(lib.tags(), vec![("daily".to_string(), 1), ("planning".to_string(), 2)]);
        assert_eq!(
            lib.counts(),
            Counts {
                all: 4,
                pinned: 1,
                trash: 1
            }
        );
    }

    #[test]
    fn dates_read_as_a_person_would_say_them() {
        let _words = crate::l10n::in_english();
        assert_eq!(short_date(NOW - 600, NOW, 0), "11:50");
        assert_eq!(short_date(NOW - DAY, NOW, 0), "Yesterday");
        assert_eq!(short_date(NOW - 3 * DAY, NOW, 0), "Sun");
        assert_eq!(short_date(NOW - 40 * DAY, NOW, 0), "21 Aug", "the kit's short date");
        assert_eq!(short_date(NOW - 400 * DAY, NOW, 0), "2025-08-26");
        assert_eq!(date_bucket(NOW - 10 * DAY, NOW, 0), "Previous 30 days");
        // 23:00 UTC yesterday is 01:00 today two hours east.
        assert_eq!(days_ago(NOW - 13 * 3600, NOW, 0), 1);
        assert_eq!(days_ago(NOW - 13 * 3600, NOW, 2 * 3600), 0);
    }

    #[test]
    fn a_note_moves_trashes_and_keeps_its_old_key_for_the_save() {
        let mut n = note("a", "Work", "x", NOW);
        n.saved = "---\n".to_string();
        n.move_to(&trash_path("Work"));
        assert!(n.is_trashed());
        assert_eq!(n.home_notebook(), "Work");
        assert_eq!(n.moved_from.as_deref(), Some("notes/Work/a.md"));
        assert_eq!(n.key(), "notes/.trash/Work/a.md");
        assert!(n.add_tag("#Ideas"));
        assert!(!n.add_tag("ideas"), "once, ignoring case");
        assert!(n.remove_tag("IDEAS"));
    }

    #[test]
    fn a_line_diff_keeps_common_lines_and_marks_the_rest() {
        let diff = line_diff("a\nb\nc\n", "a\nc\nd\n").expect("short texts compare");
        assert_eq!(
            diff,
            vec![
                (Change::Kept, "a".to_string()),
                (Change::Removed, "b".to_string()),
                (Change::Kept, "c".to_string()),
                (Change::Added, "d".to_string()),
            ]
        );
        assert_eq!(line_diff("", "x").expect("compares"), vec![(Change::Added, "x".to_string())]);
    }

    #[test]
    fn a_note_file_reads_back_into_the_same_note() {
        let _words = crate::l10n::in_english();
        let mut n = note("a", "Work", "Offsite", NOW);
        n.doc = RichTextDoc::create_from_markdown("Offsite\n\n- [ ] book the room\n\n#work\n");
        n.adopt_text();
        let file = n.to_file();
        let back = Note::from_file("notes/Work/a.md", &file, 0).expect("a note key");
        assert_eq!(back.meta, n.meta);
        assert_eq!(back.doc, n.doc);
        assert_eq!(status_text(&back), "5 words | 0 of 1 done");
    }
    #[test]
    fn a_path_is_renamed_only_inside_the_notebook() {
        assert_eq!(renamed_path("Work", "Work", "Job"), Some("Job".to_string()));
        assert_eq!(renamed_path("Work/Offsite", "Work", "Job"), Some("Job/Offsite".to_string()));
        assert_eq!(renamed_path("Work2", "Work", "Job"), None);
        assert_eq!(renamed_path("Personal", "Work", "Job"), None);
        assert!(is_inside("Work/Offsite/2027", "Work"));
        assert!(is_inside("Work", "Work"));
        assert!(!is_inside("Workshop", "Work"));
    }

    #[test]
    fn renaming_a_notebook_moves_its_pages_the_trash_and_the_markers() {
        let mut lib = library();
        lib.notebooks.insert("Work/Ideas".to_string());
        let moved = lib.rename_notebook("Work", "Job");
        assert_eq!(moved, 3, "the offsite page, the standup page and the trashed one");
        assert_eq!(lib.get("a").map(|n| n.notebook.as_str()), Some("Job/Offsite"));
        assert_eq!(lib.get("b").map(|n| n.notebook.as_str()), Some("Job/Meetings"));
        assert_eq!(lib.get("e").map(|n| n.notebook.as_str()), Some(".trash/Job"), "a trashed page keeps its place in the Trash");
        assert_eq!(lib.get("c").map(|n| n.notebook.as_str()), Some("Personal/Recipes"));
        assert!(lib.notebooks.contains("Job/Ideas") && lib.notebooks.contains("Archive"));
        assert!(!lib.has_notebook("Work") && lib.has_notebook("Job/Offsite") && lib.has_notebook("Job"));
    }

    #[test]
    fn trashing_a_notebook_puts_its_pages_in_the_trash_and_forgets_its_markers() {
        let mut lib = library();
        lib.notebooks.insert("Personal/Empty".to_string());
        let moved = lib.trash_notebook("Personal");
        assert_eq!(moved, 2, "the recipe and the old idea");
        assert_eq!(lib.get("c").map(|n| n.notebook.as_str()), Some(".trash/Personal/Recipes"));
        assert_eq!(lib.get("d").map(|n| n.notebook.as_str()), Some(".trash/Personal"));
        assert!(lib.get("c").is_some_and(Note::is_trashed));
        assert!(!lib.notebooks.iter().any(|m| m.starts_with("Personal")), "{:?}", lib.notebooks);
        assert!(!lib.has_notebook("Personal"));
        assert_eq!(lib.trash_notebook("Personal"), 0, "nothing is left to move");
        assert_eq!(lib.get("e").map(|n| n.notebook.as_str()), Some(".trash/Work"), "another notebook's trash stays");
    }
}
