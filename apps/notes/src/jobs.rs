//! The storage jobs on azul `Thread`s and what their answers do; the
//! note's life around them: open, new, save (debounced, on switching notes,
//! on closing), versions, external edits, images.

use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration as StdDuration, Instant},
};

use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    error::ResultRawImageDecodeImageError,
    image::{ImageRef, RawImage},
    task::{
        Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg, Timer,
        TimerId,
    },
    time::{Duration, SystemTimeDiff},
    vec::U8VecRef,
};
use azlin_together_ui::program::Found;
use azul_appkit::{
    arrive::{file_label, Opened, Refusal},
    l10n::{t, t_args, t_phrase, Arg},
};
use azul_storage::Drive;

use crate::{
    arrive, editor,
    model::{self, Note, Scope},
    store::{self, Job, Marking, Outcome, SaveJob},
    AppState, Overlay, Status,
};

/// A thread's start data, taken out once.
struct JobInit {
    drive: Option<Arc<dyn Drive>>,
    job: Option<Job>,
}

/// A thread's answer, taken out once by the write-back.
struct Done {
    outcome: Option<Outcome>,
}

/// Runs on a worker thread: the blocking storage job, then its answer to
/// the UI thread.
extern "C" fn job_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let taken = init.downcast_mut::<JobInit>().and_then(|mut init| {
        let drive = init.drive.take()?;
        let job = init.job.take()?;
        Some((drive, job))
    });
    let Some((drive, job)) = taken else {
        return;
    };
    let outcome = store::run_job(&*drive, job);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_job_done,
        RefAny::new(Done {
            outcome: Some(outcome),
        }),
    )));
}

/// Starts `job` on a thread of its own.
pub fn spawn(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, job: Job) {
    state.running += 1;
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit {
                drive: Some(state.drive.clone()),
                job: Some(job),
            }),
            app.clone(),
            job_thread,
        ),
    );
}

/// The settings file's key of the page that was open last.
pub const LAST_PAGE: &str = "last_page";
/// The settings file's keys of the page list's order.
pub const SORT_BY: &str = "sort_by";
pub const SORT_DOWN: &str = "sort_descending";

/// How long after a failed save the unsaved pages are tried again.
const RETRY_AFTER: StdDuration = StdDuration::from_secs(10);

/// The page list's order goes into the settings file.
pub fn keep_sort(info: &mut CallbackInfo, state: &AppState) {
    azul_appkit::ui::set_value(&state.kit, info, SORT_BY, state.query.sort.name());
    azul_appkit::ui::set_value(&state.kit, info, SORT_DOWN, &state.query.descending.to_string());
}

/// The page that was open last, if it is still there and not in the Trash.
fn last_page(state: &AppState) -> Option<String> {
    let mut kit = state.kit.clone();
    let id = kit
        .downcast_ref::<azul_appkit::ui::Kit>()
        .and_then(|k| k.settings.get(LAST_PAGE).map(str::to_string))?;
    let there = state.library.get(&id).is_some_and(|n| !n.is_trashed());
    (there && !state.args.app.sample).then_some(id)
}

// ==== Startup, the autosave clock, focus and close ====

/// The window exists: load the library (the sample first with `--sample`)
/// and start the autosave clock.
pub extern "C" fn on_startup(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let state = &mut *guard;
    // The kit's part of the start: the `--shot` screenshot timer.
    azul_appkit::ui::on_window_created(&state.kit, &mut info);
    // The files and texts other apps open with AzNotes or share to it (the types it opens are declared in scripts/demo_apps.toml): the request
    // that started the app waits for this handler and arrives when it is set.
    info.set_open_handler(app.clone(), on_open);
    let job = if state.args.app.sample {
        Job::Seed {
            files: crate::sample::sample_files(azul_storage::time::now_unix(), &azul_appkit::l10n::locale()),
        }
    } else {
        Job::Load
    };
    spawn(&mut info, &app, state, job);
    azul_appkit::spelling::attach(&state.spelling, &mut info, &app, editor::SPELLING);
    let timer = Timer::create(app.clone(), autosave_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(250)));
    info.add_timer(TimerId::unique(), timer);
    Update::DoNothing
}

/// How long nobody types until the window says the small things of a saved page (its words, when it was edited).
const REST: StdDuration = StdDuration::from_secs(2);

