//! The app's state and the glue between an open file and azul's CodeView:
//! the data callback (a line's text and colours from the piece table and
//! the highlighter), the edits applied, undo / redo, find / replace, go to
//! line; the palette, the search over the folder.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};

use azul::{
    callbacks::RefAny,
    str::String as AzString,
    widgets::{CodeTokenKind, CodeViewEdit, CodeViewLine, CodeViewMark, CodeViewPosition, CodeViewSpan, CodeViewView},
};
use azul_appkit::find::TextMatch;

use crate::{
    buffer::{Edit, LineEnding, Pos, TextBuffer},
    diagnostics::{Diagnostics, Severity},
    format, git,
    highlight::{Grammar, Highlighter, TokenKind},
    keymap::{Keymap, MetaKey, Preset},
    keyrow::{self, KeyAction},
    marks::{self, LineMarks},
    search::{self, Found},
    session::{self, Session},
    storage::FileHits,
    tasks::Task,
    terminal::Panel,
    textops::{self, TextCommand},
    workspace::{doc_ident, file_name, quick_matches_recent, touch_recent, Root, TabDoc, Tabs, Workspace, QUICK_MAX},
};

/// The text of an open file: the CodeView's data (its own `RefAny`, apart
/// from the app's state, so the data callback borrows only this).
pub struct DocText {
    pub buffer: TextBuffer,
    pub highlighter: Highlighter,
    /// A line too far for the UI thread asked for colours: the walk the
    /// highlight timer starts.
    pub walk_to: Option<usize>,
    /// A walk is running.
    pub walking: bool,
    /// The lines a tool found a problem in (the gutter marks them).
    pub marks: LineMarks,
}

/// One open file (a tab).
pub struct Doc {
    pub id: u64,
    /// Where the file is: the workspace's root, or its own folder for a file
    /// opened alone (Open File..., a file named on the command line).
    pub root: Root,
    /// The key in `root` (`src/main.rs`).
    pub key: String,
    /// The file's place on disk ([`doc_ident`]): what tells two open files
    /// apart.
    pub ident: String,
    pub name: String,
    /// The [`DocText`].
    pub text: RefAny,
    /// The CodeView's state (cursors, scroll).
    pub view: CodeViewView,
    /// Kept from the text after every change (the window reads these
    /// without borrowing the text).
    pub line_count: u32,
    pub dirty: bool,
    pub language: String,
    pub ending: LineEnding,
    /// The mark (Emacs' C-SPC): while it is set, a motion of [`TextCommand`] extends the selection from it.
    pub mark: Option<Pos>,
}

impl TabDoc for Doc {
    // The tab's identity is the file's `ident` (its root and its key together), not the bare `key`.
    #[allow(clippy::misnamed_getters)]
    fn key(&self) -> &str {
        &self.ident
    }
}

impl Doc {
    /// File `key` of `root`, read: `bytes` (UTF-8, invalid bytes
    /// replaced).
    #[must_use]
    pub fn open(id: u64, root: &Root, key: &str, bytes: &[u8], grammar: &Arc<Grammar>) -> Doc {
        let text = String::from_utf8_lossy(bytes);
        let buffer = TextBuffer::from_text(&text);
        let first_line = buffer.line(0);
        let name = file_name(key).to_string();
        let highlighter = Highlighter::new(Arc::clone(grammar), key, &first_line);
        let language = highlighter.language().to_string();
        let line_count = u32::try_from(buffer.line_count()).unwrap_or(u32::MAX);
        let ending = buffer.line_ending();
        Doc {
            id,
            root: root.clone(),
            key: key.to_string(),
            ident: doc_ident(root, key),
            name,
            text: RefAny::new(DocText {
                buffer,
                highlighter,
                walk_to: None,
                walking: false,
                marks: LineMarks::default(),
            }),
            view: CodeViewView::create(),
            line_count,
            dirty: false,
            language,
            ending,
            mark: None,
        }
    }

    /// Runs `f` on the text (`None` while it is borrowed elsewhere).
    pub fn with_text<R>(&self, f: impl FnOnce(&mut DocText) -> R) -> Option<R> {
        let mut handle = self.text.clone();
        let mut guard = handle.downcast_mut::<DocText>()?;
        Some(f(&mut guard))
    }

    /// The line count and the dirty flag read again from the text (stdout
    /// `AZCODE_DIRTY <key> 1|0` when the flag turns).
    pub fn refresh(&mut self) {
        if let Some((count, dirty)) = self.with_text(|t| (t.buffer.line_count(), t.buffer.is_dirty())) {
            self.line_count = u32::try_from(count).unwrap_or(u32::MAX);
            if dirty != self.dirty {
                println!("AZCODE_DIRTY {} {}", self.key, u8::from(dirty));
            }
            self.dirty = dirty;
        }
    }

    /// Selects `found` and brings it in sight.
    pub fn select(&mut self, found: Found) {
        self.view.select(position(found.start_pos()), position(found.end_pos()));
        self.view.reveal_line(position(found.start_pos()).line);
    }

    /// The CodeView's edits applied as one undo step; the highlighter
    /// forgets what they changed.
    pub fn apply_edits(&mut self, edits: &[CodeViewEdit]) {
        let edits: Vec<Edit> = edits.iter().map(to_edit).collect();
        self.with_text(|t| {
            for change in t.buffer.apply(&edits) {
                t.highlighter.edited(change.first, change.removed, change.added);
                t.marks.edited(change.first, change.removed, change.added);
            }
        });
        self.refresh();
    }

    /// The file's text replaced by `text` (what a formatter made of it): the one edit of the lines that differ,
    /// one undo step, the caret kept with its line. `false` when the text is the same.
    pub fn replace_text(&mut self, text: &str) -> bool {
        let new = format::lines_of(text);
        let Some(old) = self.with_text(|t| (0..t.buffer.line_count()).map(|i| t.buffer.line(i)).collect::<Vec<String>>()) else {
            return false;
        };
        let Some(change) = format::line_change(&old, &new) else {
            return false;
        };
        let (anchor, head) = self.selection();
        self.apply_own(std::slice::from_ref(&change.edit(&old)));
        self.put_selection(change.map(anchor, &new), change.map(head, &new));
        true
    }

