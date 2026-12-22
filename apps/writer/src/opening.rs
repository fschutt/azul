//! A Word file opens in two jobs, and the window waits for neither.
//!
//! The first job reads the first page ([`azoffice::docx_peek::first_page`]): about a screen of blocks, from the first bytes of the
//! body. The window shows it at once as a document of its own, with the outline of its headings in the sidebar. The second job reads the
//! whole file ([`azoffice::docx_read::read`]). When it is done, the editor's blocks are made from the result in slices of a few
//! milliseconds, and the whole document replaces the first page. The caret's block stays where it was.
//!
//! Both jobs are on the board of the status bar: it says "Opening ..." with the progress, and Cancel stops them. A job that cannot be
//! stopped inside the reader runs on without the window waiting for it. The window says "Cancelled." and ignores what it makes.
//!
//! THE RULE FOR EDITS. A document that shows the first page is read-only until the whole file has replaced it. Typing is ignored (the
//! editor is built read-only), the commands that change the document or write it are refused, the document is never saved, and it counts
//! as clean. The status bar says why. What is typed on a part of a file would be lost when the whole file arrives, and what is saved
//! from it would be a part of the file.
//!
//! What stays on the UI thread, and why. The editor's blocks (`RichBlock`, `RichTextDoc`) are azul types that cannot cross a thread, so
//! the workers hand over the neutral model of `azoffice` and the UI thread makes the editor's blocks from it: the first page in one go
//! (about a screen of blocks), the whole file in slices of [`SLICE`] on a timer.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azoffice::{
    docx_peek::{self, Peek},
    docx_read::{self, Read as WordRead},
    open::{Family, Origin},
    package::{Refusal, STANDARD},
};
use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    task::{Timer, TimerId},
    time::{Duration as AzDuration, SystemTimeDiff},
    widgets::RichBlock,
};
use azul_appkit::{
    docs,
    job::{Failure, JobId, Outcome, Stop, Token},
    job_ui,
    l10n::{t, t_args, t_text, Arg},
    office_password::{Answer, PasswordAsk},
};

use crate::{
    app::{AppState, Command, Screen},
    commands,
    docx::lost_of,
    jobs,
    model::{self, DocumentModel},
    office::{self, Picture},
    storage,
};

/// The message that says what the jobs do.
pub const VERB: &str = "kit-job-opening";

/// How many blocks the first page holds: more than a screen, in any zoom.
pub const EASY_BLOCKS: usize = 120;

/// A file below this size opens in one job: its first page would show for a moment and be replaced.
pub const EASY_FROM_BYTES: usize = 256 << 10;

/// The most the opening of one file may take before the window gives up on it.
const OPEN_BUDGET: Duration = Duration::from_secs(600);

/// How long the UI thread works on the blocks of the editor before it lets the window draw.
pub const SLICE: Duration = Duration::from_millis(6);

/// The blocks the UI thread makes without asking the clock.
const CHECK_EVERY: usize = 32;

/// A document of this many blocks or fewer is made in one go.
const AT_ONCE: usize = 300;

/// The step the status line names while the editor's blocks are made.
const PLACING: &str = "azwriter-job-word-placing";

/// One Word file that is opening.
pub struct Opening {
    /// Its number: the document of the first page names it (`DocumentModel::opening`).
    pub id: u64,
    /// The file's name, as the status line and the sentences say it.
    pub name: String,
    /// The id of the document the file becomes: the first page and the whole file are the same document.
    pub doc_id: String,
    /// The job of the first page, while it runs.
    pub easy: Option<JobId>,
    /// The job of the whole file, while it runs.
    pub hard: Option<JobId>,
    /// The first page is on the screen as the document `doc_id`.
    pub shown: bool,
    /// The editor's blocks of the whole file, while they are made.
    pub mapping: Option<Mapping>,
}

