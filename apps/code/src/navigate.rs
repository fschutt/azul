//! What the code index lets the user do: go to a definition, back, to a symbol of the file or of the folder,
//! find the usages of a name, see its signature, complete a word, jump to the start or end of the item the
//! caret is in, and test the function at the caret or the package of the file. The index answers; this puts the answers in the window
//! (a place opened, a list in the palette, a word in the text) and says in words what it could not do.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::{
    l10n::{t_args, Arg},
    ui as kit,
};
use azul_codeindex::{
    command::{command_for, CommandKind, ProjectKind, Scope},
    index::{Index, Options},
    project::ProjectInfo,
    query::{Completion, Hover},
};

use crate::{
    app::{AppState, Palette, PaletteKind},
    buffer::{Edit, Pos},
    codeidx::{self, Chunk},
    commands::{self, run_tool_args},
    compile::Tool,
    complete::{self, Cycle, Source},
    ids,
    nav::{self, BackPlace, NavCommand, PlaceRow},
    popup::{self, Popup},
    popup_ops,
};

/// The most rows a list of definitions, usages or symbols has.
const LIST_MAX: usize = 200;
/// The most symbols the palette of the folder's symbols shows.
const SYMBOLS_MAX: usize = 60;
/// The most characters of a signature (and its first line of documentation) said in the status bar.
const HOVER_CHARS: usize = 240;
/// The most names the index is asked for when a word is completed.
const COMPLETE_FROM_INDEX: usize = 60;
/// The folder of the index's caches, in the app's data folder.
const CACHE_FOLDER: &str = "codeindex";

/// The caret of the file in front and its text: what a query of the index is given.
struct Caret {
    path: PathBuf,
    line: u32,
    column: u32,
    text: String,
}

fn number(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn index_of(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn caret_of(st: &AppState) -> Option<Caret> {
    let doc = st.tabs.active()?;
    let path = doc.root.folder().join(&doc.key);
    let (_, head) = doc.selection();
    let text = doc.with_text(|t| t.buffer.text())?;
    Some(Caret { path, line: number(head.line), column: number(head.column), text })
}

/// The file `path` as a list shows it: its place in the workspace, or its name.
fn shown(st: &AppState, path: &Path) -> String {
    let inside = st.workspace.as_ref().and_then(|w| path.strip_prefix(w.root.folder()).ok());
    inside.map_or_else(|| path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()), |p| p.display().to_string())
}

/// The index to ask, or a word in the status bar for why there is none.
fn index_for(st: &mut AppState) -> Option<Arc<RwLock<Index>>> {
    if let Some(index) = st.code.ready() {
        return Some(index);
    }
    st.notice = if st.code.busy() {
        t_args("azcode-index-busy-notice", &[])
    } else if codeidx::AVAILABLE {
        t_args("azcode-index-none", &[])
    } else {
        t_args("azcode-index-phone", &[])
    };
    None
}

/// The folder where the index keeps its caches.
fn cache_dir(st: &AppState) -> Option<PathBuf> {
    let mut kit_ref = st.kit.clone();
    let k = kit_ref.downcast_ref::<kit::Kit>()?;
    Some(azul_appkit::data::local_path(&k.data_root, &k.key(CACHE_FOLDER)))
}

/// The index of the workspace's folder opened on a thread: its progress shows in the status bar, and the index
/// is kept when it is done. Nothing happens on a phone, or for a folder that is not there yet (the sample before
/// its files are written: it is opened again when they are).
pub fn open_index(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    st.code.clear();
    if !codeidx::AVAILABLE {
        return;
    }
    let Some(root) = st.workspace.as_ref().map(|w| w.root.folder()).filter(|f| f.is_dir()) else {
        return;
    };
    let Some(cache) = cache_dir(st) else {
        return;
    };
    let _made = std::fs::create_dir_all(&cache);
    let options = Options { cache_dir: cache, ..Options::default() };
    let generation = st.code.begin();
    codeidx::spawn_open(info, vec![root], options, generation, app.clone(), on_index_chunk);
}

/// The index's open said where it is, or ended.
pub extern "C" fn on_index_chunk(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some((generation, chunk)) = codeidx::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match chunk {
        Chunk::Progress(p) => st.code.take_progress(generation, p),
        Chunk::Ready(index) => {
            let stats = index.stats();
            let notes = index.notes().len();
            if st.code.take_index(generation, *index) {
                println!("AZCODE_INDEX_READY {} {} {:.0}", stats.files, stats.items, stats.open_ms);
                st.diag.say(&t_args(
                    "azcode-index-ready",
                    &[("files", Arg::from(stats.files)), ("items", Arg::from(stats.items)), ("ms", Arg::from(format!("{:.0}", stats.open_ms)))],
                ));
                if notes > 0 {
                    st.diag.say(&t_args("azcode-index-notes", &[("count", Arg::from(notes))]));
                }
            }
        }
    }
    Update::RefreshDom
}

/// A file written is read again by the index (the one in the drive, not the buffer).
pub fn file_saved(st: &AppState, path: &Path) {
    if let Some(index) = st.code.ready() {
        if let Ok(mut guard) = index.write() {
            guard.update_file(path, None);
        }
    }
}

/// How often the timer of the buffer's text looks whether the edits have been quiet (ms).
const OVERLAY_LOOK_MS: u64 = 150;

/// The text of the file in front changed: when the edits have been quiet a moment, the index reads the buffer, so a
/// name just typed is found by the next go to definition, usage or symbol.
pub fn text_edited(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if st.code.ready().is_none() {
        return;
    }
    let Some(doc) = st.tabs.active() else {
        return;
    };
    let path = doc.root.folder().join(&doc.key);
    if st.code.overlay.touched(path, std::time::Instant::now()) {
        let timer = Timer::create(app.clone(), on_overlay_tick, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(OVERLAY_LOOK_MS)));
        info.add_timer(TimerId::unique(), timer);
    }
}