    /// `edits` (the app's own: replace all) applied as one undo step.
    pub fn apply_own(&mut self, edits: &[Edit]) {
        self.with_text(|t| {
            for change in t.buffer.apply(edits) {
                t.highlighter.edited(change.first, change.removed, change.added);
                t.marks.edited(change.first, change.removed, change.added);
            }
        });
        self.refresh();
    }

    /// A key of the phone's key row pressed in this file: its edits applied as one undo step, the
    /// selection and the view where the key put them. `false` when the key did nothing (an arrow
    /// at the end of the file).
    pub fn press_key(&mut self, action: KeyAction) -> bool {
        let cursor = self.view.primary();
        let (anchor, head) = (cursor.anchor, cursor.head);
        let anchor = Pos::new(anchor.line as usize, anchor.column as usize);
        let head = Pos::new(head.line as usize, head.column as usize);
        let count = self.line_count as usize;
        let outcome = self
            .with_text(|t| {
                let buffer = &t.buffer;
                keyrow::press(action, &|i| buffer.line(i), count, anchor, head, keyrow::TAB_WIDTH)
            })
            .flatten();
        let Some(outcome) = outcome else {
            return false;
        };
        if !outcome.edits.is_empty() {
            self.apply_own(&outcome.edits);
        }
        if outcome.anchor == outcome.head {
            self.view.set_cursor(position(outcome.head));
        } else {
            self.view.select(position(outcome.anchor), position(outcome.head));
        }
        self.view.reveal_line(position(outcome.head).line);
        true
    }

    /// The selection: where it starts (the anchor) and where the caret is.
    #[must_use]
    pub fn selection(&self) -> (Pos, Pos) {
        let cursor = self.view.primary();
        (
            Pos::new(cursor.anchor.line as usize, cursor.anchor.column as usize),
            Pos::new(cursor.head.line as usize, cursor.head.column as usize),
        )
    }

    /// The selected text; `None` when nothing is selected.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let (anchor, head) = self.selection();
        if anchor == head {
            return None;
        }
        let (start, end) = if anchor <= head { (anchor, head) } else { (head, anchor) };
        self.with_text(|t| {
            let text = t.buffer.slice(t.buffer.offset_of(start), t.buffer.offset_of(end));
            (!text.is_empty()).then_some(text)
        })
        .flatten()
    }

    /// The selection or the caret put where `anchor` and `head` say, and brought in sight.
    pub fn put_selection(&mut self, anchor: Pos, head: Pos) {
        if anchor == head {
            self.view.set_cursor(position(head));
        } else {
            self.view.select(position(anchor), position(head));
        }
        self.view.reveal_line(position(head).line);
    }

    /// The selection let go of (the caret stays where it is) and the mark with it.
    pub fn collapse_selection(&mut self) {
        let (_, head) = self.selection();
        self.mark = None;
        self.put_selection(head, head);
    }

    /// The mark set at the caret (the selection is dropped); the caret's place.
    pub fn set_mark(&mut self) -> Pos {
        let (_, head) = self.selection();
        self.mark = Some(head);
        self.put_selection(head, head);
        head
    }

    /// The caret and the mark swapped: the selection is what lay between them. `false` when no mark is set.
    pub fn exchange_mark(&mut self) -> bool {
        let Some(mark) = self.mark else {
            return false;
        };
        let (_, head) = self.selection();
        self.mark = Some(head);
        self.put_selection(head, mark);
        true
    }

    /// The selection cut: the edit applied as one undo step, the caret where it was; the text it took.
    /// `None` when nothing is selected.
    pub fn kill_region(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        let (anchor, head) = self.selection();
        let (start, end) = if anchor <= head { (anchor, head) } else { (head, anchor) };
        self.apply_own(&[Edit::new(start, end, "")]);
        self.mark = None;
        self.put_selection(start, start);
        Some(text)
    }

    /// A text command run in this file (the tab is `tab` columns, a paragraph is filled to `fill_column`):
    /// its edits applied as one undo step, the selection and the view where it put them. `None` when it did
    /// nothing.
    pub fn run_text(&mut self, command: TextCommand, tab: usize, fill_column: usize) -> Option<textops::Done> {
        let (mut anchor, head) = self.selection();
        // A click or typing since the mark was set left the mark behind: it is dropped.
        if self.mark.is_some_and(|m| anchor != m && anchor == head) {
            self.mark = None;
        }
        let extend = self.mark.is_some() && command.is_motion();
        if extend {
            anchor = self.mark.unwrap_or(anchor);
        }
        let count = self.line_count as usize;
        let comment = textops::comment_for(&self.name);
        let tabs = textops::tabs_for(&self.name);
        let fill_plain = textops::fill_plain_for(&self.name);
        let done = self
            .with_text(|t| {
                let buffer = &t.buffer;
                let ctx = textops::Ctx {
                    lines: &|i| buffer.line(i),
                    count,
                    tab,
                    tabs,
                    comment,
                    fill_column,
                    fill_plain,
                };
                textops::run(command, &ctx, anchor, head, extend)
            })
            .flatten()?;
        if !done.edits.is_empty() {
            self.apply_own(&done.edits);
        }
        if !command.is_motion() {
            self.mark = None;
        }
        self.put_selection(done.anchor, done.head);
        Some(done)
    }

    /// Every tab of the file turned into spaces (before a save), the caret where its text is now; whether
    /// anything changed. A file of a language that is indented with tabs is left as it is.
    pub fn untabify(&mut self, tab: usize) -> bool {
        if textops::tabs_for(&self.name) {
            return false;
        }
        let count = self.line_count as usize;
        let edits = self
            .with_text(|t| {
                let buffer = &t.buffer;
                textops::untabify(&|i| buffer.line(i), count, tab).0
            })
            .unwrap_or_default();
        if edits.is_empty() {
            return false;
        }
        let (anchor, head) = self.selection();
        let moved = |at: Pos| {
            let line = self.with_text(|t| t.buffer.line(at.line)).unwrap_or_default();
            let end = at.column.min(line.len());
            let end = (0..=end).rev().find(|i| line.is_char_boundary(*i)).unwrap_or(0);
            Pos::new(at.line, textops::untabify_line(&line[..end], tab).len())
        };
        let (anchor, head) = (moved(anchor), moved(head));
        self.apply_own(&edits);
        self.put_selection(anchor, head);
        true
    }

    /// Undo (`redo == false`) or redo; the caret goes where the text came
    /// back.
    pub fn undo_redo(&mut self, redo: bool) {
        let caret = self
            .with_text(|t| {
                let done = if redo { t.buffer.redo() } else { t.buffer.undo() }?;
                for change in &done.changes {
                    t.highlighter.edited(change.first, change.removed, change.added);
                    t.marks.edited(change.first, change.removed, change.added);
                }
                Some(done.caret)
            })
            .flatten();
        if let Some(at) = caret {
            self.view.set_cursor(position(at));
            self.view.reveal_line(position(at).line);
        }
        self.refresh();
    }

    /// The caret's line and visual column, 1-based ("Ln 4, Col 25").
    #[must_use]
    pub fn caret_label(&self, tab: usize) -> String {
        let head = self.view.primary().head;
        let column = self
            .with_text(|t| {
                let text = t.buffer.line(head.line as usize);
                let mut col = 0;
                for (i, ch) in text.char_indices() {
                    if i >= head.column as usize {
                        break;
                    }
                    col = if ch == '\t' { (col / tab + 1) * tab } else { col + 1 };
                }
                col
            })
            .unwrap_or(0);
        azul_appkit::l10n::t_args(
            "azcode-status-caret",
            &[
                ("line", azul_appkit::l10n::Arg::from(head.line + 1)),
                ("column", azul_appkit::l10n::Arg::from(column + 1)),
            ],
        )
    }

    /// The file's bytes as they go to the disk, and the revision of the text they are.
    #[must_use]
    pub fn file_bytes(&self) -> Option<(Vec<u8>, u64)> {
        self.with_text(|t| (t.buffer.to_file_text().into_bytes(), t.buffer.revision()))
    }
}