/// The editor's blocks of a whole file, made a few at a time.
pub struct Mapping {
    /// The job on the board that says "Opening ..." while the blocks are made (none when they are made in one go).
    pub job: Option<JobId>,
    token: Token,
    read: WordRead,
    pictures: Vec<Picture>,
    blocks: Vec<RichBlock>,
    at: usize,
    /// The Word package the document was made from: what a save of the unchanged document gives back, and what changes are made in.
    original: Option<Arc<Vec<u8>>>,
    /// The file is an old binary file, read through a conversion.
    legacy: bool,
    /// The end of the file was missing: the parts that are whole were read.
    recovered: bool,
}

impl Mapping {
    /// The blocks of `read`, none made yet.
    #[must_use]
    pub fn new(job: Option<JobId>, token: Token, read: WordRead) -> Self {
        let pictures = office::pictures_of(&read.document);
        let blocks = Vec::with_capacity(read.document.blocks.len());
        Self { job, token, read, pictures, blocks, at: 0, original: None, legacy: false, recovered: false }
    }

    /// Says what the file was: the package it came as, and whether it was an old binary file.
    #[must_use]
    pub fn of_file(mut self, original: Option<Arc<Vec<u8>>>, legacy: bool) -> Self {
        self.original = original;
        self.legacy = legacy;
        self
    }

    /// How the file was read, for the sentence that says so: an old binary file, a file whose end was missing, or a package as it came.
    #[must_use]
    pub const fn origin(&self) -> Origin {
        if self.recovered {
            Origin::Recovered
        } else if self.legacy {
            Origin::Legacy
        } else {
            Origin::Package
        }
    }

    /// Says that the end of the file was missing and the parts that are whole were read.
    #[must_use]
    pub const fn recovered(mut self, yes: bool) -> Self {
        self.recovered = yes;
        self
    }

    /// Makes blocks until `budget` is spent (at least [`CHECK_EVERY`] of them). Whether all are made.
    pub fn place_some(&mut self, budget: Duration) -> bool {
        let started = Instant::now();
        let total = self.read.document.blocks.len();
        while self.at < total {
            if let Some(block) = self.read.document.blocks.get(self.at).and_then(|b| office::block_in(b, &self.pictures)) {
                self.blocks.push(block);
            }
            self.at += 1;
            if self.at.is_multiple_of(CHECK_EVERY) && started.elapsed() >= budget {
                break;
            }
        }
        let fraction = if total == 0 { 1.0 } else { self.at as f32 / total as f32 };
        self.token.progress(fraction, PLACING);
        self.at >= total
    }

    /// How many blocks of the file are made, and how many it has.
    #[must_use]
    pub fn progress(&self) -> (usize, usize) {
        (self.at, self.read.document.blocks.len())
    }
}

// ==== The rules (no window needed) ====

/// Whether a file of `len` bytes gets a first page of its own.
#[must_use]
pub const fn wants_first_page(len: usize) -> bool {
    len >= EASY_FROM_BYTES
}

/// Whether the first page that arrived is put on the screen: only while the whole file is still being read and no block of it is made.
/// The whole file may have got there first, and then the first page would only be a step back.
#[must_use]
pub const fn first_page_is_wanted(whole_pending: bool, placing: bool, shown: bool) -> bool {
    whole_pending && !placing && !shown
}

/// The caret's place in the whole file: where it stood on the first page, or the start when the block is not there.
#[must_use]
pub const fn kept_caret(caret: (usize, usize), blocks: usize) -> (usize, usize) {
    if caret.0 < blocks {
        caret
    } else {
        (0, 0)
    }
}

/// Whether the command changes the document or writes it: refused while the document is the first page of a file that is opening.
#[must_use]
pub fn needs_whole_document(cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::Rich(_)
            | Command::Quick(_)
            | Command::SetTitle(_)
            | Command::Jump(_)
            | Command::Save
            | Command::ExportPdf
            | Command::ExportMarkdown
            | Command::ExportWord
            | Command::SaveCopyWord
            | Command::ExportOf(..)
            | Command::DeleteDocument
            | Command::DeleteConfirmed
    )
}