extern "C" fn on_overlay_tick(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    match st.code.overlay.due(std::time::Instant::now()) {
        codeidx::Due::Wait => TimerCallbackReturn::continue_unchanged(),
        codeidx::Due::Now(path) => {
            give_buffer(&st, &path);
            TimerCallbackReturn::terminate_unchanged()
        }
        codeidx::Due::Done => TimerCallbackReturn::terminate_unchanged(),
    }
}

/// The buffer of the open file `path` read by the index (a file with no changes is the disk's: nothing to give).
fn give_buffer(st: &AppState, path: &Path) {
    let Some(index) = st.code.ready() else {
        return;
    };
    let text = st
        .tabs
        .docs
        .iter()
        .find(|d| d.dirty && d.root.folder().join(&d.key) == path)
        .and_then(|d| d.with_text(|t| t.buffer.text()));
    let Some(text) = text else {
        return;
    };
    let Ok(mut guard) = index.write() else {
        return;
    };
    guard.update_file(path, Some(&text));
}

/// Runs navigation command `command` (from the menu, the palette or a key).
pub fn run(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, command: NavCommand) {
    match command {
        NavCommand::GoToDefinition => go_to_definition(st, info, app),
        NavCommand::NavigateBack => navigate_back(st, info, app),
        NavCommand::GoToSymbolInFile => go_to_symbol_in_file(st, info),
        NavCommand::GoToSymbol => go_to_symbol(st, info),
        NavCommand::FindUsages => find_usages(st, info),
        NavCommand::ShowHover => show_hover_card(st, info),
        NavCommand::CompleteWord => complete_word(st),
        NavCommand::Complete => complete_list(st, info),
        NavCommand::ItemStart => item_edge(st, true),
        NavCommand::ItemEnd => item_edge(st, false),
        NavCommand::TestAtCaret => test_at_caret(st, info, app),
        NavCommand::TestPackage => test_package(st, info, app),
    }
}

// ---- lists in the palette ----

/// A list of places shown in the palette: `hint` is the key of the words in its field.
fn show_places(st: &mut AppState, info: &mut CallbackInfo, rows: Vec<PlaceRow>, hint: &'static str, kind: PaletteKind) {
    st.places = rows;
    st.places_hint = hint;
    st.palette = Some(Palette { kind, query: String::new() });
    commands::focus_soon(info, ids::QUICK_OPEN.as_str());
}