/// A buffer position as a CodeView one.
#[must_use]
pub fn position(at: Pos) -> CodeViewPosition {
    CodeViewPosition {
        line: u32::try_from(at.line).unwrap_or(u32::MAX),
        column: u32::try_from(at.column).unwrap_or(u32::MAX),
    }
}

/// A CodeView edit as a buffer edit.
#[must_use]
pub fn to_edit(e: &CodeViewEdit) -> Edit {
    Edit {
        start: Pos::new(e.start.line as usize, e.start.column as usize),
        end: Pos::new(e.end.line as usize, e.end.column as usize),
        text: e.text.as_str().to_string(),
    }
}

/// The highlighter's kind as azul's.
#[must_use]
pub fn token_kind(kind: TokenKind) -> CodeTokenKind {
    match kind {
        TokenKind::Plain => CodeTokenKind::Plain,
        TokenKind::Keyword => CodeTokenKind::Keyword,
        TokenKind::Type => CodeTokenKind::Type,
        TokenKind::Function => CodeTokenKind::Function,
        TokenKind::StringLiteral => CodeTokenKind::StringLiteral,
        TokenKind::Number => CodeTokenKind::Number,
        TokenKind::Comment => CodeTokenKind::Comment,
        TokenKind::Constant => CodeTokenKind::Constant,
        TokenKind::Macro => CodeTokenKind::Macro,
        TokenKind::Attribute => CodeTokenKind::Attribute,
        TokenKind::Operator => CodeTokenKind::Operator,
        TokenKind::Punctuation => CodeTokenKind::Punctuation,
        TokenKind::Variable => CodeTokenKind::Variable,
        TokenKind::Tag => CodeTokenKind::Tag,
        TokenKind::Heading => CodeTokenKind::Heading,
        TokenKind::Link => CodeTokenKind::Link,
        TokenKind::Invalid => CodeTokenKind::Invalid,
    }
}

/// The CodeView's DATA callback: line `line` of a [`DocText`], its text
/// and its colours (none yet for a line too far down: the highlight timer
/// walks there on a Thread).
pub extern "C" fn doc_line(mut data: RefAny, line: u32) -> CodeViewLine {
    let Some(mut guard) = data.downcast_mut::<DocText>() else {
        return CodeViewLine {
            text: AzString::from(""),
            spans: Vec::<CodeViewSpan>::new().into(),
            mark: CodeViewMark::None,
        };
    };
    let t: &mut DocText = &mut guard;
    let index = line as usize;
    let text = t.buffer.line(index);
    let buffer = &t.buffer;
    let text_of = |i: usize| buffer.line(i);
    let spans = match t.highlighter.line_spans(index, &text_of) {
        Some(spans) => spans,
        None => {
            if !t.walking {
                t.walk_to = Some(index);
            }
            Vec::new()
        }
    };
    let spans: Vec<CodeViewSpan> = spans
        .iter()
        .map(|s| CodeViewSpan {
            start: s.start,
            end: s.end,
            kind: token_kind(s.kind),
        })
        .collect();
    CodeViewLine {
        text: AzString::from(text),
        spans: spans.into(),
        mark: mark_of(t.marks.at(line)),
    }
}

/// The gutter mark of a problem's severity.
#[must_use]
pub const fn mark_of(severity: Option<Severity>) -> CodeViewMark {
    match severity {
        None => CodeViewMark::None,
        Some(Severity::Error) => CodeViewMark::Error,
        Some(Severity::Warning) => CodeViewMark::Warning,
        Some(Severity::Info) => CodeViewMark::Info,
    }
}

