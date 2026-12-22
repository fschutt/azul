//! A PowerPoint file opens in two phases, and the window waits for neither.
//!
//! The first job reads the file and its first slides ([`azoffice::pptx_peek::first_slides`]). The window shows them at once as a deck of
//! its own; the slide list says how many more are loading. The second job reads the whole file ([`azoffice::pptx_read::read`]), maps it
//! to a deck and writes it into the data tree. When it is done, the whole deck replaces the first slides: the slide on the canvas stays
//! where it was.
//!
//! Both jobs are on the board of the status bar: it says "Opening ..." with the progress, and Cancel stops them. A job that cannot be
//! stopped inside the reader runs on without the window waiting for it. The window says "Cancelled." and ignores what it makes.
//!
//! THE RULE FOR EDITS. A deck that shows the first slides is read-only until the whole file has replaced it: the canvas has no editing
//! (no text boxes to type in, no adorner to move things with), the commands that change the deck or write it are refused, the deck is
//! never written, and it counts as unchanged. The status bar says why. What is edited on a part of a file would be lost when the whole
//! file arrives, and what is written from it would be a part of the file.
//!
//! What stays on the UI thread, and why. The deck model is plain data, so the workers map the file to the deck and write it. The pictures
//! are decoded into `ImageRef`, an azul type: the UI thread decodes them a few at a time on a timer, and a picture that is not decoded
//! yet is drawn as a placeholder.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use azoffice::{
    package::{Refusal, STANDARD},
    pptx_peek,
};
use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    task::{Timer, TimerId},
    time::{Duration as AzDuration, SystemTimeDiff},
    widgets::StatusBarSegment,
};
use azul_appkit::{
    job::{Failure, JobId, Outcome, Stop, Token},
    job_ui,
    l10n::{label, t, t_args, t_text, Arg},
    office_password::{Answer, PasswordAsk},
    phrase::Text,
};
use azul_storage::Drive;

use crate::{
    app::{AppState, Command, OpenDeck, Screen},
    commands, limits, office,
    storage::{self, OfficeImport},
    view_choice::Origin,
};

/// The message that says what the jobs do.
pub const VERB: &str = "kit-job-opening";

/// How many slides the first look holds.
pub const EASY_SLIDES: usize = 3;

/// A file below this size opens in one job: its first slides would show for a moment and be replaced.
pub const EASY_FROM_BYTES: usize = 256 << 10;

/// The most the opening of one file may take before the window gives up on it.
const OPEN_BUDGET: Duration = Duration::from_secs(600);

/// How long the UI thread decodes pictures before it lets the window draw.
pub const SLICE: Duration = Duration::from_millis(6);

/// One PowerPoint file that is opening.
pub struct Opening {
    /// Its number: the deck of the first slides names it (`OpenDeck::opening`).
    pub id: u64,
    /// The file's name, as the status line says it.
    pub name: String,
    /// The title the deck takes: the file's name without its extension.
    pub title: String,
    /// The id of the deck the file becomes: the first slides and the whole file are the same deck.
    pub deck_id: String,
    /// The file.
    pub path: PathBuf,
    /// The job that reads the file and its first slides, while it runs.
    pub first: Option<JobId>,
    /// The job of the whole file, while it runs.
    pub hard: Option<JobId>,
    /// The first slides are on the screen as the deck `deck_id`.
    pub shown: bool,
    /// How many slides the file lists, once the first look has counted them.
    pub total: usize,
}

/// Pictures that wait to be decoded for a deck.
pub struct Pictures {
    /// The deck they belong to.
    pub deck_id: String,
    /// The pictures (media key, file bytes), the next to decode last.
    pub pending: Vec<(String, Vec<u8>)>,
    /// How many slices were decoded: the window is rebuilt every few of them.
    pub slices: u32,
}

// ==== The rules (no window needed) ====

/// Whether a file of `len` bytes gets a first look of its own.
#[must_use]
pub const fn wants_first_slides(len: usize) -> bool {
    len >= EASY_FROM_BYTES
}

/// Whether the first slides that arrived are put on the screen: only while the whole file is still being read, and not twice.
#[must_use]
pub const fn first_slides_are_wanted(whole_pending: bool, shown: bool) -> bool {
    whole_pending && !shown
}

/// The slide on the canvas after the whole deck replaced the first slides: the one that was shown, or the last when the deck has fewer.
#[must_use]
pub const fn kept_slide(current: usize, slides: usize) -> usize {
    if current < slides {
        current
    } else {
        slides.saturating_sub(1)
    }
}