/// Every 250 ms: the edited notes are saved once the typing paused for the
/// autosave delay. The window is not built for a save that is done by the next tick: a long page takes longer to build than to save, and
/// the pauses of a person who types are short.
extern "C" fn autosave_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let state = &mut *guard;
    azlin_together_ui::program::follow(state, &mut info.callback_info, &app);
    mark_files(&mut info.callback_info, &app, state);
    let pause = StdDuration::from_millis(state.settings.autosave_ms);
    let retry = state.retry_at.is_some_and(|at| Instant::now() >= at);
    let due = retry || state.last_edit.is_some_and(|t| t.elapsed() >= pause);
    if !due {
        let is_slow = !state.saving.is_empty() && crate::ui_sidebar::is_outdated(state);
        let rests = state.behind_since.is_some_and(|since| since.elapsed() >= REST);
        return if is_slow || rests {
            TimerCallbackReturn::continue_and_refresh_dom()
        } else {
            TimerCallbackReturn::continue_unchanged()
        };
    }
    state.last_edit = None;
    state.retry_at = None;
    if save_all(&mut info.callback_info, &app, state, false) {
        return TimerCallbackReturn::continue_unchanged();
    }
    let has_all_saved = state.saving.is_empty() && !state.library.notes.iter().any(|n| n.dirty);
    if has_all_saved && state.status == Status::Editing {
        // A letter was typed and taken away: the file says the same already.
        state.status = Status::Saved;
        state.behind_since = Some(Instant::now());
    }
    if retry && matches!(state.status, Status::Error(_)) && !state.library.notes.iter().any(|n| n.dirty) {
        // Every page is in its file (only a version was not written): nothing is left to say.
        state.status = Status::Saved;
        // and the next close asks again: what is typed from now on is saved first
        state.close_refused = false;
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    TimerCallbackReturn::continue_unchanged()
}

/// One-shot: the keyboard focus goes into the editor (a new note's body
/// exists only after the layout that follows its creation).
extern "C" fn focus_editor_tick(_data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    editor::focus_editor(&mut info.callback_info);
    TimerCallbackReturn::terminate_unchanged()
}

/// Puts the focus into the editor after the next layout.
pub fn focus_editor_soon(info: &mut CallbackInfo) {
    let timer = Timer::create(RefAny::new(()), focus_editor_tick, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(120)));
    info.add_timer(TimerId::unique(), timer);
}

/// The window got the focus: read what other programs changed.
pub extern "C" fn on_window_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let state = &mut *guard;
    if !state.loaded {
        return Update::DoNothing;
    }
    rescan(&mut info, &app, state);
    // words another app learned meanwhile count here too
    azul_appkit::spelling::refresh(&state.spelling, &mut info);
    Update::DoNothing
}

/// Moves notebooks in storage (a rename, a notebook sent to the Trash): the drive is read again only
/// once the answer is in.
pub fn spawn_move(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, moves: Vec<(String, String)>) {
    state.moving += 1;
    spawn(info, app, state, Job::MoveTrees { moves });
}

/// Reads the drive again: the notes whose file changed, the notes that are gone, the markers. Not while
/// a notebook moves: the drive is half changed then, and what it lists would put pages back.
pub fn rescan(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState) {
    if state.moving > 0 {
        return;
    }
    let known = state
        .library
        .notes
        .iter()
        .filter(|n| !n.saved.is_empty())
        .map(|n| (n.key(), n.file_modified))
        .collect();
    if state.scanning == 0 {
        state.touched_since_scan.clear();
    }
    state.scanning += 1;
    spawn(info, app, state, Job::Rescan { known });
}

/// The window is asked to close: unsaved notes are saved first (with a
/// version), and the window closes when the last save answered.
pub extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let state = &mut *guard;
    if state.close_refused {
        // The status said that the pages cannot be saved, and the user closes all the same.
        azlin_together_ui::program::window_closes(state);
        return Update::DoNothing;
    }
    save_all(&mut info, &app, state, true);
    if nothing_on_the_way(state.saving.len(), state.moving) {
        // Nothing on the way (a dirty note whose file already says the
        // same is clean now): the close goes ahead.
        azlin_together_ui::program::window_closes(state);
        return Update::DoNothing;
    }
    // The veto of the close (every backend honors it); the last save's
    // answer closes the window.
    state.closing = true;
    info.prevent_window_close();
    Update::RefreshDom
}

/// Whether the window may go: no page on its way to the drive (`saving`), no notebook half moved (`moving`).
#[must_use]
pub const fn nothing_on_the_way(saving: usize, moving: usize) -> bool {
    saving == 0 && moving == 0
}