// ==== The jobs ====

/// What the first job hands over.
struct EasyDone {
    /// The first page; `None` when it could not be read (the job of the whole file says why the file does not open).
    peek: Option<Peek>,
}

/// What the second job hands over.
struct HardDone {
    read: WordRead,
    /// The Word package the document was made from: the document keeps it, a save of the unchanged document gives it back, and changes are
    /// made in it (`crate::docx::kept_package`).
    original: Option<Arc<Vec<u8>>>,
    /// The file is an old binary file, read through a conversion.
    legacy: bool,
}

/// What the job of the whole file ends with.
enum Whole {
    /// The file is read; `recovered` says that its end was missing and the parts that are whole were read.
    Read { done: HardDone, recovered: bool },
    /// The file is protected, or the password was not its own: the refusal and the file's bytes, for the question.
    Asks { refusal: Refusal, bytes: Arc<Vec<u8>> },
}

/// Whether the refusal is a question for the person: a protected file asks for its password, a wrong password asks again.
#[must_use]
pub const fn asks_for_a_password(refusal: &Refusal) -> bool {
    matches!(refusal, Refusal::Encrypted | Refusal::WrongPassword)
}

/// The first page of the file at `bytes`.
fn first_page(bytes: &[u8]) -> Option<Peek> {
    docx_peek::first_page(bytes, &STANDARD, EASY_BLOCKS).ok()
}

/// The whole file at `bytes` (a package, an old binary file, or a protected file with its `password`: `azoffice::open::open` makes the
/// package), with a look at the token before and after the reader, which cannot be stopped inside. A protected file without its password
/// is a question, not a failure. The password is held by this job alone and gone when it ends.
fn whole_file_with(bytes: &Arc<Vec<u8>>, password: Option<&str>, token: &Token) -> Result<Whole, Failure> {
    let refused = |refusal: &Refusal| Failure::from(azul_appkit::office::refusal_phrase(refusal));
    token.check()?;
    token.working("kit-job-word-unpacking");
    let opened = match azoffice::open::open(bytes, &STANDARD, password) {
        Ok(opened) => opened,
        Err(refusal) if asks_for_a_password(&refusal) => return Ok(Whole::Asks { refusal, bytes: Arc::clone(bytes) }),
        Err(refusal) => return Err(refused(&refusal)),
    };
    if opened.family != Family::Word {
        return Err(refused(&Refusal::WrongKind { found: opened.family.kind() }));
    }
    token.check()?;
    let read = docx_read::read(&opened.package, &STANDARD).map_err(|refusal| refused(&refusal))?;
    token.check()?;
    let origin = opened.origin;
    let original = crate::docx::kept_package(origin, opened.package, || Arc::clone(bytes));
    Ok(Whole::Read { done: HardDone { read, original, legacy: origin == Origin::Legacy }, recovered: origin == Origin::Recovered })
}

/// The whole file of a file that has no password: a protected one is a failure with its sentence here, where [`whole_file_with`] makes it a
/// question.
#[cfg(test)]
fn whole_file(bytes: &Arc<Vec<u8>>, token: &Token) -> Result<HardDone, Failure> {
    match whole_file_with(bytes, None, token)? {
        Whole::Read { done, .. } => Ok(done),
        Whole::Asks { refusal, .. } => Err(Failure::from(azul_appkit::office::refusal_phrase(&refusal))),
    }
}