/// The slides the slide list says are still loading: those the file lists past the ones shown.
#[must_use]
pub const fn loading_more(total: usize, shown: usize) -> usize {
    total.saturating_sub(shown)
}

/// Whether the command changes the deck or writes it: refused while the deck is the first slides of a file that is opening. The commands
/// that only look (the view, the zoom, the slide on the canvas, the close) are not.
#[must_use]
pub fn edits_the_deck(cmd: &Command) -> bool {
    !matches!(
        cmd,
        Command::CloseDeck
            | Command::View(_)
            | Command::GoToSlide(_)
            | Command::Zoom(_)
            | Command::ZoomFit
            | Command::StopEditing
            | Command::RibbonTab(_)
    )
}

/// Decodes the pictures of `pending` (the next one last) for `budget`, at least one, and gives the decoded ones with their keys.
pub fn decode_some<T>(pending: &mut Vec<(String, Vec<u8>)>, budget: Duration, decode: impl Fn(&[u8]) -> Option<T>) -> Vec<(String, T)> {
    let started = Instant::now();
    let mut done = Vec::new();
    while let Some((key, bytes)) = pending.pop() {
        if let Some(image) = decode(&bytes) {
            done.push((key, image));
        }
        if started.elapsed() >= budget {
            break;
        }
    }
    done
}

// ==== The jobs ====

/// What the first job hands over.
struct FirstDone {
    /// The file's bytes: the second job reads them again, so the file is read from the disk once.
    bytes: Arc<Vec<u8>>,
    /// The first slides as a deck; `None` when they could not be read (the job of the whole file says why the file does not open).
    easy: Option<Easy>,
}

/// The first slides, mapped.
struct Easy {
    imported: office::Imported,
    /// How many slides the file lists.
    total: usize,
}

/// The first slides of the file in `bytes`, as a deck with the id `deck_id` and the title `title`.
fn first_slides(bytes: &[u8], deck_id: &str, title: &str) -> Option<Easy> {
    let peek = pptx_peek::first_slides(bytes, &STANDARD, EASY_SLIDES).ok()?;
    let mut deck_in = peek.read.deck;
    deck_in.title = title.to_string();
    let imported = office::from_office(&deck_in, deck_id, &mut azul_storage::ids::new_uuid);
    Some(Easy { imported, total: peek.slide_count_total })
}

/// The first job: the file is read from the disk, and its first slides are mapped.
fn read_first(path: &Path, deck_id: &str, title: &str, token: &Token) -> Result<FirstDone, Failure> {
    token.working("kit-job-word-reading");
    let bytes = azul_appkit::files::read_outside(path).map_err(|why| Failure::from(Text::plain(why)))?;
    token.check()?;
    let easy = if wants_first_slides(bytes.len()) { first_slides(&bytes, deck_id, title) } else { None };
    Ok(FirstDone { bytes: Arc::new(bytes), easy })
}

/// What the job of the whole file hands over.
enum Whole {
    /// The file is read, mapped and written into the data tree.
    Opened(OfficeImport),
    /// The file is protected, or the password was not its own: the refusal and the file's bytes, for the question.
    Asks { refusal: Refusal, bytes: Arc<Vec<u8>> },
}

/// Whether the refusal is a question for the person: a protected file asks for its password, a wrong password asks again.
#[must_use]
pub const fn asks_for_a_password(refusal: &Refusal) -> bool {
    matches!(refusal, Refusal::Encrypted | Refusal::WrongPassword)
}

/// The second job: the whole file is read and mapped, and the deck is written into the data tree. The token is looked at before and after
/// the reader, which cannot be stopped inside, and between the files. `password` is what the person typed for a protected file; it is
/// held by this job alone and gone when the job ends.
fn read_whole(drive: &dyn Drive, bytes: Arc<Vec<u8>>, deck_id: &str, title: String, password: Option<String>, token: &Token) -> Result<Whole, Failure> {
    token.check()?;
    token.working("kit-job-word-unpacking");
    let read = match storage::read_pptx_with(&bytes, title, deck_id, password.as_deref()) {
        Ok(read) => read,
        Err(refusal) if asks_for_a_password(&refusal) => return Ok(Whole::Asks { refusal, bytes }),
        Err(refusal) => return Err(Failure::from(Text::from(azul_appkit::office::refusal_phrase(&refusal)))),
    };
    token.check()?;
    token.working("kit-job-word-writing");
    storage::store_imported(drive, deck_id, &read.imported, storage::keeps_original(read.origin).then_some(bytes.as_slice()), token)?;
    let storage::PptxRead { imported, lost, origin } = read;
    Ok(Whole::Opened(OfficeImport { loaded: (Box::new(imported.deck), imported.media), lost, slides_cut: imported.slides_cut, origin }))
}