/// The row `index` of the list in the palette opened (what a pick in it does).
pub fn jump_to_row(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) {
    let Some(row) = st.places.get(index).cloned() else {
        return;
    };
    jump(st, info, app, &row.path, row.line, row.column);
}

/// A place opened by a jump of the user's: the place the caret is at is noted first, so that navigate back
/// returns to it.
pub fn jump(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, path: &Path, line: usize, column: usize) {
    note_back(st);
    commands::open_place(st, info, app, path, line, column);
}

// ---- go to definition and back ----

/// Go to definition (F12): the place of the name at the caret. One place is opened; several are listed.
pub fn go_to_definition(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(caret) = caret_of(st) else {
        return;
    };
    let Some(index) = index_for(st) else {
        return;
    };
    let found = match index.read() {
        Ok(ix) => ix.goto_definition(&caret.path, caret.line, caret.column, &caret.text),
        Err(_) => Vec::new(),
    };
    match found.as_slice() {
        [] => st.notice = t_args("azcode-nav-no-definition", &[]),
        [one] => jump(st, info, app, &one.path, one.line as usize, one.column as usize),
        many => {
            let rows: Vec<PlaceRow> = many.iter().take(LIST_MAX).map(|l| nav::row_of_location(l, &shown(st, &l.path))).collect();
            show_places(st, info, rows, "azcode-nav-definitions", PaletteKind::Places);
        }
    }
}

/// Navigate back (`Alt+,`): the place the last jump started from.
pub fn navigate_back(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(place) = st.back.pop() else {
        st.notice = t_args("azcode-nav-nothing-back", &[]);
        return;
    };
    commands::open_place(st, info, app, &place.path, place.line, place.column);
}

/// The place of the caret in the file in front.
#[must_use]
pub fn place_now(st: &AppState) -> Option<BackPlace> {
    let doc = st.tabs.active()?;
    let (_, head) = doc.selection();
    Some(BackPlace { path: doc.root.folder().join(&doc.key), line: head.line, column: head.column })
}

/// The caret's place noted in the back list: a jump is about to leave it.
pub fn note_back(st: &mut AppState) {
    if let Some(place) = place_now(st) {
        st.back.push(place);
    }
}

// ---- symbols, usages, hover ----

/// Go to symbol in file (`Ctrl+J`): the outline of the file in the palette, each item a jump.
pub fn go_to_symbol_in_file(st: &mut AppState, info: &mut CallbackInfo) {
    let Some(caret) = caret_of(st) else {
        return;
    };
    let Some(index) = index_for(st) else {
        return;
    };
    let items = match index.read() {
        Ok(ix) => ix.outline_text(&caret.path, &caret.text),
        Err(_) => Vec::new(),
    };
    if items.is_empty() {
        st.notice = t_args("azcode-nav-no-outline", &[]);
        return;
    }
    let rows = nav::rows_of_outline(&caret.path, &items);
    show_places(st, info, rows, "azcode-nav-outline", PaletteKind::Places);
}

/// Go to symbol in the folder (`Alt+T`): the palette that lists the symbols for what is typed.
pub fn go_to_symbol(st: &mut AppState, info: &mut CallbackInfo) {
    if index_for(st).is_none() {
        return;
    }
    show_places(st, info, Vec::new(), "azcode-nav-symbols", PaletteKind::Symbols);
}

/// The symbols of the folder for `query`, as the rows of the palette (asked on every key).
pub fn symbol_rows(st: &AppState, query: &str) -> Vec<PlaceRow> {
    let Some(index) = st.code.ready() else {
        return Vec::new();
    };
    let found = match index.read() {
        Ok(ix) => ix.symbols(query.trim(), SYMBOLS_MAX),
        Err(_) => Vec::new(),
    };
    found.iter().map(|sym| nav::row_of_symbol(sym, &shown(st, &sym.path))).collect()
}