/// Whether what a read of the drive brought of page `id` may be older than what the window has: it was written
/// or deleted here since the read began (`touched`), or its save is under way (`saving`; that save itself looks
/// whether another device wrote the file).
#[must_use]
pub fn window_text_is_newer(id: &str, touched: &BTreeSet<String>, saving: &BTreeSet<String>) -> bool {
    touched.contains(id) || saving.contains(id)
}

// ==== Saving ====

/// Starts the save of note `id` when it is dirty and no save of it is on
/// the way (that one's answer saves again when the note changed since), and
/// no notebook moves: the move would copy the old file over the new one
/// (its answer saves again too).
/// Returns whether a save started.
pub fn save_note(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, id: &str, version: bool) -> bool {
    if state.moving > 0 || state.saving.contains(id) {
        return false;
    }
    let now = azul_storage::time::now_unix();
    let every = state.settings.version_minutes * 60;
    let last = state.last_version.get(id).copied().unwrap_or(0);
    let Some(note) = state.library.get_mut(id) else {
        return false;
    };
    if !note.dirty {
        return false;
    }
    if let Some(mark) = state.shared.saving(id, &note.doc) {
        note.meta.set_text_mark(mark);
    }
    let text = note.to_file();
    if text == note.saved && note.moved_from.is_none() {
        note.dirty = false;
        return false;
    }
    let keep_version = version || now.saturating_sub(last) >= every;
    let move_assets = note.moved_from.as_deref().and_then(model::parse_note_key).map(|(old_notebook, id)| {
        (model::assets_prefix(&old_notebook, &id), note.assets_prefix())
    });
    let job = Job::Save(SaveJob {
        id: note.id.clone(),
        key: note.key(),
        text,
        base: note.saved.clone(),
        generation: note.generation,
        old_key: note.moved_from.clone(),
        move_assets,
        version: keep_version.then(|| model::history_key(id, now)),
    });
    if keep_version {
        state.last_version.insert(id.to_string(), now);
    }
    state.saving.insert(id.to_string());
    state.status = Status::Saving;
    spawn(info, app, state, job);
    true
}

/// The files of the pages that others write in, too, say from which text they were made, before somebody goes on in them who does not take part.
fn mark_files(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState) {
    if state.retry_at.is_some() {
        return;
    }
    for id in std::mem::take(&mut state.unmarked) {
        if state.moving > 0 || state.saving.contains(&id) {
            state.unmarked.insert(id);
            continue;
        }
        // (A page with changes is written anyway, and says it then.)
        let Some(note) = state.library.get(&id).filter(|note| !note.dirty && note.moved_from.is_none()) else { continue };
        let (text, base) = (note.to_file(), note.saved.clone());
        if text != base {
            let job = Job::Mark { id: id.clone(), key: note.key(), base, text };
            state.saving.insert(id);
            spawn(info, app, state, job);
        }
    }
}

/// Saves every dirty note. Returns whether a save started.
pub fn save_all(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, version: bool) -> bool {
    let dirty: Vec<String> = state
        .library
        .notes
        .iter()
        .filter(|n| n.dirty)
        .map(|n| n.id.clone())
        .collect();
    let mut started = false;
    for id in dirty {
        started |= save_note(info, app, state, &id, version);
    }
    started
}

// ==== Opening notes ====

/// Asks for the images of the open note that are not loaded yet.
pub fn request_images(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState) {
    let Some(note) = state.open_note() else {
        return;
    };
    let keys: Vec<String> = note
        .doc
        .image_srcs()
        .iter()
        .filter_map(|src| store::image_key(&note.notebook, src.as_str()))
        .filter(|key| !state.images_requested.contains(key))
        .collect();
    if keys.is_empty() {
        return;
    }
    state.images_requested.extend(keys.iter().cloned());
    spawn(info, app, state, Job::Images { keys });
}

/// Opens note `id` in the editor: the note that was open is saved (with a
/// version), the editor's old content and caret go.
pub fn open_note(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, id: &str) {
    if state.open.as_deref() == Some(id) {
        return;
    }
    if let Some(previous) = state.open.clone() {
        save_note(info, app, state, &previous, true);
    }
    if state.library.get(id).is_none() {
        return;
    }
    state.open = Some(id.to_string());
    azul_appkit::ui::set_value(&state.kit, info, LAST_PAGE, id);
    // The editor starts over on the note's document: its own history, its
    // caret at the start.
    let doc = state
        .library
        .get(id)
        .map_or_else(azul::widgets::RichTextDoc::create, |n| n.doc.clone());
    state.editor = editor::state_for(&doc);
    azul_appkit::spelling::opened(&state.spelling, info, 0, &state.editor);
    // the history shown is the history of the page that was open
    state.history = None;
    println!("AZNOTES_OPEN {id}");
    request_images(info, app, state);
    if state.shared.share.open {
        // (As when the sheet opens: what others will get is what the file has now.)
        rescan(info, app, state);
    }
}