/// Starts the jobs of the Word file `name` that was read into `bytes`.
pub fn begin(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, name: &str, bytes: Vec<u8>) {
    if !st.can_open_more() {
        st.notice = t_args("kit-doc-too-many", &[("count", Arg::from(docs::MAX_OPEN_DOCS))]);
        return;
    }
    st.next_opening += 1;
    let id = st.next_opening;
    let bytes = Arc::new(bytes);
    let spec = job_ui::Spec { verb: VERB, subject: name, budget: Some(OPEN_BUDGET) };
    let mut opening = Opening { id, name: name.to_string(), doc_id: model::new_document_id(), easy: None, hard: None, shown: false, mapping: None };
    if wants_first_page(bytes.len()) {
        let for_easy = Arc::clone(&bytes);
        let work = move |token: &Token| -> Result<EasyDone, Failure> {
            token.check()?;
            Ok(EasyDone { peek: first_page(&for_easy) })
        };
        opening.easy = Some(job_ui::spawn(info, app, &st.board, spec, work, on_easy_done, Some(jobs::on_stopped)));
    }
    let for_hard = Arc::clone(&bytes);
    let work = move |token: &Token| -> Result<Whole, Failure> { whole_file_with(&for_hard, None, token) };
    opening.hard = Some(job_ui::spawn(info, app, &st.board, spec, work, on_hard_done, Some(jobs::on_stopped)));
    st.opening.push(opening);
    st.notice.clear();
}

/// Puts the question for the password of the file `name` on the screen. One question is open at a time: when another file asks while
/// the dialog is open, the file is not opened and the status line says to answer the first question and open it again.
pub fn ask_for_password(st: &mut AppState, refusal: &Refusal, name: String, bytes: Arc<Vec<u8>>) {
    if st.password_ask.is_some() {
        st.notice = t_args("kit-office-password-busy", &[("name", Arg::from(name.as_str()))]);
        return;
    }
    st.password_ask = PasswordAsk::from_refusal(refusal, name, bytes);
}

/// OK in the dialog: the file is opened again with the password, from the bytes the question kept (the disk is not read twice). A
/// protected file has no first page to show before it is open, so only the job of the whole file starts.
pub fn reopen(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, answer: Answer) -> Update {
    if !st.can_open_more() {
        st.notice = t_args("kit-doc-too-many", &[("count", Arg::from(docs::MAX_OPEN_DOCS))]);
        return Update::RefreshDom;
    }
    let Answer { name, bytes, password } = answer;
    st.next_opening += 1;
    let id = st.next_opening;
    let spec = job_ui::Spec { verb: VERB, subject: &name, budget: Some(OPEN_BUDGET) };
    let work = move |token: &Token| -> Result<Whole, Failure> { whole_file_with(&bytes, Some(password.as_str()), token) };
    let hard = job_ui::spawn(info, app, &st.board, spec, work, on_hard_done, Some(jobs::on_stopped));
    st.opening.push(Opening { id, name, doc_id: model::new_document_id(), easy: None, hard: Some(hard), shown: false, mapping: None });
    st.notice.clear();
    Update::RefreshDom
}

/// The person closes the document that shows a first page: its opening is cancelled and the page goes. `false` when no opening is for
/// the document.
pub fn cancel_document(st: &mut AppState, doc_id: &str) -> bool {
    let Some(at) = st.opening.iter().position(|o| o.doc_id == doc_id) else {
        return false;
    };
    drop_opening(st, at);
    true
}

/// Ends the opening `at`: its jobs are cancelled and its first page is closed.
fn drop_opening(st: &mut AppState, at: usize) {
    let opening = st.opening.remove(at);
    for job in opening.easy.into_iter().chain(opening.hard) {
        st.board.cancel(job);
    }
    // the jobs of the blocks have no thread: they leave the board with the opening
    if let Some(job) = opening.mapping.as_ref().and_then(|m| m.job) {
        st.board.finish(job);
    }
    if opening.shown {
        remove_page(st, &opening.doc_id);
    }
}

/// Takes the first page out of the open documents; the neighbor that slides into its place is shown.
fn remove_page(st: &mut AppState, doc_id: &str) {
    let Some(index) = st.index_of(doc_id) else {
        return;
    };
    let before = st.open.len();
    st.open.remove(index);
    st.active = docs::active_after_close(before, st.active, index).unwrap_or(0);
    st.drop_drafts();
    st.sheet_doc = None;
    st.screen = Screen::Editor;
}