/// The place on disk ([`doc_ident`]) a problem's file names: a path as it is, a workspace key under the workspace.
fn problem_ident(root: Option<&Root>, file: &str) -> String {
    match root {
        Some(root) if !std::path::Path::new(file).is_absolute() => doc_ident(root, file),
        _ => file.to_string(),
    }
}

/// Which panel the side bar shows (the activity bar's icons: Explorer, Search, Source Control, Run).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    Explorer,
    Search,
    Git,
    Run,
}

/// What the source control view knows: what `git status` said last, and whether it is being asked.
#[derive(Debug, Clone, Default)]
pub struct GitState {
    /// The answer, once there is one.
    pub status: Option<git::Status>,
    /// `git status` runs on a Thread.
    pub loading: bool,
    /// The repository the view is about when the workspace's folder holds several: its folder, relative to the
    /// workspace's ("" when the view is about the workspace's own folder).
    pub scope: String,
}

/// The tasks of the workspace's root files (the Run view).
#[derive(Debug, Clone, Default)]
pub struct TaskState {
    pub tasks: Vec<Task>,
    /// The root files were read (an empty list after it is "no tasks", not "not known yet").
    pub loaded: bool,
}

/// The bottom panel's tabs (Terminal, Compile, Problems, Output).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelTab {
    #[default]
    Terminal,
    Compile,
    Problems,
    Output,
}

/// The find bar.
#[derive(Debug, Clone, Default)]
pub struct FindState {
    pub open: bool,
    pub replace_open: bool,
    pub query: String,
    pub replacement: String,
    pub how: TextMatch,
    pub found: Vec<Found>,
    pub current: Option<usize>,
}

/// A save in flight: the file ([`Doc::ident`]), and the revision of the text its
/// bytes are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSave {
    pub ident: String,
    pub revision: u64,
}

/// Where quick open's list of the workspace's files is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IndexState {
    /// Not asked for yet (or the workspace changed).
    #[default]
    None,
    /// The walk runs on a Thread.
    Running,
    /// [`AppState::index`] holds the files.
    Done,
}

/// What the palette over the window lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteKind {
    /// Quick open (Mod+P): the folder's files by name.
    Files,
    /// The command palette (Mod+Shift+P, or `>` typed into quick open):
    /// every command of the window.
    Commands,
    /// The open files, the one used last first (switch buffer).
    Buffers,
    /// A list of places ([`AppState::places`]): the outline of a file, the definitions or the usages of a name.
    Places,
    /// The symbols of the folder: the list follows what is typed ([`AppState::places`]).
    Symbols,
}

/// The palette over the window and what was typed into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub kind: PaletteKind,
    pub query: String,
}

/// A row of the search results: a file, or one of its matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultRow {
    /// File `file` of [`FolderSearch::results`].
    File(usize),
    /// Match `hit` of file `file`.
    Hit(usize, usize),
}

/// The side bar's search over the folder's files (VSCode's Search view; the
/// find bar, Mod+F, searches the file in front).
#[derive(Debug, Clone, Default)]
pub struct FolderSearch {
    pub query: String,
    pub how: TextMatch,
    /// The files with matches, in the order the walk found them.
    pub results: Vec<FileHits>,
    /// The files read by the last search.
    pub searched: usize,
    /// The last search saw every file and stopped at no cap.
    pub complete: bool,
    /// A search runs on a Thread.
    pub running: bool,
    /// The search the app asked for last (an older reply is dropped).
    pub generation: u64,
    /// Raised to stop the search that runs.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Files whose matches are folded away in the list.
    pub folded: BTreeSet<String>,
    /// The match the keys of the list of places are at (`next-error` through a search).
    pub cursor: Option<usize>,
}

impl FolderSearch {
    /// The matches as a list of places the keys step through: the file (a workspace key), the line and the
    /// column of each, the first [`crate::compile::MAX_ITEMS`] of them.
    #[must_use]
    pub fn places(&self) -> crate::compile::Results {
        let items = self.results.iter().flat_map(|file| {
            file.hits.iter().map(|hit| crate::compile::Item {
                file: file.key.clone(),
                line: hit.line,
                column: hit.start,
                level: crate::compile::Level::Info,
                text: hit.preview.clone(),
            })
        });
        crate::compile::Results::from_items(items, self.cursor)
    }

    /// Every match of every file.
    #[must_use]
    pub fn hit_count(&self) -> usize {
        self.results.iter().map(|f| f.hits.len()).sum()
    }

    /// The list's rows: each file, then its matches (unless it is folded).
    #[must_use]
    pub fn rows(&self) -> Vec<ResultRow> {
        let mut rows = Vec::with_capacity(self.results.len() + self.hit_count());
        for (f, file) in self.results.iter().enumerate() {
            rows.push(ResultRow::File(f));
            if !self.folded.contains(&file.key) {
                rows.extend((0..file.hits.len()).map(|h| ResultRow::Hit(f, h)));
            }
        }
        rows
    }

    /// "12 results in 3 files" (VSCode's line over the list).
    #[must_use]
    pub fn summary(&self) -> String {
        let hits = self.hit_count();
        let files = self.results.len();
        if self.query.is_empty() {
            return String::new();
        }
        if self.running && hits == 0 {
            return azul_appkit::l10n::t("azcode-searching");
        }
        if hits == 0 {
            return azul_appkit::l10n::t("azcode-no-results-found");
        }
        azul_appkit::l10n::t_args(
            if self.complete { "azcode-search-summary" } else { "azcode-search-summary-first" },
            &[
                ("hits", azul_appkit::l10n::Arg::from(hits)),
                ("files", azul_appkit::l10n::Arg::from(files)),
            ],
        )
    }
}