/// The part of the app the board's timer and the Cancel button tell.
fn job_hooks(app: &RefAny) -> job_ui::Hooks {
    job_ui::Hooks { app: app.clone(), on_stopped }
}

/// The status bar's part of the opening: the line of the job in front with its Cancel button, and the reason the shown deck is read-only.
/// Empty when nothing runs. The status bar adds it with one line.
#[must_use]
pub fn job_segments(app: &RefAny, st: &AppState) -> Vec<StatusBarSegment> {
    let mut segments = job_ui::segments(&st.board, Some(job_hooks(app)));
    if st.is_frozen() {
        segments.push(StatusBarSegment::create(label("azshow-read-only-opening")));
    }
    segments
}

/// Starts the jobs of the PowerPoint file at `path`.
pub fn begin(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, path: &Path) {
    if !st.can_open_more() {
        st.message = t_args("kit-doc-too-many", &[("count", Arg::from(limits::MAX_OPEN_DECKS))]);
        return;
    }
    st.next_opening += 1;
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let opening = Opening {
        id: st.next_opening,
        name,
        title: storage::title_of_path(path),
        deck_id: commands::new_deck_id(),
        path: path.to_path_buf(),
        first: None,
        hard: None,
        shown: false,
        total: 0,
    };
    let (file, deck_id, title) = (opening.path.clone(), opening.deck_id.clone(), opening.title.clone());
    let spec = job_ui::Spec { verb: VERB, subject: &opening.name, budget: Some(OPEN_BUDGET) };
    let work = move |token: &Token| read_first(&file, &deck_id, &title, token);
    let first = job_ui::spawn(info, app, &st.board, spec, work, on_first_done, Some(on_stopped));
    st.opening.push(Opening { first: Some(first), ..opening });
    st.message.clear();
}

/// The person closes the deck that shows the first slides: its opening is cancelled and the deck goes. `false` when no opening is for the
/// deck.
pub fn cancel_deck(st: &mut AppState, deck_id: &str) -> bool {
    let Some(at) = st.opening.iter().position(|o| o.deck_id == deck_id) else {
        return false;
    };
    drop_opening(st, at);
    true
}

/// Ends the opening `at`: its jobs are cancelled and its first slides are closed.
fn drop_opening(st: &mut AppState, at: usize) {
    let opening = st.opening.remove(at);
    for job in opening.first.into_iter().chain(opening.hard) {
        st.board.cancel(job);
    }
    if opening.shown {
        if let Some(index) = st.index_of(&opening.deck_id) {
            let _ = st.remove_deck(index);
            // The editor's frame says what the window has to say ("Cancelled.") whether a deck is left or not: its status bar is there
            // and the empty state offers a new presentation. The backstage has no place for a message.
            st.screen = Screen::Editor;
        }
    }
    st.pictures.retain(|p| p.deck_id != opening.deck_id);
}

/// A job of an opening was stopped from the outside (Cancel, the time budget): the whole opening ends, and the window says so.
fn on_stopped(app: &mut RefAny, _info: &mut CallbackInfo, job: JobId, stop: Stop) {
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return;
    };
    let st = &mut *guard;
    if let Some(at) = st.opening.iter().position(|o| o.first == Some(job) || o.hard == Some(job)) {
        st.message = t(stop.key());
        drop_opening(st, at);
    }
}

/// The file is read, and its first slides are mapped: they are shown, and the job of the whole file starts.
extern "C" fn on_first_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let Some((job, outcome)) = job_ui::finished::<FirstDone>(&mut msg, &st.board) else {
        return Update::DoNothing;
    };
    let Some(at) = st.opening.iter().position(|o| o.first == Some(job)) else {
        return Update::DoNothing;
    };
    st.opening[at].first = None;
    let first = match outcome {
        Outcome::Done(first) => first,
        Outcome::Stopped(stop) => {
            st.message = t(stop.key());
            drop_opening(st, at);
            return Update::RefreshDom;
        }
        Outcome::Failed(text) => {
            st.message = t_args("azshow-import-failed", &[("why", Arg::from(t_text(&text)))]);
            drop_opening(st, at);
            return Update::RefreshDom;
        }
    };
    if let Some(easy) = first.easy {
        if first_slides_are_wanted(true, st.opening[at].shown) && !show_first(st, &handle, &mut info, at, easy) {
            // no room for another deck: the file does not open
            drop_opening(st, at);
            return Update::RefreshDom;
        }
    }
    spawn_whole(st, &mut info, &handle, at, first.bytes, None);
    crate::flow_ui::arrive(st, &mut info, &handle);
    Update::RefreshDom
}

