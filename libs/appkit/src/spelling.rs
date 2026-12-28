//! Spelling in the writing apps, once for all of them: the red wave under a misspelled word, the menu on it, the dictionaries.
//!
//! ```text
//! spelling: spelling::create(&kit),                                      // the app keeps the RefAny
//! spelling::attach(&s.spelling, &mut info, &app, Hooks { look, replace });  // when the window is there
//! spelling::typed(&s.spelling, &mut info, 0, &s.editor);                  // in the editor's on_change
//! spelling::opened(&s.spelling, &mut info, 0, &s.editor);                   // another text is shown
//! spelling::menu_on_word(&s.spelling, &mut info, 0, &s.editor)            // a right click, a long press on a phone
//! AppSection { category, title: "spell-title".into(), content: spelling::content(&s.spelling) }
//! spelling::menu(&s.spelling)                                             // the small menu: the languages
//! ```
//!
//! - Nothing is fetched until the person presses Download beside the size. It comes from the publisher ([`azul_spell::catalog`]), is checked,
//!   and can be removed again. One download runs at a time.
//! - The dictionaries lie in `<data root>/dictionaries/`, the person's own words in `<data root>/.azlin/words.txt`: one place for every app.
//! - The word at the caret is not marked while it is typed, and never while a keyboard composes it: a phone's keyboard has its own correction.
//! - Code, links and quoted text of somebody else are not checked.

use std::{
    collections::BTreeMap,
    ops::Range,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DropDownOnChoiceChangeCallbackType, TimerCallbackInfo, TimerCallbackReturn,
    },
    menu::{Menu, MenuItem, MenuItemIcon, MenuPopupPosition, StringMenuItem},
    option::OptionMenuItemIcon,
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration as AzDuration, SystemTimeDiff},
    vec::{RichTextSpanVec, StringVec},
    widgets::{Button, CheckBox, CheckBoxState, DropDown, ProgressBar, RichBlock, RichBlockKind, RichTextEditorState, RichTextSpan},
};
use azul_spell::{
    catalog::{self, DictSpec, CATALOG},
    session::{Paragraph, Session},
    store::{DictStore, Status, TransportFetch},
    Dictionary, PersonalFile, PersonalWords, SpellError, SuggestLimits,
};
use azul_storage::lock::LockDir;
use azul_storage_azul::azul_transport::AzulTransport;

use crate::{
    data,
    job::{Board, Failure, JobId, Outcome, Stop},
    job_ui::{self, How, Spec},
    l10n::{self, label, span, text_dom, Arg, Phrase, Text},
    look::row,
    pieces::{column, text},
    spelling_rules::{self as rules, Due, KEY_LANGUAGE, KEY_ON},
    ui::{set_value, Kit},
};

/// What the download says of itself to the server.
const USER_AGENT: &str = "AzlinDictionaries/1";
/// The folder of the dictionaries in the data root.
pub const FOLDER: &str = "dictionaries";
/// The person's own words, in the data root.
const WORDS_FILE: &str = ".azlin/words.txt";
/// The locks of the programs that share these files.
const LOCKS_FOLDER: &str = ".azlin/locks";
/// Corrections in the menu.
const CORRECTIONS: usize = 5;
/// One look at all paragraphs of an editor ends after this long; the timer goes on with the rest.
const LOOK_TIME: Duration = Duration::from_millis(25);

/// What the app does for the kit.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// Calls [`look`] for its editor `which` and says `true`, or says `false` when that editor is not in the window of `info` or is closed.
    /// `typing`: the word at the caret is left out.
    pub look: fn(app: &mut RefAny, info: &mut CallbackInfo, which: u32, typing: bool) -> bool,
    /// Calls [`replace`] on the editor `which` and takes the change over as one of its own.
    pub replace: fn(app: &mut RefAny, info: &mut CallbackInfo, which: u32, change: &Change) -> Update,
}

/// A correction the person picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub block: usize,
    pub range: Range<usize>,
    pub old: String,
    pub new: String,
}