/// The settings value that keeps the keys: `standard` or `emacs`.
pub const KEYMAP_KEY: &str = "keymap";
/// The settings value that says what `Meta` is on a Mac: `command` or `option`.
pub const META_KEY: &str = "meta_key";
/// The settings value that clears the files of tabs before they are saved: `true` or `false`.
pub const UNTABIFY_KEY: &str = "untabify_on_save";
/// The settings value that formats a file with the formatter of its language before it is saved: `true` or
/// `false` (off unless the user turns it on).
pub const FORMAT_ON_SAVE_KEY: &str = "format_on_save";

/// The settings value that turns the editing aids (brackets and quotes closed, a closing bracket pulled back, the bracket
/// at the caret marked with its partner) off: `false`; they are on otherwise.
pub const EDIT_AIDS_KEY: &str = "edit_aids";
/// The settings value that says the column a paragraph is filled to.
pub const FILL_COLUMN_KEY: &str = "fill_column";
/// The least and the most columns a paragraph is filled to (a number outside is cut to it).
pub const FILL_COLUMN_MIN: usize = 20;
pub const FILL_COLUMN_MAX: usize = 400;

/// A formatter running for a file.
#[derive(Debug, Clone)]
pub struct FormatJob {
    pub generation: u64,
    /// The file (its `ident`) and its name for the words.
    pub ident: String,
    pub name: String,
    /// The revision of the file's text that was handed over: a file that changed since is not given the answer.
    pub revision: u64,
    /// The file is written when the formatter is done (format on save).
    pub then_save: bool,
}

/// The formatters at work.
#[derive(Debug, Default)]
pub struct FormatState {
    pub next: u64,
    pub jobs: Vec<FormatJob>,
    /// Files a format-then-save has just formatted: the save that follows does not format them again.
    pub done: Vec<String>,
}

/// What the last kill put on the clipboard (a kill after a kill adds to it).
#[derive(Debug, Default)]
pub struct Kill {
    /// The text of the run of kills so far.
    pub text: String,
    /// The last key was a kill.
    pub chain: bool,
    /// The key now is the next after a kill: its own kill adds to `text`.
    pub was_chained: bool,
}

/// A session being opened again: where each file's caret goes once it is read, and the tab to bring to the
/// front.
#[derive(Debug, Default)]
pub struct Restore {
    /// The caret of each file not yet open, by its [`Doc::ident`].
    pub positions: std::collections::HashMap<String, Pos>,
    /// The tab to bring to the front: a file's ident.
    pub active: Option<String>,
    /// The second pane to make once the files are open: the ident of its file, whether it is the right pane, and its caret.
    pub other: Option<(String, bool, Pos)>,
    /// The session of the last run, until the window exists and opens it.
    pub wanted: Option<Session>,
}

/// How the session is kept: what is in the settings, what the window shows now, and for how long it has stayed
/// that way (a write waits for the user to stop moving).
#[derive(Debug, Default)]
pub struct SessionKeeping {
    /// Whether the session is kept at all (a phone, the sample and a named folder or file do not keep it).
    pub on: bool,
    /// What the settings hold.
    pub saved: String,
    /// What the window showed at the last tick.
    pub seen: String,
    /// The ticks it has shown that.
    pub stable: u32,
}