/// The notebook a new note goes into: the one shown, else the default.
fn notebook_for_new(state: &AppState) -> String {
    match &state.query.scope {
        Scope::Notebook(path) => path.clone(),
        _ => model::DEFAULT_NOTEBOOK.to_string(),
    }
}

/// Creates a note in the shown notebook (tagged with the shown tag, pinned
/// in Pinned), opens it, and puts the focus into its body.
/// A fresh note id (the note's file name in the drive): random, so no launch
/// reuses another's (`Uuid::v4` is a process-local marker sequence).
#[must_use]
pub fn new_note_id() -> String {
    azul::uuid::Uuid::from_seed(azul_storage::ids::random_seed()).as_str().to_string()
}

pub fn new_note(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState) {
    let id = new_note_id();
    let now = azul_storage::time::now_unix();
    let mut note = Note::new(&id, &notebook_for_new(state), now);
    match &state.query.scope {
        // In a tag's list the new note starts with the tag in its text.
        Scope::Tag(tag) => {
            note.doc = azul::widgets::RichTextDoc::create_from_markdown(format!("#{tag}\n"));
            note.adopt_text();
        }
        Scope::Pinned => note.meta.pinned = true,
        Scope::Trash => state.query.scope = Scope::All,
        _ => {}
    }
    state.query.search.clear();
    state.library.upsert(note);
    state.overlay = Overlay::None;
    println!("AZNOTES_NEW {id}");
    open_note(info, app, state, &id);
    state.last_edit = Some(std::time::Instant::now());
    focus_editor_soon(info);
}

/// Text files arrive - dropped on the window, picked in File's "Import a file": each becomes a page of the shown notebook
/// ([`open_arrivals`]).
pub fn open_text_files(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, paths: &[std::path::PathBuf]) {
    open_arrivals(info, app, state, paths, &[], Vec::new(), 0);
}

/// The system asks the app to open something (`set_open_handler`: "Open with", "Share to"): its files and shared texts become pages like a
/// drop's, the files that did not arrive and the items the engine left out are named in the notice. A link is none of AzNotes' business (it
/// declares no scheme).
extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let opened = azul_appkit::arrive::opened(&info);
    if opened.is_empty() {
        return Update::DoNothing;
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let state = &mut *guard;
    println!(
        "AZNOTES_OPEN_REQUEST files {} texts {} failed {} launched {}",
        opened.files.len(),
        opened.texts.len(),
        opened.failed.len(),
        u8::from(opened.launched_app)
    );
    if state.loaded {
        open_opened(&mut info, &app, state, &opened);
    } else {
        // the request that started the app comes before the library is read: a page made now would be lost to the load
        state.pending_open.push(opened);
    }
    Update::RefreshDom
}

/// The pages of one request of the system.
fn open_opened(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, opened: &Opened) {
    let said: Vec<String> = opened.failures().iter().map(t_phrase).collect();
    let skipped = usize::try_from(opened.skipped).unwrap_or(usize::MAX);
    open_arrivals(info, app, state, &opened.files, &opened.texts, said, skipped);
}