enum Done {
    Loaded { number: u64, dictionaries: Vec<(&'static str, Arc<Dictionary>)>, words: PersonalWords, failed: Option<SpellError> },
    /// A dictionary was installed or removed.
    Changed,
    Learned(PersonalWords),
}

/// What the check knows of one editor. An app with several windows has one in each, and each window runs the timer of its own.
struct Editor {
    /// A change the marks did not follow yet; the word at the caret was left out; a text is not judged to its end.
    moved: bool,
    open: bool,
    rest: bool,
    last_key: Instant,
    timer: bool,
    /// Its blocks at the last look.
    blocks: usize,
}

impl Default for Editor {
    fn default() -> Self {
        Editor { moved: false, open: false, rest: false, last_key: Instant::now(), timer: false, blocks: 0 }
    }
}

/// The spelling of an app.
pub struct Spelling {
    kit: RefAny,
    app: Option<(RefAny, Hooks)>,
    root: PathBuf,
    board: Board,
    /// The download that runs, one at a time.
    download: Option<(JobId, &'static str)>,
    dictionaries: Vec<(&'static str, Arc<Dictionary>)>,
    session: Session,
    editors: BTreeMap<u32, Editor>,
    /// A load is on its way: the timers wait for it.
    loading: usize,
    /// The number of the last load: the answer of an older one is out of date.
    load: u64,
    notice: Option<Text>,
    /// The dictionary whose licence texts are open on the page.
    licence: Option<&'static str>,
    /// A `--sample` run: the word lists of `azul_spell::sample`, no file and no download.
    sample: bool,
    sample_installed: Vec<&'static str>,
}

/// The spelling of the app with this kit. It reads no file yet ([`attach`] does).
#[must_use]
pub fn create(kit: &RefAny) -> RefAny {
    let mut handle = kit.clone();
    let (root, sample) = handle.downcast_ref::<Kit>().map_or((PathBuf::new(), false), |k| (k.data_root.clone(), k.args.sample));
    let spelling = RefAny::new(Spelling {
        kit: kit.clone(),
        app: None,
        root,
        board: Board::default(),
        download: None,
        dictionaries: Vec::new(),
        session: Session::default(),
        editors: BTreeMap::new(),
        loading: 0,
        load: 0,
        notice: None,
        licence: None,
        sample,
        sample_installed: if sample { sample_from_var() } else { Vec::new() },
    });
    if let Some(mut k) = handle.downcast_mut::<Kit>() {
        k.spelling = Some(spelling.clone());
    }
    spelling
}

/// The variable that names the sample word lists a `--sample` run starts with (`de_DE,en_US`), for pictures of a window a scenario cannot press buttons
/// in. Without `--sample` nothing reads it.
pub const SAMPLE_VAR: &str = "AZLIN_SPELL_SAMPLE";

fn sample_from_var() -> Vec<&'static str> {
    let named = std::env::var(SAMPLE_VAR).unwrap_or_default();
    CATALOG.iter().map(|d| d.id).filter(|id| named.split(',').any(|n| n.trim() == *id)).collect()
}

/// Turns this run into a sample run, for a scenario file: Download gives the small word lists of `azul_spell::sample` and fetches nothing.
pub fn use_sample(spelling: &RefAny) {
    with(spelling, |s| s.sample = true);
}

impl Spelling {
    fn store(&self) -> DictStore {
        DictStore::new(data::local_path(&self.root, FOLDER), self.locks())
    }

    fn locks(&self) -> LockDir {
        LockDir::new(data::local_path(&self.root, LOCKS_FOLDER))
    }

    fn setting(&self, key: &str) -> Option<String> {
        let mut kit = self.kit.clone();
        let value = kit.downcast_ref::<Kit>().and_then(|k| k.settings.get(key).map(str::to_string));
        value
    }

    /// Whether the person wants the check.
    fn on(&self) -> bool {
        self.setting(KEY_ON).is_none_or(|v| v != "false")
    }

    fn installed(&self) -> Vec<&'static str> {
        if self.sample {
            return CATALOG.iter().map(|d| d.id).filter(|id| self.sample_installed.contains(id)).collect();
        }
        let store = self.store();
        CATALOG.into_iter().filter(|d| matches!(store.status(d), Status::Installed | Status::Other)).map(|d| d.id).collect()
    }

    /// The dictionaries that are asked, in their order.
    fn wanted(&self) -> Vec<&'static str> {
        if self.on() {
            rules::order(&self.installed(), self.setting(KEY_LANGUAGE).as_deref(), &l10n::locale())
        } else {
            Vec::new()
        }
    }

    /// How far the download is, 0 to 100.
    fn percent(&self) -> u32 {
        self.board.line().and_then(|l| l.percent()).unwrap_or(0)
    }
}

/// Runs `f` on the spelling; `None` when the handle is another thing or in use.
fn with<R>(spelling: &RefAny, f: impl FnOnce(&mut Spelling) -> R) -> Option<R> {
    let mut handle = spelling.clone();
    let out = handle.downcast_mut::<Spelling>().map(|mut s| f(&mut s));
    out
}

/// Connects the app and loads what is installed, on a thread. Call it once, when the window is there.
pub fn attach(spelling: &RefAny, info: &mut CallbackInfo, app: &RefAny, hooks: Hooks) {
    with(spelling, |s| s.app = Some((app.clone(), hooks)));
    load(spelling, info);
}

/// Loads the dictionaries that are wanted now and the person's words.
fn load(spelling: &RefAny, info: &mut CallbackInfo) {
    let Some((board, wanted, sample, store, words, locks)) = with(spelling, |s| {
        (s.board.clone(), s.wanted(), s.sample, s.store(), data::local_path(&s.root, WORDS_FILE), s.locks())
    }) else {
        return;
    };
    let (number, have) = with(spelling, |s| {
        s.loading += 1;
        s.load += 1;
        (s.load, s.dictionaries.clone())
    })
    .unwrap_or_default();
    job_ui::spawn_as(
        info,
        spelling,
        &board,
        Spec { verb: "spell-job-loading", subject: "", budget: None },
        How::Quiet,
        move |_token| {
            let (mut dictionaries, mut failed) = (Vec::new(), None);
            for id in wanted {
                let found = if let Some((_, d)) = have.iter().find(|(i, _)| *i == id) {
                    Ok(d.clone())
                } else if sample {
                    azul_spell::sample::dictionary(id).unwrap_or(Err(SpellError::NotInstalled)).map(Arc::new)
                } else {
                    catalog::find(id).ok_or(SpellError::NotInstalled).and_then(|spec| store.open(spec)).map(Arc::new)
                };
                match found {
                    Ok(d) => dictionaries.push((id, d)),
                    Err(e) => failed = Some(e),
                }
            }
            let words = if sample { Ok(PersonalWords::default()) } else { PersonalFile::open(words, locks).map(|f| f.words().clone()) };
            let words = words.unwrap_or_else(|e| {
                failed = Some(e);
                PersonalWords::default()
            });
            Ok(Done::Loaded { number, dictionaries, words, failed })
        },
        on_done,
        None,
    );
}

// ==== The text ====

/// The words of a block that are checked, as its text and the ranges in it that are none. `None`: nothing in it is.
fn text_of(block: &RichBlock) -> Option<(String, Vec<Range<usize>>)> {
    let text_block = !matches!(
        block.kind,
        RichBlockKind::Code(_) | RichBlockKind::Rule | RichBlockKind::Image(_) | RichBlockKind::PageBreak | RichBlockKind::Table(_)
    );
    // what somebody else wrote is not ours to correct
    if !text_block || block.quote_depth > 0 {
        return None;
    }
    let mut out = String::new();
    let mut skip = Vec::new();
    for run in block.runs.as_ref() {
        let start = out.len();
        out.push_str(run.text.as_str());
        if run.formats.code || run.link.is_some() {
            skip.push(start..out.len());
        }
    }
    Some((out, skip))
}

const fn key(which: u32, block: usize) -> u64 {
    ((which as u64) << 40) | (block as u64)
}

/// Marks the misspelled words of the editor `which` (0 for the first; an app with several numbers them). `typing`: the word at the caret is
/// left out. The hook [`Hooks::look`] calls it.
pub fn look(spelling: &RefAny, info: &CallbackInfo, which: u32, editor: &RichTextEditorState, typing: bool) {
    let composing = info.get_composition_text().is_some();
    let marks = with(spelling, |s| {
        let mut marks = Vec::new();
        let blocks = editor.doc.blocks.as_ref();
        let began = Instant::now();
        let active = !s.dictionaries.is_empty();
        let mut rest = false;
        for (i, block) in blocks.iter().enumerate().filter(|_| active) {
            let key = key(which, i);
            // past the time the marks from before stand until the next look
            if began.elapsed() < LOOK_TIME {
                if let Some((text, skip)) = text_of(block) {
                    let at_caret = (typing || composing) && i == editor.caret_block;
                    let paragraph = Paragraph { key, text: &text, skip: &skip, typing_at: at_caret.then_some(editor.caret_byte) };
                    let _ = s.session.check(&paragraph);
                    rest |= !s.session.is_done(key);
                } else {
                    s.session.forget(key);
                }
            } else {
                rest = true;
            }
            marks.extend(s.session.marks(key).iter().map(|m| RichTextSpan { block: i, start: m.range.start, end: m.range.end }));
        }
        let state = s.editors.entry(which).or_default();
        let gone = blocks.len()..state.blocks;
        state.blocks = blocks.len();
        state.rest = rest;
        state.open = typing || composing;
        gone.for_each(|i| s.session.forget(key(which, i)));
        marks
    });
    if let Some(marks) = marks {
        editor.set_marks(*info, RichTextSpanVec::from_vec(marks));
    }
}

/// The text of the editor `which` changed: its marks follow at once, the word at the caret is judged after a pause. For the editor's `on_change`.
pub fn typed(spelling: &RefAny, info: &mut CallbackInfo, which: u32, editor: &RichTextEditorState) {
    look(spelling, info, which, editor, true);
    with(spelling, |s| {
        let state = s.editors.entry(which).or_default();
        state.last_key = Instant::now();
        state.moved = true;
    });
    arm(spelling, info, which);
}

/// `editor` shows another text (a page was opened, a mail begun): the marks of the one before go, and it is looked at when it is laid out.
pub fn opened(spelling: &RefAny, info: &mut CallbackInfo, which: u32, editor: &RichTextEditorState) {
    editor.set_marks(*info, RichTextSpanVec::from_vec(Vec::new()));
    look_soon(spelling, info, which);
}

/// The editor `which` is in the window again (the settings stood in its place): for its `AfterMount`.
pub fn shown(spelling: &RefAny, info: &mut CallbackInfo, which: u32) {
    look_soon(spelling, info, which);
}

/// The editor `which` is closed (a window with it is gone).
pub fn closed(spelling: &RefAny, which: u32) {
    with(spelling, |s| {
        if let Some(state) = s.editors.remove(&which) {
            (0..state.blocks).for_each(|i| s.session.forget(key(which, i)));
        }
    });
}

/// The editor `which`, of the window of `info`, is looked at when what changed is laid out.
fn look_soon(spelling: &RefAny, info: &mut CallbackInfo, which: u32) {
    with(spelling, |s| s.editors.entry(which).or_default().moved = true);
    arm(spelling, info, which);
}

/// The timer's data.
struct Tick {
    spelling: RefAny,
    which: u32,
}

/// The timer runs while there is something to look at, and not a moment longer.
fn arm(spelling: &RefAny, info: &mut CallbackInfo, which: u32) {
    let start = with(spelling, |s| {
        let use_ = s.loading > 0 || !s.dictionaries.is_empty();
        let state = s.editors.entry(which).or_default();
        let start = !state.timer && use_;
        state.timer |= start;
        start
    });
    if start == Some(true) {
        let span = |d: Duration| AzDuration::System(SystemTimeDiff::from_millis(u64::try_from(d.as_millis()).unwrap_or(1_000)));
        let timer = Timer::create(RefAny::new(Tick { spelling: spelling.clone(), which }), on_timer, info.get_system_time_fn()).with_delay(span(rules::SOON)).with_interval(span(rules::LOOK));
        info.add_timer(TimerId::unique(), timer);
    }
}

extern "C" fn on_timer(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((spelling, which)) = data.downcast_ref::<Tick>().map(|t| (t.spelling.clone(), t.which)) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let next = with(&spelling, |s| {
        let app = s.app.clone();
        if s.loading > 0 {
            return Some((Due::Wait, app));
        }
        let state = s.editors.get_mut(&which)?;
        let due = rules::due(state.moved, state.open, state.rest, state.last_key.elapsed());
        state.moved = false;
        state.timer = due != Due::End;
        Some((due, app))
    })
    .flatten();
    // the spelling is let go: the app calls `look`, which takes it again
    match next {
        Some((due @ (Due::Typing | Due::All), Some((mut app, hooks)))) => {
            if (hooks.look)(&mut app, &mut info.callback_info, which, due == Due::Typing) {
                return TimerCallbackReturn::continue_unchanged();
            }
            closed(&spelling, which);
            TimerCallbackReturn::terminate_unchanged()
        }
        Some((Due::Wait, _)) => TimerCallbackReturn::continue_unchanged(),
        _ => TimerCallbackReturn::terminate_unchanged(),
    }
}

// ==== The menu on a word ====

/// What a line of the menu on a word does.
enum Pick {
    Correct(String),
    Learn,
    Ignore,
}

struct PickRef {
    spelling: RefAny,
    which: u32,
    block: usize,
    range: Range<usize>,
    word: String,
    pick: Pick,
}

/// Opens the menu on the marked word under the pointer: up to five corrections, "Add to dictionary", "Ignore". `false` when no mark is there:
/// then the press is the app's. For a right click, and for a long press on a phone.
pub fn menu_on_word(spelling: &RefAny, info: &mut CallbackInfo, which: u32, editor: &RichTextEditorState) -> bool {
    // A right click arrives twice: as the press, and with the release as the request for a menu, which the menu key and a
    // screen reader raise as well. The request opens it, or there would be two menus one over the other.
    if info.get_current_mouse_state().right_down {
        return false;
    }
    let Some(at) = info.get_cursor_position().into_option() else { return false };
    let Some(place) = editor.position_at(*info, at).into_option() else { return false };
    let found = with(spelling, |s| {
        // without a dictionary the last marks are only remembered, none is shown
        if s.dictionaries.is_empty() {
            return None;
        }
        let key = key(which, place.block);
        let mark = s.session.mark_at(key, place.start)?.clone();
        let limits = SuggestLimits { words: CORRECTIONS, ..SuggestLimits::default() };
        let words = s.session.suggest(key, mark.id, &limits);
        Some((mark, words))
    });
    let Some((mark, words)) = found.flatten() else { return false };
    let item = |shown: AzString, pick: Pick| {
        let pick = PickRef { spelling: spelling.clone(), which, block: place.block, range: mark.range.clone(), word: mark.word.clone(), pick };
        MenuItem::String(StringMenuItem::create(shown).with_callback(RefAny::new(pick), on_pick))
    };
    let mut items: Vec<MenuItem> = words.into_iter().map(|w| item(AzString::from(w.as_str()), Pick::Correct(w))).collect();
    if !items.is_empty() {
        items.push(MenuItem::Separator);
    }
    items.push(item(label("spell-learn"), Pick::Learn));
    items.push(item(label("spell-ignore"), Pick::Ignore));
    info.open_menu_at(Menu::create(items), at);
    true
}

/// Writes a picked correction into `editor`, when the word is still there. For [`Hooks::replace`].
pub fn replace(editor: &mut RichTextEditorState, info: &CallbackInfo, change: &Change) -> Update {
    // what was typed last counts before the word is compared
    let _ = editor.sync(*info);
    let text = editor.doc.blocks.as_ref().get(change.block).map(|b| b.get_text());
    if text.as_ref().and_then(|t| t.as_str().get(change.range.clone())) != Some(change.old.as_str()) {
        return Update::DoNothing;
    }
    let span = RichTextSpan { block: change.block, start: change.range.start, end: change.range.end };
    editor.replace_span(*info, span, change.new.as_str())
}

extern "C" fn on_pick(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(p) = data.downcast_ref::<PickRef>() else { return Update::DoNothing };
    match &p.pick {
        Pick::Correct(new) => {
            let change = Change { block: p.block, range: p.range.clone(), old: p.word.clone(), new: new.clone() };
            let Some((mut app, hooks)) = with(&p.spelling, |s| s.app.clone()).flatten() else { return Update::DoNothing };
            let update = (hooks.replace)(&mut app, &mut info, p.which, &change);
            look_soon(&p.spelling, &mut info, p.which);
            update
        }
        Pick::Ignore => {
            with(&p.spelling, |s| s.session.ignore(&p.word));
            look_soon(&p.spelling, &mut info, p.which);
            Update::DoNothing
        }
        Pick::Learn => {
            // right at once; the file follows on a thread
            with(&p.spelling, |s| s.session.ignore(&p.word));
            look_soon(&p.spelling, &mut info, p.which);
            learn(&p.spelling, &mut info, p.word.clone());
            Update::DoNothing
        }
    }
}

fn learn(spelling: &RefAny, info: &mut CallbackInfo, word: String) {
    let Some((board, sample, path, locks)) = with(spelling, |s| (s.board.clone(), s.sample, data::local_path(&s.root, WORDS_FILE), s.locks())) else {
        return;
    };
    if sample {
        return;
    }
    job_ui::spawn_as(
        info,
        spelling,
        &board,
        Spec { verb: "spell-job-loading", subject: "", budget: None },
        How::Quiet,
        move |_token| {
            let mut file = PersonalFile::open(path, locks).map_err(|e| failure_of(&e))?;
            file.add(&word).map_err(|e| failure_of(&e))?;
            Ok(Done::Learned(file.words().clone()))
        },
        on_done,
        None,
    );
}

/// The window got the focus: words another app added count here too.
pub fn refresh(spelling: &RefAny, info: &mut CallbackInfo) {
    load(spelling, info);
}

// ==== The dictionaries ====

fn failure_of(error: &SpellError) -> Failure {
    match error {
        SpellError::Cancelled => Failure::Stopped(Stop::Cancelled),
        other => Failure::Said(Text::from(Phrase::new(other.key()))),
    }
}

fn start_download(spelling: &RefAny, info: &mut CallbackInfo, spec: &'static DictSpec) {
    let Some((board, store, sample)) = with(spelling, |s| {
        s.notice = None;
        (s.board.clone(), s.store(), s.sample)
    }) else {
        return;
    };
    if sample {
        with(spelling, |s| s.sample_installed.push(spec.id));
        load(spelling, info);
        return;
    }
    let name = l10n::t(spec.name_key);
    let id = job_ui::spawn(
        info,
        spelling,
        &board,
        Spec { verb: "spell-job-downloading", subject: &name, budget: None },
        move |token| {
            let transport = AzulTransport::foreign(USER_AGENT);
            let total = spec.total_bytes().max(1);
            let progress = |done: u64| token.progress(done as f32 / total as f32, "");
            store.install(spec, &TransportFetch(&transport), &progress, &|| token.is_cancelled()).map(|_| Done::Changed).map_err(|e| failure_of(&e))
        },
        on_done,
        None,
    );
    with(spelling, |s| s.download = Some((id, spec.id)));
}

/// Removes a dictionary on a thread: another app may hold its lock for a while.
fn remove(spelling: &RefAny, info: &mut CallbackInfo, id: &'static str) {
    let Some((board, store, sample)) = with(spelling, |s| (s.board.clone(), s.store(), s.sample)) else { return };
    let Some(spec) = catalog::find(id) else { return };
    job_ui::spawn_as(
        info,
        spelling,
        &board,
        Spec { verb: "spell-job-loading", subject: "", budget: None },
        How::Quiet,
        move |_token| {
            if !sample {
                store.remove(spec).map_err(|e| failure_of(&e))?;
            }
            Ok(Done::Changed)
        },
        on_done,
        None,
    );
}

/// A job ended: a load, a download, a removal, a word was added.
extern "C" fn on_done(mut spelling: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(board) = spelling.downcast_ref::<Spelling>().map(|s| s.board.clone()) else { return Update::DoNothing };
    let Some((id, outcome)) = job_ui::finished::<Done>(&mut msg, &board) else { return Update::DoNothing };
    let was_download = with(&spelling, |s| {
        let mine = s.download.is_some_and(|(running, _)| running == id);
        if mine {
            s.download = None;
        }
        mine
    })
    .unwrap_or(false);
    match outcome {
        Outcome::Done(Done::Loaded { number, dictionaries, words, failed }) => {
            with(&spelling, |s| {
                s.loading = s.loading.saturating_sub(1);
                if s.load != number {
                    return;
                }
                let same = s.dictionaries.len() == dictionaries.len() && s.dictionaries.iter().zip(&dictionaries).all(|(a, b)| a.0 == b.0);
                if !same {
                    s.session.set_dictionaries(dictionaries.iter().map(|(_, d)| d.clone()).collect());
                    s.dictionaries = dictionaries;
                }
                s.session.set_personal(words);
                if let Some(e) = failed {
                    s.notice = Some(Text::from(Phrase::new(e.key())));
                }
            });
            look_again(&spelling, &mut info);
        }
        Outcome::Done(Done::Learned(words)) => {
            with(&spelling, |s| s.session.set_personal(words));
            look_again(&spelling, &mut info);
        }
        Outcome::Done(Done::Changed) => {
            load(&spelling, &mut info);
            return Update::RefreshDom;
        }
        Outcome::Stopped(_) => {}
        Outcome::Failed(why) => {
            with(&spelling, |s| s.notice = Some(why));
            return Update::RefreshDom;
        }
    }
    if was_download {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The editors of this window are looked at now; also without a dictionary, for then the marks have to go. Those of the other windows follow at
/// their next key or focus: a mark can only be set from its own window.
fn look_again(spelling: &RefAny, info: &mut CallbackInfo) {
    let Some((app, editors)) = with(spelling, |s| {
        s.editors.values_mut().for_each(|e| e.moved = true);
        (s.app.clone(), s.editors.keys().copied().collect::<Vec<_>>())
    }) else {
        return;
    };
    if let Some((mut app, hooks)) = app {
        for which in editors {
            if (hooks.look)(&mut app, info, which, false) {
                arm(spelling, info, which);
            }
        }
    }
}

// ==== What a button, a row and a line of the menu do ====

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Switch,
    /// `None`: every installed language.
    Use(Option<&'static str>),
    Download(&'static str),
    Stop,
    Remove(&'static str),
    Licence(&'static str),
}

struct ActRef {
    spelling: RefAny,
    act: Act,
}

fn act_ref(spelling: &RefAny, act: Act) -> RefAny {
    RefAny::new(ActRef { spelling: spelling.clone(), act })
}

fn save(spelling: &RefAny, info: &mut CallbackInfo, key: &str, value: &str) {
    if let Some(kit) = with(spelling, |s| s.kit.clone()) {
        set_value(&kit, info, key, value);
    }
    load(spelling, info);
}

fn act(spelling: &RefAny, info: &mut CallbackInfo, act: Act) -> Update {
    match act {
        Act::Switch => {
            let on = with(spelling, |s| s.on()).unwrap_or(true);
            save(spelling, info, KEY_ON, if on { "false" } else { "true" });
        }
        Act::Use(id) => save(spelling, info, KEY_LANGUAGE, id.unwrap_or_default()),
        Act::Download(id) => {
            let busy = with(spelling, |s| s.download.is_some()).unwrap_or(true);
            if let Some(spec) = catalog::find(id).filter(|_| !busy) {
                start_download(spelling, info, spec);
            }
        }
        Act::Stop => {
            with(spelling, |s| {
                if let Some((id, _)) = s.download {
                    s.board.cancel(id);
                }
            });
        }
        Act::Remove(id) => {
            with(spelling, |s| {
                s.licence = None;
                if s.sample {
                    s.sample_installed.retain(|i| *i != id);
                }
            });
            remove(spelling, info, id);
        }
        Act::Licence(id) => {
            let installed = with(spelling, |s| {
                let installed = s.installed().contains(&id);
                if installed {
                    s.licence = if s.licence == Some(id) { None } else { Some(id) };
                }
                installed
            });
            // before the download the text is at the publisher
            if installed == Some(false) {
                if let Some(Err(why)) = catalog::find(id).map(|spec| crate::files::open_link(spec.licence_url)) {
                    with(spelling, |s| s.notice = Some(Text::from(why)));
                }
            }
        }
    }
    Update::RefreshDom
}

extern "C" fn on_act(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((spelling, what)) = data.downcast_ref::<ActRef>().map(|a| (a.spelling.clone(), a.act)) else { return Update::DoNothing };
    act(&spelling, &mut info, what)
}

extern "C" fn on_switch(spelling: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    save(&spelling, &mut info, KEY_ON, if state.checked { "true" } else { "false" });
    Update::RefreshDom
}

extern "C" fn on_language(spelling: RefAny, mut info: CallbackInfo, choice: usize) -> Update {
    let installed = with(&spelling, |s| s.installed()).unwrap_or_default();
    let id = choice.checked_sub(1).and_then(|i| installed.get(i)).copied();
    act(&spelling, &mut info, Act::Use(id))
}

// ==== What is shown ====

/// "4.4 MB", in the window's language.
fn size_words(bytes: u64) -> String {
    let (number, unit) = rules::size(bytes);
    format!("{} {}", l10n::decimal(&number), l10n::t(unit))
}

fn language_name(id: &str) -> String {
    catalog::find(id).map(|d| l10n::t(d.name_key)).unwrap_or_default()
}

/// The small menu: the check on and off, the languages (the used ones with a tick), Download with its size for the others, Remove. On a button of
/// the app, below it.
#[must_use]
pub fn menu(spelling: &RefAny) -> Menu {
    let Some((on, installed, chosen, download, percent)) =
        with(spelling, |s| (s.on(), s.installed(), s.setting(KEY_LANGUAGE).filter(|c| !c.is_empty()), s.download, s.percent()))
    else {
        return Menu::create(Vec::new());
    };
    let item = |words: String, what: Act| StringMenuItem::create(AzString::from(words.as_str())).with_callback(act_ref(spelling, what), on_act);
    let ticked = |mut item: StringMenuItem, yes: bool| {
        item.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(yes));
        item
    };
    let mut items = vec![MenuItem::String(ticked(item(l10n::t("spell-check"), Act::Switch), on)), MenuItem::Separator];
    let chosen = chosen.filter(|c| installed.contains(&c.as_str()));
    if installed.len() > 1 {
        items.push(MenuItem::String(ticked(item(l10n::t("spell-language-all"), Act::Use(None)), chosen.is_none())));
    }
    for spec in CATALOG {
        let name = l10n::t(spec.name_key);
        if installed.contains(&spec.id) {
            let used = chosen.as_deref() == Some(spec.id) || (chosen.is_none() && installed.len() == 1);
            items.push(MenuItem::String(ticked(item(name, Act::Use(Some(spec.id))), used)));
        } else if download.is_some_and(|(_, id)| id == spec.id) {
            items.push(MenuItem::String(item(l10n::t_args("spell-menu-stop", &[("name", Arg::from(name)), ("percent", Arg::from(percent))]), Act::Stop)));
        } else {
            let args = [("name", Arg::from(name)), ("size", Arg::from(size_words(spec.total_bytes()))), ("licence", Arg::from(spec.licence))];
            items.push(MenuItem::String(item(l10n::t_args("spell-menu-download", &args), Act::Download(spec.id))));
        }
    }
    if !installed.is_empty() {
        let removes: Vec<MenuItem> = installed.iter().map(|id| MenuItem::String(item(language_name(id), Act::Remove(id)))).collect();
        items.push(MenuItem::Separator);
        items.push(MenuItem::String(StringMenuItem::create(label("spell-remove")).with_children(removes)));
    }
    Menu::create(items)
}

/// Opens the small menu below the button that was pressed.
pub fn open_menu(spelling: &RefAny, info: &mut CallbackInfo) {
    let menu = menu(spelling).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

fn button(spelling: &RefAny, key: &str, id: &str, what: Act) -> Dom {
    Button::create(label(key))
        .with_on_click(act_ref(spelling, what), on_act as ButtonOnClickCallbackType)
        .dom()
        .with_id(AzString::from(format!("appkit-spell-{id}-{key}").as_str()))
}

fn small(child: Dom) -> Dom {
    Dom::create_div().with_css("font-size: 12px; opacity: 0.75; padding-top: 2px; overflow-wrap: anywhere;").with_child(child)
}

/// A dictionary: its name, its size and licence, its buttons.
fn dictionary_dom(spelling: &RefAny, s: &Spelling, spec: &'static DictSpec, installed: bool) -> Dom {
    let running = s.download.is_some_and(|(_, id)| id == spec.id);
    let mut lines = vec![
        Dom::create_div().with_css("font-size: 14px; font-weight: 600;").with_child(span(spec.name_key, &[])),
        small(text(format!("{} - {}", size_words(spec.total_bytes()), spec.licence))),
    ];
    let mut buttons = Vec::new();
    if running {
        lines.push(ProgressBar::create(s.percent() as f32).with_height(azul::css::PixelValue::px(8.0)).dom().with_css("margin: 4px 0px;"));
        buttons.push(button(spelling, "spell-stop", spec.id, Act::Stop));
    } else if installed {
        buttons.push(button(spelling, "spell-remove", spec.id, Act::Remove(spec.id)));
    } else if s.download.is_none() {
        buttons.push(button(spelling, "spell-download", spec.id, Act::Download(spec.id)));
    }
    buttons.push(button(spelling, "spell-licence", spec.id, Act::Licence(spec.id)));
    lines.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; gap: 8px; padding-top: 6px; flex-wrap: wrap;")
            .with_children(DomVec::from_vec(buttons)),
    );
    if installed && s.licence == Some(spec.id) {
        lines.push(licence_dom(s, spec));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; border: 1px solid system:grid; border-radius: 6px; padding: 8px; margin: 6px 0px; min-width: 0px;")
        .with_children(DomVec::from_vec(lines))
}

/// The licence texts and notices of a dictionary, as its people wrote them.
fn licence_dom(s: &Spelling, spec: &'static DictSpec) -> Dom {
    let papers = if s.sample { vec![(spec.licence, spec.authors.to_string())] } else { s.store().papers(spec) };
    let mut children = vec![small(text(spec.authors)), small(text(spec.home))];
    for (name, words) in papers {
        children.push(Dom::create_div().with_css("font-size: 12px; font-weight: 600; padding-top: 8px;").with_child(text(name)));
        children.push(Dom::create_div().with_css("font-size: 12px; font-family: monospace; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text;").with_child(text(words)));
    }
    column("max-height: 260px; overflow-y: auto; padding-top: 6px; min-width: 0px;", children)
}

/// The content of the section "Spelling" of the settings: the switch, the language, the dictionaries.
#[must_use]
pub fn content(spelling: &RefAny) -> Dom {
    let built = with(spelling, |s| {
        let installed = s.installed();
        let mut children = vec![row(
            "spell-check",
            CheckBox::create(s.on()).with_on_toggle(spelling.clone(), on_switch as CheckBoxOnToggleCallbackType).dom().with_id("appkit-spell-check"),
        )];
        if installed.len() > 1 {
            let chosen = s.setting(KEY_LANGUAGE);
            let selected = installed.iter().position(|id| chosen.as_deref() == Some(*id)).map_or(0, |i| i + 1);
            let mut names = vec![l10n::t("spell-language-all")];
            names.extend(installed.iter().map(|id| language_name(id)));
            children.push(row(
                "spell-language",
                DropDown::create(StringVec::from_vec(names.iter().map(|n| AzString::from(n.as_str())).collect()))
                    .with_selected(selected)
                    .with_accessibility_name(label("spell-language"))
                    .with_on_choice_change(spelling.clone(), on_language as DropDownOnChoiceChangeCallbackType)
                    .dom()
                    .with_id("appkit-spell-language"),
            ));
        }
        if let Some(n) = s.notice.as_ref() {
            children.push(
                Dom::create_div().with_id("appkit-spell-notice").with_css("padding: 6px 0px; font-size: 13px; color: system:danger;").with_child(text_dom(n)),
            );
        }
        children.extend(CATALOG.into_iter().map(|spec| dictionary_dom(spelling, s, spec, installed.contains(&spec.id))));
        column("min-width: 0px;", children).with_id("appkit-spell")
    });
    built.unwrap_or_else(Dom::create_div)
}

/// The dictionaries under the licences of the app (About): the name, its people and its licence, and the texts on a press.
#[must_use]
pub fn licence_rows(spelling: &RefAny) -> Vec<Dom> {
    with(spelling, |s| {
        let installed = s.installed();
        CATALOG
            .into_iter()
            .filter(|spec| installed.contains(&spec.id))
            .map(|spec| {
                let mut lines = vec![
                    text(format!("{}, {}", spec.authors, spec.licence)),
                    Dom::create_div().with_css("padding-top: 4px;").with_child(button(spelling, "spell-licence", &format!("about-{}", spec.id), Act::Licence(spec.id))),
                ];
                if s.licence == Some(spec.id) {
                    lines.push(licence_dom(s, spec));
                }
                row(
                    spec.name_key,
                    Dom::create_div().with_css("flex-grow: 1; min-width: 0px; font-size: 13px; overflow-wrap: anywhere;").with_children(DomVec::from_vec(lines)),
                )
            })
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
#[path = "spelling_test.rs"]
mod spelling_test;