/// Everything the window shows.
pub struct AppState {
    pub kit: RefAny,
    pub data_root: PathBuf,
    /// `--sample`: open the sample workspace (written on first use).
    pub sample: bool,
    /// A folder named on the command line, opened when the window exists.
    pub workspace_to_open: Option<Root>,
    /// A file named on the command line, opened when the window exists.
    pub file_to_open: Option<PathBuf>,
    /// The file of the workspace to open once its root is listed and no file is open (a phone's first look is
    /// code, not the welcome page): the sample's `src/main.rs`.
    pub open_first: Option<String>,
    /// The grammars the highlighters of every open file share: loaded when the first file is opened (a phone's
    /// start has no use for them before), kept for the app's life. See [`AppState::grammar`].
    grammar: Option<Arc<Grammar>>,
    pub workspace: Option<Workspace>,
    /// The git branch of the workspace's folder (the status bar's).
    pub branch: Option<String>,
    pub tabs: Tabs<Doc>,
    pub side: Side,
    pub find: FindState,
    /// The side bar's search over the folder.
    pub search: FolderSearch,
    /// A match to select in a file once it has opened ([`Doc::ident`]).
    pub reveal: Option<(String, Found)>,
    /// The go-to-line bar is open, with what was typed.
    pub goto: Option<String>,
    pub notice: String,
    pub asking_close: bool,
    pub close_after_save: bool,
    pub saving: Vec<PendingSave>,
    /// The sample's files are being written.
    pub writing_sample: bool,
    /// The size of the window's ROOT (the window less the bars and the cutout the engine keeps it out of): what every size
    /// of the layout is taken from, the CodeView's viewport hint among them.
    pub window: (f32, f32),
    /// The window is a phone's (narrow or short: [`crate::phone::is_compact`]), as the layout decided it through the engine's
    /// recorded size queries; the one answer every part of the window is built by.
    pub compact: bool,
    /// The factor the code and the terminal follow the system's text size by ([`crate::phone::editor_scale`]); the layout reads it, and
    /// builds the window again when the user's settings change.
    pub editor_scale: f32,
    /// The side bar shows (Mod+B; a click on the active activity icon hides
    /// it).
    pub side_visible: bool,
    /// The side bar's share of the width beside the editor (its splitter).
    pub side_ratio: f32,
    /// The folders opened last, newest first (kept in the settings).
    pub recent: Vec<String>,
    /// The files of the workspace used lately (their keys), the latest first: quick open lists them first.
    pub recent_files: Vec<String>,
    /// Quick open (Mod+P) or the command palette (Mod+Shift+P) is showing.
    pub palette: Option<Palette>,
    /// Mod+K was pressed: the second key of a chord is awaited (Mod+K
    /// Mod+O opens a folder).
    pub chord: bool,
    /// The keys of the keymap in force (the preset the settings name, the user's `keymap.json` over it).
    pub keymap: Keymap,
    /// What `Meta` is on a Mac, as the settings say.
    pub meta_key: MetaKey,
    /// The user's bindings (`keymap.json`): chord and command id.
    pub user_keys: Vec<(String, String)>,
    /// The strokes of a chord pressed so far (`Ctrl+C` of `Ctrl+C Ctrl+B`).
    pub pending: Vec<String>,
    /// The kills' run.
    pub kill: Kill,
    /// A session being opened again.
    pub restore: Restore,
    /// The compile loop: the run in the panel, the places it found.
    pub compile: crate::compile::State,
    /// The formatters at work.
    pub format: FormatState,
    /// The keys that step through places (F9 to F11) go through the last search, not the last run.
    pub walk_search: bool,
    /// The code index of the workspace's folder: its open, and the index once it is ready.
    pub code: crate::codeidx::CodeIndex,
    /// The rows of the palette that lists places (the outline, the definitions, the usages, the symbols).
    pub places: Vec<crate::nav::PlaceRow>,
    /// The key of the words in the field of that palette.
    pub places_hint: &'static str,
    /// The places the jumps started from (navigate back).
    pub back: crate::nav::Back,
    /// The command run last (Repeat Last Command runs it again).
    pub last_action: Option<crate::actions::Action>,
    /// The second editor pane, the one that does not have the focus (the file in front is in the other).
    pub panes: Option<crate::panes::Panes<CodeViewView>>,
    /// The Repository page: the forge's views of the folder's repository.
    pub repo: crate::repo::RepoState,
    /// How long the start, a folder, a file, a search and a key took (the audit's lines on stdout).
    pub timing: crate::timing::Timing,
    /// The completion under way: the file it is in and the words to cycle through.
    pub complete: Option<(String, crate::complete::Cycle)>,
    /// The popup at the caret: the list of completions or the card of a hover.
    pub popup: crate::popup::State,
    /// The session kept in the settings.
    pub keeping: SessionKeeping,
    /// The workspace's files (keys) for quick open.
    pub index: Vec<String>,
    pub index_state: IndexState,
    /// The bottom panel under the editor: the terminal and its shells.
    pub panel: Panel,
    /// The panel's tab in front.
    pub panel_tab: PanelTab,
    /// `--shell`: what the terminal panel runs (`None`: the user's shell).
    pub shell: Option<(String, Vec<String>)>,
    /// The source control view's changes.
    pub git: GitState,
    /// The Run view's tasks.
    pub tasks: TaskState,
    /// What AzCode says about its own work: the Problems and the Output.
    pub diag: Diagnostics,
    /// The phone's window: the drawer, the sheet, the key row.
    pub phone: crate::phone::PhoneState,
    /// What the system keeps of the root: the keyboard, less the bar under the root (`Insets::inside_root`; set by the layout,
    /// zero on a desktop and while no keyboard is up).
    pub insets: azul_appkit::insets::Insets,
    next_id: u64,
}

impl AppState {
    #[must_use]
    pub fn new(kit: RefAny, data_root: PathBuf, sample: bool) -> AppState {
        AppState {
            kit,
            data_root,
            sample,
            workspace_to_open: None,
            file_to_open: None,
            open_first: None,
            grammar: None,
            workspace: None,
            branch: None,
            tabs: Tabs::default(),
            side: Side::Explorer,
            find: FindState::default(),
            search: FolderSearch::default(),
            reveal: None,
            goto: None,
            notice: String::new(),
            asking_close: false,
            close_after_save: false,
            saving: Vec::new(),
            writing_sample: false,
            window: (crate::phone::DESKTOP_WIDTH, crate::phone::DESKTOP_HEIGHT),
            compact: false,
            editor_scale: 1.0,
            side_visible: true,
            side_ratio: 0.22,
            recent: Vec::new(),
            recent_files: Vec::new(),
            palette: None,
            chord: false,
            keymap: Keymap::new(Preset::Standard, cfg!(target_os = "macos"), MetaKey::default(), &[]),
            meta_key: MetaKey::default(),
            user_keys: Vec::new(),
            pending: Vec::new(),
            kill: Kill::default(),
            format: FormatState::default(),
            restore: Restore::default(),
            compile: crate::compile::State::default(),
            walk_search: false,
            code: crate::codeidx::CodeIndex::default(),
            places: Vec::new(),
            places_hint: "azcode-nav-outline",
            back: crate::nav::Back::default(),
            last_action: None,
            panes: None,
            repo: crate::repo::RepoState::default(),
            timing: crate::timing::Timing::new(),
            complete: None,
            popup: crate::popup::State::default(),
            keeping: SessionKeeping::default(),
            index: Vec::new(),
            index_state: IndexState::None,
            panel: Panel::default(),
            panel_tab: PanelTab::default(),
            shell: None,
            git: GitState::default(),
            tasks: TaskState::default(),
            diag: Diagnostics::default(),
            phone: crate::phone::PhoneState::default(),
            insets: azul_appkit::insets::Insets::default(),
            next_id: 1,
        }
    }

    /// The value of the app's setting `key`, `None` when the settings do not name it.
    #[must_use]
    pub fn setting(&self, key: &str) -> Option<String> {
        let mut kit = self.kit.clone();
        let k = kit.downcast_ref::<azul_appkit::ui::Kit>()?;
        let value = k.settings.get(key).map(str::to_string);
        value
    }

    /// The keys of the settings: which preset, and what `Meta` is on a Mac.
    #[must_use]
    pub fn keymap_choice(&self) -> (Preset, MetaKey) {
        (
            self.setting(KEYMAP_KEY).map(|v| Preset::from_id(&v)).unwrap_or_default(),
            self.setting(META_KEY).map(|v| MetaKey::from_id(&v)).unwrap_or_default(),
        )
    }