/// A job of an opening was stopped from the outside (Cancel, the time budget): the whole opening ends, and the window says so. `false`
/// when the job is no opening's.
pub fn stopped(st: &mut AppState, job: JobId, stop: Stop) -> bool {
    let at = st
        .opening
        .iter()
        .position(|o| o.easy == Some(job) || o.hard == Some(job) || o.mapping.as_ref().is_some_and(|m| m.job == Some(job)));
    let Some(at) = at else {
        return false;
    };
    st.notice = t(stop.key());
    drop_opening(st, at);
    true
}

/// The first page is read.
extern "C" fn on_easy_done(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let Some((job, outcome)) = job_ui::finished::<EasyDone>(&mut msg, &st.board) else {
        return Update::DoNothing;
    };
    let Some(at) = st.opening.iter().position(|o| o.easy == Some(job)) else {
        return Update::DoNothing;
    };
    st.opening[at].easy = None;
    // a first page that is not there says nothing: the job of the whole file decides whether the file opens
    let Outcome::Done(EasyDone { peek: Some(peek) }) = outcome else {
        return Update::DoNothing;
    };
    let wanted = {
        let o = &st.opening[at];
        first_page_is_wanted(o.hard.is_some(), o.mapping.is_some(), o.shown)
    };
    if !wanted {
        return Update::DoNothing;
    }
    let (opening_id, doc_id) = (st.opening[at].id, st.opening[at].doc_id.clone());
    let (doc, _pictures) = office::from_office(&peek.read.document);
    let mut page = DocumentModel::from_doc(doc_id, doc, String::new());
    page.opening = Some(opening_id);
    if commands::show_document(st, page) {
        st.opening[at].shown = true;
    } else {
        // no room for another document: the file does not open
        drop_opening(st, at);
    }
    Update::RefreshDom
}

/// The whole file is read.
extern "C" fn on_hard_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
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
        Outcome::Done(Whole::Read { done, recovered }) => place(st, &mut info, &handle, at, done, recovered),
        Outcome::Done(Whole::Asks { refusal, bytes }) => {
            // the opening ends here: the answer of the dialog starts a new one with the password
            let name = st.opening[at].name.clone();
            drop_opening(st, at);
            ask_for_password(st, &refusal, name, bytes);
        }
        Outcome::Stopped(stop) => {
            st.notice = t(stop.key());
            drop_opening(st, at);
        }
        Outcome::Failed(text) => {
            let name = st.opening[at].name.clone();
            st.notice = t_args("azwriter-import-failed", &[("name", Arg::from(name.as_str())), ("why", Arg::from(t_text(&text)))]);
            drop_opening(st, at);
        }
    }
    Update::RefreshDom
}

/// The whole file is read: its editor blocks are made, in one go when there are few, else in slices on a timer.
fn place(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, at: usize, done: HardDone, recovered: bool) {
    let HardDone { read, original, legacy } = done;
    let blocks = read.document.blocks.len();
    if blocks <= AT_ONCE {
        let mut mapping = Mapping::new(None, Token::free(), read).of_file(original, legacy).recovered(recovered);
        mapping.place_some(Duration::from_secs(3_600));
        st.opening[at].mapping = Some(mapping);
        let opening = st.opening.remove(at);
        finish_placing(st, info, app, opening);
        return;
    }
    let (job, token) = st.board.start(VERB, &st.opening[at].name, None);
    token.progress(0.0, PLACING);
    st.opening[at].mapping = Some(Mapping::new(Some(job), token, read).of_file(original, legacy).recovered(recovered));
    job_ui::ensure_poll(info, &st.board, Some(jobs::job_hooks(app)));
    schedule(info, app, st.opening[at].id);
}