/// What arrives becomes pages of the shown notebook: the text files (`arrive.rs` decides which, how large, how many) and the texts shared to
/// the app, each its own page, the last one opens and all are saved. `said` is what the notice says besides (the files that did not arrive),
/// `skipped` how many items the system's request left out. What was refused is named in the notice with its reason; nothing is cut.
fn open_arrivals(
    info: &mut CallbackInfo,
    app: &RefAny,
    state: &mut AppState,
    files: &[std::path::PathBuf],
    texts: &[String],
    mut said: Vec<String>,
    skipped: usize,
) {
    let now = azul_storage::time::now_unix();
    let notebook = notebook_for_new(state);
    // a shared text with nothing in it is nothing to make a page of
    let texts: Vec<&String> = texts.iter().filter(|text| !text.trim().is_empty()).collect();
    let mut pages: Vec<(String, Result<arrive::Page, Refusal>)> = files
        .iter()
        .take(arrive::MAX_FILES)
        .map(|path| (file_label(path), arrive::read_page(path)))
        .collect();
    let room = arrive::MAX_FILES.saturating_sub(pages.len());
    pages.extend(
        texts
            .iter()
            .take(room)
            .map(|text| (t("aznotes-shared-text"), arrive::shared_text_page(text))),
    );
    let mut made: Vec<String> = Vec::new();
    for (name, page) in pages {
        match page {
            Ok(page) => {
                let id = new_note_id();
                state
                    .library
                    .upsert(Note::arrived(&id, &notebook, &page.markdown, page.modified, now));
                println!("AZNOTES_ARRIVED {id} {name}");
                made.push(id);
            }
            Err(refusal) => {
                eprintln!("AzNotes: {name} was not opened: {refusal:?}");
                said.push(t_phrase(&refusal.phrase(&name)));
            }
        }
    }
    let left_out = (files.len() + texts.len()).saturating_sub(arrive::MAX_FILES) + skipped;
    if left_out > 0 {
        said.push(t_args(
            "aznotes-open-left-out",
            &[("count", Arg::from(left_out)), ("limit", Arg::from(arrive::MAX_FILES))],
        ));
    }
    if let Some(last) = made.last().cloned() {
        // The pages are in the shown notebook; a tag's list, the Pinned list or the Trash does not
        // hold them, so the notebook is shown instead.
        if !matches!(state.query.scope, Scope::All | Scope::Notebook(_)) {
            state.query.scope = Scope::Notebook(notebook);
        }
        state.query.search.clear();
        state.overlay = Overlay::None;
        open_note(info, app, state, &last);
        for id in &made {
            save_note(info, app, state, id, false);
        }
        said.insert(0, t_args("aznotes-opened", &[("count", Arg::from(made.len()))]));
    }
    state.notice = said.join("; ");
}

/// The first page the sidebar lists for the current query.
fn first_listed(state: &AppState) -> Option<String> {
    crate::ui_sidebar::pages_listed(state)
        .first()
        .map(|&i| state.library.notes[i].id.clone())
}

// ==== Answers ====

/// A thread's answer arrives on the UI thread.
extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(outcome) = msg
        .downcast_mut::<Done>()
        .and_then(|mut done| done.outcome.take())
    else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let state = &mut *guard;
    state.running = state.running.saturating_sub(1);
    apply(&mut info, &handle, state, outcome)
}

/// Puts the text of the file `key`, one of two of a page, into the page's history.
fn keep_version(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, key: &str, time: u64, text: String) {
    if let Some((_, id)) = model::parse_note_key(key) {
        spawn(info, app, state, Job::KeepVersion { id, time, text });
    }
}

/// Another device wrote `file`, a text of a page that others may have open: what it changed goes in beside what they did. `mine`: the page
/// as the library has it; the page the window shows is taken from its editor.
fn put_together(info: &CallbackInfo, state: &mut AppState, file: &Note, mine: Option<&azul::widgets::RichTextDoc>) -> Found {
    let mark = file.meta.text_mark();
    if state.open.as_deref() == Some(file.id.as_str()) {
        state.shared.take_file(&file.id, &mut state.editor, *info, &file.doc, mark)
    } else {
        state.shared.with_file(&file.id, &file.doc, mark, mine)
    }
}

/// A note read from a file, dated by it.
fn note_of(file: &store::FileText) -> Option<Note> {
    let mut note = Note::from_file(&file.key, &file.text, file.modified)?;
    note.file_modified = file.modified;
    Some(note)
}