/// Puts the first slides on the screen as a deck that is read-only until the whole file replaces it. `false` when no deck can be opened.
fn show_first(st: &mut AppState, app: &RefAny, info: &mut CallbackInfo, at: usize, easy: Easy) -> bool {
    let Easy { imported, total } = easy;
    let opening = st.opening[at].id;
    let office::Imported { deck, media, .. } = imported;
    if !commands::open_deck_from(st, deck, std::collections::HashMap::new(), false, Origin::PowerPoint) {
        return false;
    }
    if let Some(shown) = st.deck_mut() {
        shown.opening = Some(opening);
    }
    st.opening[at].shown = true;
    st.opening[at].total = total;
    let deck_id = st.opening[at].deck_id.clone();
    start_pictures(st, info, app, &deck_id, media);
    true
}

/// Starts the job of the whole file, with the password the person typed when the file is protected.
fn spawn_whole(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, at: usize, bytes: Arc<Vec<u8>>, password: Option<String>) {
    let (deck_id, title, name) = (st.opening[at].deck_id.clone(), st.opening[at].title.clone(), st.opening[at].name.clone());
    let drive = Arc::clone(&st.drive);
    let spec = job_ui::Spec { verb: VERB, subject: &name, budget: Some(OPEN_BUDGET) };
    let work = move |token: &Token| read_whole(&*drive, bytes, &deck_id, title, password, token);
    let hard = job_ui::spawn(info, app, &st.board, spec, work, on_whole_done, Some(on_stopped));
    st.opening[at].hard = Some(hard);
}

/// The whole file is read, mapped and written.
extern "C" fn on_whole_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let Some((job, outcome)) = job_ui::finished::<Whole>(&mut msg, &st.board) else {
        return Update::DoNothing;
    };
    // an opening that was cancelled is gone: what its job made is thrown away
    let Some(at) = st.opening.iter().position(|o| o.hard == Some(job)) else {
        return Update::DoNothing;
    };
    st.opening[at].hard = None;
    match outcome {
        Outcome::Done(Whole::Opened(import)) => finish(st, &mut info, &handle, at, import),
        Outcome::Done(Whole::Asks { refusal, bytes }) => {
            // the opening ends here: the answer of the dialog starts a new one with the password
            let name = st.opening[at].name.clone();
            drop_opening(st, at);
            ask_for_password(st, &refusal, name, bytes);
        }
        Outcome::Stopped(stop) => {
            st.message = t(stop.key());
            drop_opening(st, at);
        }
        Outcome::Failed(text) => {
            st.message = t_args("azshow-import-failed", &[("why", Arg::from(t_text(&text)))]);
            drop_opening(st, at);
        }
    }
    crate::flow_ui::arrive(st, &mut info, &handle);
    Update::RefreshDom
}

/// Puts the question for the password of the file `name` on the screen. One question is open at a time: when another file asks while
/// the dialog is open, the file is not opened and the status line says to answer the first question and open it again.
pub fn ask_for_password(st: &mut AppState, refusal: &Refusal, name: String, bytes: Arc<Vec<u8>>) {
    if st.password_ask.is_some() {
        st.message = t_args("kit-office-password-busy", &[("name", Arg::from(name))]);
        return;
    }
    st.password_ask = PasswordAsk::from_refusal(refusal, name, bytes);
}

/// OK in the dialog: the file is opened again with the password, from the bytes the question kept (the disk is not read twice). The
/// first slides are not shown again: a protected file has none to show before it is open.
pub fn reopen(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, answer: Answer) -> Update {
    if !st.can_open_more() {
        st.message = t_args("kit-doc-too-many", &[("count", Arg::from(limits::MAX_OPEN_DECKS))]);
        return Update::RefreshDom;
    }
    let Answer { name, bytes, password } = answer;
    st.next_opening += 1;
    let path = PathBuf::from(&name);
    st.opening.push(Opening {
        id: st.next_opening,
        title: storage::title_of_path(&path),
        deck_id: commands::new_deck_id(),
        name,
        path,
        first: None,
        hard: None,
        shown: false,
        total: 0,
    });
    let at = st.opening.len() - 1;
    spawn_whole(st, info, app, at, bytes, Some(password));
    st.message.clear();
    Update::RefreshDom
}