/// Find usages (Shift+F12): where the name at the caret is used, in a list.
pub fn find_usages(st: &mut AppState, info: &mut CallbackInfo) {
    let Some(caret) = caret_of(st) else {
        return;
    };
    let Some(index) = index_for(st) else {
        return;
    };
    let found = match index.read() {
        Ok(ix) => ix.usages(&caret.path, caret.line, caret.column, &caret.text, LIST_MAX),
        Err(_) => Vec::new(),
    };
    if found.is_empty() {
        st.notice = t_args("azcode-nav-no-usages", &[]);
        return;
    }
    let rows: Vec<PlaceRow> = found.iter().map(|l| nav::row_of_location(l, &shown(st, &l.path))).collect();
    show_places(st, info, rows, "azcode-nav-usages", PaletteKind::Places);
}

/// The signature and the first line of the documentation of the name at the caret, in the status bar.
pub fn show_hover(st: &mut AppState) {
    let _ = hover_notice(st);
}

/// What the status bar says of the name at the caret (said, and given back with the caret).
fn hover_notice(st: &mut AppState) -> Option<(Caret, Hover)> {
    let caret = caret_of(st)?;
    let index = index_for(st)?;
    let hover = match index.read() {
        Ok(ix) => ix.hover(&caret.path, caret.line, caret.column, &caret.text),
        Err(_) => None,
    };
    let Some(hover) = hover else {
        st.notice = t_args("azcode-nav-no-definition", &[]);
        return None;
    };
    let mut text = hover.signature.clone();
    if let Some(first) = hover.doc.lines().map(str::trim).find(|l| !l.is_empty()) {
        text.push_str("  \u{2014}  ");
        text.push_str(first);
    }
    st.notice = match text.char_indices().nth(HOVER_CHARS) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text,
    };
    Some((caret, hover))
}

/// Show hover: the signature and the documentation of the name at the caret on a card at the caret (and the
/// status bar's line, as [`show_hover`] says it).
pub fn show_hover_card(st: &mut AppState, info: &mut CallbackInfo) {
    let Some((caret, hover)) = hover_notice(st) else {
        return;
    };
    let Some(ident) = st.tabs.active().map(|d| d.ident.clone()) else {
        return;
    };
    let anchor = popup_ops::anchor_for(st, info, index_of(caret.line), index_of(caret.column)).unwrap_or_else(|| popup_ops::fallback_anchor(st));
    let place = shown(st, &hover.path);
    st.popup.shown = Some(Popup::Card(popup::card_of(&hover, &ident, &place, anchor)));
}

// ---- items ----

/// Item start (`Ctrl+Alt+A`) or item end (`Ctrl+Alt+E`): the caret moves to the first character of the line the
/// item it is in starts on, or to the end of the line it ends on (a function, an `impl`, a module).
pub fn item_edge(st: &mut AppState, start: bool) {
    let Some(caret) = caret_of(st) else {
        return;
    };
    let Some(index) = index_for(st) else {
        return;
    };
    let items = match index.read() {
        Ok(ix) => ix.outline_text(&caret.path, &caret.text),
        Err(_) => Vec::new(),
    };
    let Some(item) = nav::item_around(&items, caret.line) else {
        st.notice = t_args("azcode-nav-no-item", &[]);
        return;
    };
    let (line, column) = if start {
        // The first character of the line the item starts on (its name is further right).
        let first = item.line as usize;
        let indent = st.tabs.active().and_then(|d| d.with_text(|t| t.buffer.line(first).len() - t.buffer.line(first).trim_start().len()));
        (first, indent.unwrap_or(0))
    } else {
        let last = item.end_line as usize;
        let width = st.tabs.active().and_then(|d| d.with_text(|t| t.buffer.line(last).len())).unwrap_or(0);
        (last, width)
    };
    if let Some(doc) = st.tabs.active_mut() {
        let at = Pos::new(line, column);
        doc.put_selection(at, at);
    }
}

// ---- complete word ----