#[allow(clippy::too_many_lines)]
fn apply(info: &mut CallbackInfo, app: &RefAny, state: &mut AppState, outcome: Outcome) -> Update {
    match outcome {
        Outcome::Loaded {
            files,
            markers,
            errors,
        } => {
            let (files, others) = store::one_file_per_page(files);
            for file in &files {
                if let Some(note) = note_of(file) {
                    state.library.upsert(note);
                }
            }
            for other in others {
                keep_version(info, app, state, &other.key, other.modified, other.text);
            }
            state.library.notebooks.extend(markers);
            for path in state.library.notebook_paths() {
                state.nav.expanded.insert(path);
            }
            state.loaded = true;
            if !errors.is_empty() {
                state.notice = errors.join("; ");
            }
            println!("AZNOTES_LOADED {}", state.library.notes.len());
            let wanted = state
                .args
                .note
                .clone()
                .filter(|id| state.library.get(id).is_some())
                .or_else(|| last_page(state))
                .or_else(|| first_listed(state));
            if let Some(id) = wanted {
                open_note(info, app, state, &id);
            }
            // what the system sent while the library was being read
            for opened in std::mem::take(&mut state.pending_open) {
                open_opened(info, app, state, &opened);
            }
            // `--screen history` starts with the history of the first page open
            if state.args.screen == crate::args::Screen::History {
                crate::ui_history::show_history(info, app, state);
            }
            Update::RefreshDom
        }
        Outcome::Rescanned {
            changed,
            removed,
            markers,
            errors,
        } => {
            let mut any = false;
            state.scanning = state.scanning.saturating_sub(1);
            for file in &changed {
                let Some(note) = note_of(file) else { continue };
                if window_text_is_newer(&note.id, &state.touched_since_scan, &state.saving) {
                    continue;
                }
                let open = state.open.as_deref() == Some(note.id.as_str());
                // A second file of the page (moved on one device, edited on another): the newer one is the
                // page, the other's text a version of it.
                let second = state
                    .library
                    .get(&note.id)
                    .filter(|mine| !mine.dirty && mine.key() != note.key() && !removed.contains(&mine.key()))
                    .map(|mine| (mine.file_modified, mine.key(), mine.saved.clone()));
                if let Some((modified, key, text)) = second {
                    // The same text at two places is a move on its way: only another text is worth a word, and one word, though the
                    // second file is found at every look.
                    let differs = Note::from_file(&key, &text, modified).is_some_and(|other| other.doc != note.doc);
                    if differs && state.second_files_said.insert((note.id.clone(), key.clone(), modified)) {
                        state.notice = t_args("aznotes-changed-on-disk", &[("title", Arg::from(note.shown_title()))]);
                        any = true;
                    }
                    if (note.file_modified, note.key()) < (modified, key.clone()) {
                        keep_version(info, app, state, &file.key, file.modified, file.text.clone());
                        continue;
                    }
                    keep_version(info, app, state, &key, modified, text);
                }
                match state.library.get(&note.id) {
                    Some(mine) if mine.dirty && !state.shared.has(&note.id) => {
                        state.notice = azul_appkit::l10n::t_args(
                            "aznotes-changed-on-disk",
                            &[("title", azul_appkit::l10n::Arg::from(mine.shown_title()))],
                        );
                    }
                    Some(mine) if mine.saved == note.saved && mine.key() == note.key() => {}
                    _ => {
                        // Others write in it, too: what the file has goes in beside what they did.
                        let mut note = note;
                        let mine = state.library.get(&note.id).map(|mine| (mine.key(), mine.file_modified, mine.saved.clone(), mine.doc.clone()));
                        let found = put_together(info, state, &note, mine.as_ref().map(|mine| &mine.3));
                        let is_new = matches!(found, Found::New(_));
                        match found {
                            Found::Alone => {
                                if open {
                                    state.editor = editor::state_for(&note.doc);
                                    azul_appkit::spelling::opened(&state.spelling, info, 0, &state.editor);
                                }
                            }
                            Found::Known(doc) | Found::New(doc) => {
                                // (The file is written again only when it lacks something: two devices would never come to an end.)
                                if doc.to_markdown() != note.doc.to_markdown() {
                                    note.dirty = true;
                                    state.last_edit = state.last_edit.or_else(|| Some(Instant::now()));
                                }
                                note.doc = doc;
                                note.adopt_text();
                            }
                        }
                        // What it was before two files became one can be had back.
                        if let Some((key, modified, text, _)) = mine.filter(|_| is_new) {
                            keep_version(info, app, state, &key, modified, text);
                        }
                        let id = note.id.clone();
                        state.library.upsert(note);
                        if is_new {
                            state.shared.replaced(&id);
                        }
                        any = true;
                    }
                }
            }
            for key in removed {
                let gone: Vec<String> = state
                    .library
                    .notes
                    .iter()
                    .filter(|n| n.key() == key && !n.dirty)
                    .map(|n| n.id.clone())
                    .collect();
                for id in gone {
                    state.library.notes.retain(|n| n.id != id);
                    if state.open.as_deref() == Some(id.as_str()) {
                        state.open = None;
                    }
                    any = true;
                }
            }
            let before = state.library.notebooks.len();
            state.library.notebooks.extend(markers);
            any |= state.library.notebooks.len() != before;
            if !errors.is_empty() {
                state.notice = errors.join("; ");
                any = true;
            }
            if any && state.open.is_none() {
                if let Some(id) = first_listed(state) {
                    open_note(info, app, state, &id);
                }
            }
            crate::refresh_if(any)
        }
        Outcome::Marked { id, text, modified, result } => {
            state.saving.remove(&id);
            match result {
                Ok(Marking::Written) => {
                    state.touched_since_scan.insert(id.clone());
                    if let Some(note) = state.library.get_mut(&id) {
                        (note.saved, note.file_modified) = (text, modified);
                    }
                }
                // What the other device wrote goes into the page.
                Ok(Marking::ChangedElsewhere) => rescan(info, app, state),
                Err(e) => {
                    eprintln!("[aznotes] {id}: {e}");
                    state.unmarked.insert(id);
                    state.retry_at = Some(Instant::now() + RETRY_AFTER);
                }
            }
            // (A save that was due meanwhile did not begin.)
            if state.last_edit.is_none() && state.library.notes.iter().any(|note| note.dirty) {
                state.last_edit = Some(Instant::now());
            }
            if state.closing {
                // An edit that came in meanwhile is saved first.
                save_all(info, app, state, true);
                if nothing_on_the_way(state.saving.len(), state.moving) {
                    info.close_window();
                }
            }
            Update::DoNothing
        }
        Outcome::Saved {
            id,
            key,
            text,
            generation,
            modified,
            elsewhere,
            written,
            result,
        } => {
            state.saving.remove(&id);
            state.touched_since_scan.insert(id.clone());
            match result {
                Ok(()) => {
                    let is_shared = state.shared.has(&id);
                    if let Some(note) = state.library.get_mut(&id) {
                        // (Another device had opened the page to others, and its file said so.)
                        if let Some(mark) = crate::markdown::mark_in(&text).filter(|_| !is_shared) {
                            note.meta.set_text_mark(mark);
                        }
                        note.saved = text;
                        note.file_modified = modified;
                        if note.key() == key {
                            note.moved_from = None;
                        }
                        if note.generation == generation {
                            note.dirty = false;
                        }
                    }
                    // Others have the page open: the words go into it, as those of a file that is found at a look. The next save writes both.
                    for other in elsewhere.iter().filter(|_| is_shared) {
                        let Some(file) = Note::from_file(&key, other, modified) else { continue };
                        let mine = state.library.get(&id).map(|mine| mine.doc.clone());
                        let (doc, is_new) = match put_together(info, state, &file, mine.as_ref()) {
                            Found::Alone => continue,
                            Found::Known(doc) => (doc, false),
                            Found::New(doc) => (doc, true),
                        };
                        if let Some(note) = state.library.get_mut(&id).filter(|note| note.doc != doc) {
                            note.doc = doc;
                            note.adopt_text();
                            note.dirty = true;
                        }
                        if is_new {
                            state.shared.replaced(&id);
                        }
                    }
                    if !elsewhere.is_empty() {
                        let title = state.library.get(&id).map(Note::shown_title).unwrap_or_default();
                        state.notice = t_args("aznotes-changed-on-disk", &[("title", Arg::from(title))]);
                    }
                    println!("AZNOTES_SAVED {id} {key}");
                    let dirty = state.library.notes.iter().any(|n| n.dirty);
                    if !dirty {
                        state.close_refused = false;
                    }
                    state.status = if dirty { Status::Editing } else { Status::Saved };
                    // An edit that came in while this save ran (or a note the
                    // autosave skipped because its save was on the way) is
                    // saved on the next pause.
                    if dirty && state.last_edit.is_none() {
                        state.last_edit = Some(std::time::Instant::now());
                    }
                    if state.closing {
                        // Edits that came in meanwhile are saved too; the
                        // window closes once nothing is on the way.
                        if dirty {
                            save_all(info, app, state, true);
                        }
                        if nothing_on_the_way(state.saving.len(), state.moving) {
                            info.close_window();
                        }
                    }
                    // (The history lists the version this save may have kept.)
                    let says_something_new = if dirty {
                        crate::ui_sidebar::has_other_rows(state)
                    } else {
                        crate::ui_sidebar::is_outdated(state)
                    };
                    if state.history.is_none() && elsewhere.is_empty() && !says_something_new {
                        state.behind_since = Some(Instant::now());
                        return Update::DoNothing;
                    }
                }
                Err(e) => {
                    eprintln!("[aznotes] saving {key} failed: {e}");
                    // The page is in its file and only its version is not: the next save must not take this
                    // text for one another device wrote.
                    if let Some(note) = state.library.get_mut(&id).filter(|n| written && n.moved_from.is_none()) {
                        note.saved = text;
                        note.file_modified = modified;
                    }
                    if state.closing {
                        state.closing = false;
                        state.close_refused = true;
                        state.notice = t_args("aznotes-close-not-saved", &[("why", Arg::from(e.as_str()))]);
                    }
                    state.status = Status::Error(e);
                    state.retry_at = Some(Instant::now() + RETRY_AFTER);
                }
            }
            Update::RefreshDom
        }
        Outcome::Deleted { id, result } => {
            if let Err(e) = result {
                state.notice = azul_appkit::l10n::t_args(
                    "aznotes-delete-failed",
                    &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                );
            }
            state.library.notes.retain(|n| n.id != id);
            Update::RefreshDom
        }
        Outcome::Moved { result } => {
            state.moving = state.moving.saturating_sub(1);
            // What was edited while the files moved is saved now.
            if state.moving == 0 && state.library.notes.iter().any(|n| n.dirty) {
                save_all(info, app, state, state.closing);
            }
            if state.closing && nothing_on_the_way(state.saving.len(), state.moving) {
                info.close_window();
            }
            match result {
                Ok(_) => Update::DoNothing,
                Err(why) => {
                    // the memory moved and the files did not: read the drive again, which puts the pages back
                    state.notice =
                        azul_appkit::l10n::t_args("aznotes-move-failed", &[("why", azul_appkit::l10n::Arg::from(why))]);
                    rescan(info, app, state);
                    Update::RefreshDom
                }
            }
        }
        Outcome::Done { what, result } => match result {
            Ok(()) => Update::DoNothing,
            Err(e) => {
                state.notice = azul_appkit::l10n::t_args(
                    "aznotes-write-failed",
                    &[("what", azul_appkit::l10n::Arg::from(what.to_string())), ("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                );
                Update::RefreshDom
            }
        },
        Outcome::History {
            id,
            versions,
            result,
        } => {
            if let Some(view) = state.history.as_mut().filter(|h| h.id == id) {
                view.versions = versions;
                view.loading = false;
                view.error = result.err().unwrap_or_default();
            }
            Update::RefreshDom
        }
        Outcome::Version { id, key, result } => {
            if let Some(view) = state.history.as_mut().filter(|h| h.id == id) {
                let selected = view.selected.and_then(|i| view.versions.get(i)).map(|v| v.key.clone());
                if selected.as_deref() == Some(key.as_str()) {
                    match result {
                        Ok(text) => view.text = Some(text),
                        Err(e) => view.error = e,
                    }
                }
            }
            Update::RefreshDom
        }
        Outcome::Imported {
            id,
            at,
            images,
            errors,
        } => {
            if !errors.is_empty() {
                state.notice = errors.join("; ");
            }
            let now = azul_storage::time::now_unix();
            let open = state.open.as_deref() == Some(id.as_str());
            if let Some(note) = state.library.get_mut(&id) {
                let mut after = at.min(note.doc.blocks.len().saturating_sub(1));
                for (src, alt) in images {
                    let image = azul::widgets::RichImage {
                        src: src.into(),
                        alt: alt.into(),
                    };
                    let block = azul::widgets::RichBlock::create(
                        azul::widgets::RichBlockKind::Image(image),
                        azul::vec::RichRunVec::from_vec(Vec::new()),
                    );
                    after = note.doc.insert_after(after, block);
                }
                note.touch(now);
                note.refresh();
                state.last_edit = Some(std::time::Instant::now());
            }
            // The open note's editor takes the pictures as one undoable step.
            if open {
                if let Some(doc) = state.library.get(&id).map(|n| n.doc.clone()) {
                    let _ = state.editor.replace_doc(*info, doc);
                    azul_appkit::spelling::typed(&state.spelling, info, 0, &state.editor);
                }
            }
            request_images(info, app, state);
            Update::RefreshDom
        }
        Outcome::Images { images, errors } => {
            for e in errors {
                eprintln!("[aznotes] image: {e}");
            }
            for (key, bytes) in images {
                if let ResultRawImageDecodeImageError::Ok(raw) =
                    RawImage::decode_image_bytes_any(U8VecRef::from(bytes.as_slice()))
                {
                    if let Some(image) = ImageRef::create_rawimage(raw).into_option() {
                        state.images.insert(key, image);
                    }
                }
            }
            Update::RefreshDom
        }
    }
}

#[cfg(test)]
#[path = "jobs_test.rs"]
mod jobs_test;