    /// The keymap made again when the settings name another preset or another `Meta`; whether it was.
    pub fn sync_keymap(&mut self) -> bool {
        let (preset, meta) = self.keymap_choice();
        if preset == self.keymap.preset() && meta == self.meta_key {
            return false;
        }
        self.meta_key = meta;
        self.remake_keymap(preset);
        true
    }

    /// The keymap of `preset` made again, the user's bindings over it.
    pub fn remake_keymap(&mut self, preset: Preset) {
        self.keymap = Keymap::new(preset, cfg!(target_os = "macos"), self.meta_key, &self.user_keys);
        self.pending.clear();
    }

    /// Whether the files are cleared of tabs before they are saved: the setting, else on in the Emacs keys
    /// (the owner's habit) and off in the standard ones.
    #[must_use]
    pub fn untabify_on_save(&self) -> bool {
        match self.setting(UNTABIFY_KEY).as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => self.keymap.preset() == Preset::Emacs,
        }
    }

    /// Whether a file is formatted before it is saved (the setting; off by default).
    #[must_use]
    pub fn format_on_save(&self) -> bool {
        self.setting(FORMAT_ON_SAVE_KEY).as_deref() == Some("true")
    }

    /// Whether the editor closes brackets and quotes, splits a pair on Enter and marks the bracket pair at the caret (the setting; on
    /// by default).
    #[must_use]
    pub fn edit_aids(&self) -> bool {
        self.setting(EDIT_AIDS_KEY).as_deref() != Some("false")
    }

    /// The column a paragraph is filled to: the setting, between [`FILL_COLUMN_MIN`] and [`FILL_COLUMN_MAX`].
    #[must_use]
    pub fn fill_column(&self) -> usize {
        self.setting(FILL_COLUMN_KEY)
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map_or(textops::FILL_COLUMN, |n| n.clamp(FILL_COLUMN_MIN, FILL_COLUMN_MAX))
    }

    /// What is open now, as the session keeps it: the folder, the files of the user's (not the sample's, which
    /// is written by the app itself) in the tabs' order with their carets, the tab in front.
    #[must_use]
    pub fn session(&self) -> Session {
        let folder = self.workspace.as_ref().filter(|w| !w.root.data_tree).map(|w| w.root.folder().display().to_string());
        let mut files = Vec::new();
        let mut active = 0;
        for (index, doc) in self.tabs.docs.iter().enumerate() {
            if doc.root.data_tree || files.len() >= session::MAX_FILES {
                continue;
            }
            if index == self.tabs.active {
                active = files.len();
            }
            let head = doc.view.primary().head;
            files.push(session::Entry {
                path: doc.root.folder().join(&doc.key).display().to_string(),
                line: head.line as usize,
                column: head.column as usize,
            });
        }
        let other = self.other_pane().filter(|(_, d)| !d.root.data_tree).map(|(panes, doc)| {
            let head = panes.view.primary().head;
            let entry = session::Entry {
                path: doc.root.folder().join(&doc.key).display().to_string(),
                line: head.line as usize,
                column: head.column as usize,
            };
            (entry, panes.other_right)
        });
        Session { folder, files, active, recent: self.recent_files.iter().take(session::MAX_RECENT).cloned().collect(), other }
    }

    /// A fresh document id.
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The grammars the highlighters share: loaded on the first call, the same ones afterwards (the app's own
    /// state, not a process-wide cache).
    pub fn grammar(&mut self) -> Arc<Grammar> {
        Arc::clone(self.grammar.get_or_insert_with(Grammar::load))
    }

    /// Something could not be done: the notice says so, and the Problems list has it (with the file it
    /// is about, when there is one).
    pub fn fail(&mut self, message: String, file: Option<&str>) {
        self.diag.error(&message, file);
        self.notice = message;
    }

    /// The gutter marks of every open file read again from the problems list (after a run, after the list was cleared,
    /// after a file was opened).
    pub fn refresh_marks(&mut self) {
        let root = self.workspace.as_ref().map(|w| w.root.clone());
        let places: Vec<(Option<String>, &crate::diagnostics::Problem)> = self
            .diag
            .problems()
            .iter()
            .map(|p| (p.file.as_deref().map(|file| problem_ident(root.as_ref(), file)), p))
            .collect();
        for doc in &self.tabs.docs {
            let found = marks::marks_of(places.iter().filter(|(ident, _)| ident.as_deref() == Some(doc.ident.as_str())).map(|(_, p)| *p), |_| true);
            doc.with_text(|t| t.marks.set(found));
        }
    }

    /// The window's title: the file in front, the workspace, the app.
    #[must_use]
    pub fn title(&self) -> String {
        let workspace = self.workspace.as_ref().map(|w| w.root.name.clone());
        match (self.tabs.active(), workspace) {
            (Some(doc), Some(w)) => format!("{} - {w} - AzCode", doc.name),
            (Some(doc), None) => format!("{} - AzCode", doc.name),
            (None, Some(w)) => format!("{w} - AzCode"),
            (None, None) => "AzCode".to_string(),
        }
    }

    /// The files quick open lists for what was typed (indices into
    /// [`Self::index`], best first).
    #[must_use]
    pub fn quick_files(&self) -> Vec<usize> {
        let query = self
            .palette
            .as_ref()
            .filter(|p| p.kind == PaletteKind::Files)
            .map_or("", |p| p.query.as_str());
        quick_matches_recent(&self.index, query, QUICK_MAX, &self.recent_files)
    }

    /// The file in front noted as the one used last (the workspace's own files only).
    pub fn note_front_file(&mut self) {
        let Some(root) = self.workspace.as_ref().map(|w| w.root.clone()) else {
            return;
        };
        let Some(key) = self.tabs.active().filter(|d| d.root == root).map(|d| d.key.clone()) else {
            return;
        };
        touch_recent(&mut self.recent_files, &key);
    }

    /// The pane that does not have the focus, with the file it shows; `None` when there is one pane (or the file of
    /// the other pane is closed).
    #[must_use]
    pub fn other_pane(&self) -> Option<(&crate::panes::Panes<CodeViewView>, &Doc)> {
        let panes = self.panes.as_ref()?;
        let doc = self.tabs.docs.iter().find(|d| d.ident == panes.ident)?;
        Some((panes, doc))
    }

    /// The focus moves to the other pane: its file comes to the front with the carets and scroll it had there, and the
    /// file that was in front takes its place in the other pane. `false` when there is no other pane (a pane whose
    /// file has been closed is dropped).
    pub fn swap_panes(&mut self) -> bool {
        let Some(front) = self.tabs.active() else {
            return false;
        };
        let (ident, view) = (front.ident.clone(), front.view.clone());
        let Some(panes) = self.panes.as_mut() else {
            return false;
        };
        let (next_ident, next_view) = panes.swap(&ident, &view);
        let Some(index) = self.tabs.find(&next_ident) else {
            self.panes = None;
            return false;
        };
        self.tabs.active = index;
        if let Some(doc) = self.tabs.docs.get_mut(index) {
            doc.view = next_view;
        }
        self.note_front_file();
        true
    }

    /// The second pane dropped when its file is no longer open.
    pub fn prune_panes(&mut self) {
        if self.panes.as_ref().is_some_and(|p| self.tabs.find(&p.ident).is_none()) {
            self.panes = None;
        }
    }

    /// The open files as the buffer list shows them: indices into the tabs, the file used last first, the
    /// ones not used since the start in the order of their tabs.
    #[must_use]
    pub fn buffers(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.tabs.docs.len()).collect();
        let rank = |i: &usize| self.recent_files.iter().position(|k| *k == self.tabs.docs[*i].key).unwrap_or(usize::MAX);
        order.sort_by_key(rank);
        order
    }

    /// The folder on disk the workspace is (the sample's folder in the data
    /// tree): where a new terminal starts.
    #[must_use]
    pub fn workspace_folder(&self) -> Option<PathBuf> {
        Some(self.workspace.as_ref()?.root.folder())
    }

    /// Some open file has unsaved changes.
    #[must_use]
    pub fn any_dirty(&self) -> bool {
        self.tabs.docs.iter().any(|d| d.dirty)
    }

    /// A save is in flight.
    #[must_use]
    pub fn is_saving(&self) -> bool {
        !self.saving.is_empty() || self.format.jobs.iter().any(|j| j.then_save)
    }

    /// The find bar's matches computed again for the file in front, the
    /// current one the first at or after the caret.
    pub fn refresh_find(&mut self) {
        let (query, how) = (self.find.query.clone(), self.find.how);
        let Some(doc) = self.tabs.active() else {
            self.find.found.clear();
            self.find.current = None;
            return;
        };
        let head = doc.view.primary().head;
        let found = doc
            .with_text(|t| search::find_all(&t.buffer, &query, how))
            .unwrap_or_default();
        self.find.current = search::next_after(&found, Pos::new(head.line as usize, head.column as usize));
        self.find.found = found;
    }

    /// Selects match `index` in the file in front and brings it in sight.
    pub fn select_match(&mut self, index: usize) {
        let Some(found) = self.find.found.get(index).copied() else {
            return;
        };
        self.find.current = Some(index);
        if let Some(doc) = self.tabs.active_mut() {
            doc.select(found);
        }
    }

    /// The next (`forward`) or previous match from the caret, selected.
    pub fn step_match(&mut self, forward: bool) {
        let Some(doc) = self.tabs.active() else {
            return;
        };
        let cursor = doc.view.primary();
        let at = if forward { cursor.end() } else { cursor.start() };
        let at = Pos::new(at.line as usize, at.column as usize);
        let next = if forward {
            search::next_after(&self.find.found, at)
        } else {
            search::previous_before(&self.find.found, at)
        };
        if let Some(i) = next {
            self.select_match(i);
        }
    }

    /// The current match replaced (then the next one selected).
    pub fn replace_current(&mut self) -> bool {
        let Some(found) = self.find.current.and_then(|i| self.find.found.get(i).copied()) else {
            return false;
        };
        let replacement = self.find.replacement.clone();
        if let Some(doc) = self.tabs.active_mut() {
            doc.apply_own(&[Edit::new(found.start_pos(), found.end_pos(), &replacement)]);
            let after = Pos::new(found.line, found.start + replacement.len());
            doc.view.set_cursor(position(after));
        }
        self.refresh_find();
        if let Some(i) = self.find.current {
            self.select_match(i);
        }
        true
    }

    /// Every match replaced, one undo step; how many.
    pub fn replace_all(&mut self) -> usize {
        let (query, replacement, how) = (self.find.query.clone(), self.find.replacement.clone(), self.find.how);
        let Some(doc) = self.tabs.active_mut() else {
            return 0;
        };
        let edits = doc
            .with_text(|t| search::replace_all(&t.buffer, &query, &replacement, how))
            .unwrap_or_default();
        let n = edits.len();
        if n > 0 {
            doc.apply_own(&edits);
        }
        self.refresh_find();
        n
    }

    /// The go-to-line bar's text applied: the caret on that line.
    pub fn go_to(&mut self, input: &str) -> bool {
        let Some(doc) = self.tabs.active_mut() else {
            return false;
        };
        let Some(at) = search::go_to_line(input, doc.line_count as usize) else {
            return false;
        };
        let at = doc
            .with_text(|t| {
                let len = t.buffer.line(at.line).len();
                Pos::new(at.line, at.column.min(len))
            })
            .unwrap_or(at);
        doc.view.set_cursor(position(at));
        doc.view.reveal_line(position(at).line);
        true
    }
}

#[cfg(test)]
#[path = "app_test.rs"]
mod tests;

#[cfg(test)]
#[path = "app_text_test.rs"]
mod text_tests;