/// Complete word (`Alt+/`): the word before the caret completed from the open files and the index; the key
/// again takes the next one.
pub fn complete_word(st: &mut AppState) {
    let Some(doc) = st.tabs.active() else {
        return;
    };
    let ident = doc.ident.clone();
    let (_, head) = doc.selection();
    let line_text = doc.with_text(|t| t.buffer.line(head.line)).unwrap_or_default();
    let continuing = st.complete.as_ref().is_some_and(|(who, c)| *who == ident && c.holds(head.line, &line_text, head.column));
    if !continuing {
        let (start, word) = complete::word_before(&line_text, head.column);
        if word.is_empty() {
            st.notice = t_args("azcode-nav-no-word", &[]);
            return;
        }
        let word = word.to_string();
        let options = options_for(st, &word, head.line, head.column);
        if options.is_empty() {
            st.complete = None;
            st.notice = t_args("azcode-nav-no-completion", &[("word", Arg::from(word))]);
            return;
        }
        st.complete = Some((ident, Cycle::new(head.line, start, &word, options)));
    }
    let Some((_, cycle)) = st.complete.as_mut() else {
        return;
    };
    let (line, start, replaced) = (cycle.line, cycle.start, cycle.shown.len());
    let text = cycle.advance().to_string();
    let Some(doc) = st.tabs.active_mut() else {
        return;
    };
    let edit = Edit { start: Pos::new(line, start), end: Pos::new(line, start + replaced), text: text.clone() };
    doc.apply_own(std::slice::from_ref(&edit));
    let at = Pos::new(line, start + text.len());
    doc.put_selection(at, at);
}

/// A way to read line `i` of a buffer as text.
type LineReader<'a> = Box<dyn Fn(usize) -> String + 'a>;