/// The whole deck replaces the first slides (the slide on the canvas stays), or is opened as a deck of its own when no first slides were
/// shown. The pictures are decoded from here on.
fn finish(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, at: usize, import: OfficeImport) {
    let opening = st.opening.remove(at);
    let (deck, media) = import.loaded;
    let (id, name) = (deck.id.clone(), deck.title.clone());
    let done = match st.index_of(&id) {
        Some(index) => {
            replace_deck(st, index, *deck);
            true
        }
        // the person closed the first slides meanwhile
        None if opening.shown => return,
        None => commands::open_deck_from(st, *deck, std::collections::HashMap::new(), true, Origin::PowerPoint),
    };
    if !done {
        return;
    }
    if let Some(index) = st.index_of(&id) {
        // opened again from the list, the deck is no PowerPoint file any more: the view it has now is kept for it
        commands::remember_view(st, info, index);
    }
    st.pictures.retain(|p| p.deck_id != id);
    start_pictures(st, info, app, &id, media);
    st.message = t_args("azshow-imported", &[("name", Arg::from(name))]);
    // "Opened X." and what the file has that the deck does not keep, and the slides over the limit
    if let Some(lost) = azul_appkit::office::lost(&import.lost) {
        st.message = format!("{} {lost}", st.message);
    }
    if import.slides_cut > 0 {
        let cut = t_args("azshow-slides-cut", &[("count", Arg::from(import.slides_cut)), ("max", Arg::from(limits::MAX_SLIDES))]);
        st.message = format!("{} {cut}", st.message);
    }
    // an old binary file was read through a conversion, or the end of the file was missing
    if let Some(note) = azul_appkit::office::origin_note(import.origin) {
        st.message = format!("{} {note}", st.message);
    }
    println!("AZSHOW_IMPORTED {id}");
}

/// Puts the whole deck in the place of the first slides of open deck `index`: the slide on the canvas, the view, the zoom and the
/// collaboration switch stay.
fn replace_deck(st: &mut AppState, index: usize, deck: crate::model::Deck) {
    let (current, view, zoom, collab) = {
        let old = &st.open[index];
        (old.editor.current, old.view, old.zoom, old.collab)
    };
    let mut whole = OpenDeck::new(deck, std::collections::HashMap::new(), true);
    whole.view = view;
    whole.zoom = zoom;
    whole.collab = collab;
    let slide = kept_slide(current, whole.editor.deck.slides.len());
    whole.editor.go_to(slide);
    st.open[index] = whole;
}

// ==== The pictures ====

/// What the timer of the pictures holds.
struct PictureTick {
    app: RefAny,
    deck_id: String,
}

/// Queues the pictures of the deck `deck_id` for decoding, and starts the timer that decodes them a few at a time.
fn start_pictures(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, deck_id: &str, mut media: Vec<(String, Vec<u8>)>) {
    if media.is_empty() {
        return;
    }
    // the next picture to decode is the last of the list
    media.reverse();
    st.pictures.push(Pictures { deck_id: deck_id.to_string(), pending: media, slices: 0 });
    let timer = Timer::create(RefAny::new(PictureTick { app: app.clone(), deck_id: deck_id.to_string() }), pictures_tick, info.get_system_time_fn())
        .with_interval(AzDuration::System(SystemTimeDiff::from_millis(16)));
    info.add_timer(TimerId::unique(), timer);
}

/// One slice of pictures: they are decoded for [`SLICE`] and given to the deck. The window is rebuilt about four times a second, and at the
/// end.
extern "C" fn pictures_tick(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((mut app, deck_id)) = data.downcast_ref::<PictureTick>().map(|tick| (tick.app.clone(), tick.deck_id.clone())) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let st = &mut *guard;
    let Some(at) = st.pictures.iter().position(|p| p.deck_id == deck_id) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(deck) = st.open.iter().position(|d| d.editor.deck.id == deck_id) else {
        // the deck was closed: its pictures are not needed
        st.pictures.remove(at);
        return TimerCallbackReturn::terminate_unchanged();
    };
    let decoded = decode_some(&mut st.pictures[at].pending, SLICE, crate::decode_image);
    st.open[deck].media.extend(decoded);
    st.pictures[at].slices += 1;
    if st.pictures[at].pending.is_empty() {
        st.pictures.remove(at);
        return TimerCallbackReturn::terminate_and_refresh_dom();
    }
    if st.pictures[at].slices.is_multiple_of(16) {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

#[cfg(test)]
#[path = "opening_test.rs"]
mod opening_test;