/// What the timer of the slices holds.
struct PlaceTick {
    app: RefAny,
    opening: u64,
}

/// Starts the timer that makes the editor's blocks of the opening `opening`, a slice at a time.
fn schedule(info: &mut CallbackInfo, app: &RefAny, opening: u64) {
    let timer = Timer::create(RefAny::new(PlaceTick { app: app.clone(), opening }), place_tick, info.get_system_time_fn())
        .with_interval(AzDuration::System(SystemTimeDiff::from_millis(16)));
    info.add_timer(TimerId::unique(), timer);
}

/// One slice: blocks are made for [`SLICE`]; when all are made, the whole file replaces the first page.
extern "C" fn place_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((mut app, opening)) = data.downcast_ref::<PlaceTick>().map(|tick| (tick.app.clone(), tick.opening)) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let st = &mut *guard;
    let Some(at) = st.opening.iter().position(|o| o.id == opening && o.mapping.is_some()) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    // a cancelled opening was dropped with its mapping; one that ran out of time is stopped on the board and dropped by the hook
    let running = st.opening[at].mapping.as_ref().and_then(|m| m.job).is_none_or(|job| st.board.is_running(job));
    if !running {
        return TimerCallbackReturn::terminate_unchanged();
    }
    let done = st.opening[at].mapping.as_mut().is_some_and(|m| m.place_some(SLICE));
    if !done {
        return TimerCallbackReturn::continue_unchanged();
    }
    let opening = st.opening.remove(at);
    finish_placing(st, &mut info.callback_info, &handle, opening);
    TimerCallbackReturn::terminate_and_refresh_dom()
}

/// The editor's blocks of the whole file are made: they replace the first page (the caret stays in its block, the scroll position is the
/// editor host's own and does not move), or become a document of their own when no first page was shown. The document is written.
fn finish_placing(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, opening: Opening) {
    let Opening { name, doc_id, shown, mapping, .. } = opening;
    let Some(mapping) = mapping else {
        return;
    };
    if let Some(job) = mapping.job {
        st.board.finish(job);
    }
    let lost = lost_of(&mapping.read, azul_appkit::office::origin_note(mapping.origin()), mapping.original.is_some());
    let original = mapping.original;
    let doc = office::doc_of_blocks(mapping.blocks);
    let blocks = doc.block_count();
    let mut whole = DocumentModel::from_doc(doc_id.clone(), doc, String::new());
    // a save of the unchanged document is the file, and a change of text is made in the file itself (`crate::exporting`)
    whole.docx_origin = original.map(|bytes| model::DocxOrigin { bytes, doc: Some(whole.doc().clone()) });
    match st.index_of(&doc_id) {
        Some(index) => {
            let old = &st.open[index];
            let (block, byte) = kept_caret((old.editor.caret_block, old.editor.caret_byte), blocks);
            whole.editor.caret_block = block;
            whole.editor.caret_byte = byte;
            whole.collab = old.collab;
            // The page's pagination may still answer. Its answer is for the generation of the page, so the whole file takes a later one:
            // the pages of the page are used until the whole file's own are known.
            whole.generation = old.generation + 1;
            st.open[index] = whole;
            commands::keep_origin(st, info, app, &doc_id);
            commands::save_at(st, info, app, index, storage::tag::SAVE);
        }
        // the person closed the first page: nothing is shown
        None if shown => return,
        None => {
            if !commands::show_document(st, whole) {
                return;
            }
            commands::keep_origin(st, info, app, &doc_id);
            commands::save(st, info, app, storage::tag::SAVE);
        }
    }
    st.notice = t_args("azwriter-imported", &[("name", Arg::from(name.as_str()))]);
    if let Some(lost) = lost {
        st.notice = format!("{}. {lost}", st.notice);
    }
    println!("AZWRITER_IMPORTED {name}");
}

#[cfg(test)]
#[path = "opening_test.rs"]
mod opening_test;