/// The words of the open files (the file in front from the caret's line outward, the others in the order of their
/// last use) that complete `word`, then the names `from_index`.
fn buffer_words(st: &AppState, word: &str, line: usize, from_index: &[String]) -> Vec<String> {
    let mut order = st.buffers();
    order.retain(|i| *i != st.tabs.active);
    order.insert(0, st.tabs.active);
    let docs: Vec<(usize, &crate::app::Doc)> = order.iter().filter_map(|i| st.tabs.docs.get(*i).map(|d| (*i, d))).collect();
    let readers: Vec<(usize, LineReader<'_>)> = docs
        .iter()
        .map(|(_, d)| {
            let read: LineReader<'_> = Box::new(move |i| d.with_text(|t| t.buffer.line(i)).unwrap_or_default());
            (d.line_count as usize, read)
        })
        .collect();
    let sources: Vec<Source<'_>> = readers
        .iter()
        .enumerate()
        .map(|(n, (count, read))| Source { line: &**read, count: *count, focus: if n == 0 { line } else { 0 } })
        .collect();
    complete::candidates(word, from_index, &sources)
}

/// The words that complete `word` at the caret: the open files', then the index's.
fn options_for(st: &AppState, word: &str, line: usize, column: usize) -> Vec<String> {
    let mut from_index: Vec<String> = Vec::new();
    if let (Some(index), Some(caret)) = (st.code.ready(), caret_of(st)) {
        if let Ok(ix) = index.read() {
            from_index = ix.complete(&caret.path, number(line), number(column), &caret.text, COMPLETE_FROM_INDEX).into_iter().map(|c| c.label).collect();
        }
    }
    buffer_words(st, word, line, &from_index)
}

/// The rows of the list of completions of `word` (what is typed since it started) at the caret: the names of the
/// index with their kinds and signatures, then the words of the open files; the word itself is left out.
pub fn completion_rows(st: &AppState, word: &str) -> Vec<popup::Item> {
    let Some(caret) = caret_of(st) else {
        return Vec::new();
    };
    let mut from_index: Vec<Completion> = Vec::new();
    if let Some(index) = st.code.ready() {
        if let Ok(ix) = index.read() {
            from_index = ix.complete(&caret.path, caret.line, caret.column, &caret.text, popup::MAX_ITEMS);
        }
    }
    let words = if word.is_empty() { Vec::new() } else { buffer_words(st, word, index_of(caret.line), &[]) };
    let mut items = popup::items_of(&from_index, &words);
    items.retain(|i| i.label != word);
    items
}

/// Complete (`Ctrl+Space`, `Option+Escape` on a Mac): the names that fit the caret in a list at the word, to pick with the arrows and Tab or
/// Return, or a click. What is typed after narrows it.
pub fn complete_list(st: &mut AppState, info: &mut CallbackInfo) {
    let Some(caret) = caret_of(st) else {
        return;
    };
    let Some(ident) = st.tabs.active().map(|d| d.ident.clone()) else {
        return;
    };
    let line = index_of(caret.line);
    let line_text = st.tabs.active().and_then(|d| d.with_text(|t| t.buffer.line(line))).unwrap_or_default();
    let (start, word) = complete::word_before(&line_text, index_of(caret.column));
    let word = word.to_string();
    let items = completion_rows(st, &word);
    if items.is_empty() {
        st.notice = if word.is_empty() { t_args("azcode-nav-no-word", &[]) } else { t_args("azcode-nav-no-completion", &[("word", Arg::from(word))]) };
        return;
    }
    let anchor = popup_ops::anchor_for(st, info, line, start).unwrap_or_else(|| popup_ops::fallback_anchor(st));
    st.popup.shown = Some(Popup::List(popup::List { ident, line, start, items, selected: 0, anchor }));
}

// ---- test at the caret ----

/// Test at the caret (`Ctrl+C Ctrl+F`): the test function the caret is in (or the tests of its module) run with
/// cargo or go, the output in the Compile tab.
pub fn test_at_caret(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(caret) = caret_of(st) else {
        return;
    };
    let Some(index) = index_for(st) else {
        return;
    };
    let (project, target) = match index.read() {
        Ok(ix) => (ix.project_of(&caret.path), ix.test_at(&caret.path, caret.line, &caret.text)),
        Err(_) => (None, None),
    };
    let Some(project) = project else {
        st.notice = t_args("azcode-nav-no-project", &[]);
        return;
    };
    let Some(target) = target else {
        st.notice = t_args("azcode-nav-no-test", &[]);
        return;
    };
    let Ok(command) = command_for(CommandKind::Test, project.kind, Scope::Test(target)) else {
        st.notice = t_args("azcode-nav-no-test", &[]);
        return;
    };
    let tool = match project.kind {
        ProjectKind::Rust => Tool::CargoTest,
        ProjectKind::Go => Tool::GoTest,
    };
    run_tool_args(st, info, app, tool, project.dir, command.args);
}

/// What `path` (a file of `project`) asks of a package test: the crate for Rust, the folder of the file for Go (a
/// relative path, which is what `go test` takes as a package), the whole workspace when the project has no name or
/// the file lies outside it.
fn package_scope(project: &ProjectInfo, path: &Path) -> Scope {
    match project.kind {
        ProjectKind::Rust if project.name.is_empty() => Scope::Workspace,
        ProjectKind::Rust => Scope::Package(project.name.clone()),
        ProjectKind::Go => match path.strip_prefix(&project.dir) {
            Ok(inside) => Scope::File(inside.to_string_lossy().replace('\\', "/")),
            Err(_) => Scope::Workspace,
        },
    }
}

/// Test package: the tests of the package of the file in front run with cargo or go, the output in the Compile tab.
pub fn test_package(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(doc) = st.tabs.active() else {
        return;
    };
    let path = doc.root.folder().join(&doc.key);
    let Some(index) = index_for(st) else {
        return;
    };
    let project = index.read().ok().and_then(|ix| ix.project_of(&path));
    let Some(project) = project else {
        st.notice = t_args("azcode-nav-no-project", &[]);
        return;
    };
    let Ok(command) = command_for(CommandKind::Test, project.kind, package_scope(&project, &path)) else {
        st.notice = t_args("azcode-nav-no-test", &[]);
        return;
    };
    let tool = match project.kind {
        ProjectKind::Rust => Tool::CargoTest,
        ProjectKind::Go => Tool::GoTest,
    };
    run_tool_args(st, info, app, tool, project.dir, command.args);
}

#[cfg(test)]
#[path = "navigate_test.rs"]
mod tests;
