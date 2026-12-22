//! The import window every Azlin app opens (feature `ui`): choose files, see what is in them and what is there already, import, undo.
//!
//! An app needs three small things:
//!
//! 1. a [`Host`] in its state (`Host::default()`);
//! 2. a layout callback for the window that calls [`Host::dom`] (a second window's layout gets the app's own state);
//! 3. a command of its main window that calls [`Host::open`] with a [`Target`]: its kinds, its drives, what it shows from accounts, and what to
//!    do when its data changed.
//!
//! The app is told of a change from a timer of the window the command was given in ([`watch`]): what it starts then answers to that window, and
//! only that window redraws. Started from the import window, the answer would change the app's state behind the picture of its main window, and
//! a letter typed there would go into another document than the one it shows.
//!
//! The words are this crate's (`words::EN`, `words::DE`); the app adds them to its resources.

use std::path::PathBuf;

use azul::{
    callbacks::{ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, LayoutCallbackType},
    dialog::{ExportResult, FileDialog, FileOpenMultiResult, FileOpenResult},
    file::FilePath,
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope, UtilityShell},
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{CheckBox, CheckBoxState, ProgressBar},
    window::WindowDecorations,
};
use azul_appkit::{
    job::{Board, Outcome as JobOutcome},
    job_ui::{self, How, Spec},
    l10n::{label, t, t_args, t_text, Arg, Text},
    phrase::Phrase,
    pieces::{button, column, flex_row, primary, text},
    ui as kit,
};

use crate::{
    ids,
    limits::MAX_SHOWN_LINES,
    model::{Kind, Left},
    plan::{Places, Shown},
    report,
    run::{Ended, Undone},
    sources::Words,
    work::{self, Finished, Look, Ready},
};

/// The command that opens this window, the same in every app: its name (a key of `words`) and its icon. It stands under File, right after the
/// app's own import of a file.
pub const COMMAND: &str = "azimport-title";
/// The icon of [`COMMAND`].
pub const COMMAND_ICON: &str = "move_to_inbox";

/// The person's downloads folder, where the platform has one.
#[must_use]
pub fn downloads() -> Option<PathBuf> {
    FilePath::get_download_dir().into_option().map(|p| PathBuf::from(p.as_string().as_str()))
}

/// The person's documents folder.
#[must_use]
pub fn documents() -> Option<PathBuf> {
    FilePath::get_document_dir().into_option().map(|p| PathBuf::from(p.as_string().as_str()))
}

/// The person's pictures folder.
#[must_use]
pub fn pictures() -> Option<PathBuf> {
    FilePath::get_picture_dir().into_option().map(|p| PathBuf::from(p.as_string().as_str()))
}

/// What the app does when an import or an undo changed its data: read it again. `removed` are the files of its data that are gone (keys of
/// `Places::data`): the app takes them out by these names, because a folder that is empty now looks like a disk that is away. Runs in the window
/// the command was given in; answers whether that window shows something else now.
pub type Changed = fn(&mut RefAny, &mut CallbackInfo, removed: &[String]) -> bool;

/// How often the main window asks whether an import or an undo has ended.
const WATCH_MS: u64 = 200;

/// What an app imports, and where.
#[derive(Clone)]
pub struct Target {
    /// The app's folder name (`notes`): the journal of its imports is under it.
    pub app: &'static str,
    /// The app's name as the person reads it.
    pub name: &'static str,
    pub kinds: &'static [Kind],
    pub places: Places,
    /// The downloads folder, where the browser extension saves.
    pub downloads: Option<PathBuf>,
    /// Whether the app's window is a phone's: the import is as wide then.
    pub phone: bool,
    /// What the app shows from accounts at the moment files are read.
    pub shown: fn(&mut RefAny) -> Shown,
    pub on_changed: Changed,
}

/// For an app without accounts.
#[must_use]
pub fn nothing_shown(_app: &mut RefAny) -> Shown {
    Shown::default()
}

/// Where the window is in its course.
#[derive(Default)]
enum Stage {
    #[default]
    Choose,
    /// A job runs; Stop ends it when it can be stopped.
    Busy { stop: bool },
    Preview(Box<Ready>),
    Done(Box<Finished>),
}

#[derive(Default)]
struct Window {
    open: bool,
    target: Option<Target>,
    app: Option<RefAny>,
    stage: Stage,
    look: Look,
    /// The jobs of the window; the reading can be cancelled on it.
    board: Board,
    /// The Stop of an import: the job itself runs to its end, so that its result is never lost.
    stopper: Board,
    /// The files' names, for the notices.
    picked: String,
    copies: bool,
    /// The import the person is asked about ("Undo import").
    asking: Option<String>,
    notice: Option<Text>,
    /// What the last undo left where it is, each with why.
    kept: Vec<Left>,
    /// Files changed and the app has not heard of it: the ones that were removed.
    news: Option<Vec<String>>,
    /// The number of the timer that watches: an older one ends.
    watch: u64,
}

impl Window {
    /// The app has to hear that files changed.
    fn tell(&mut self, removed: &[String]) {
        self.news.get_or_insert_with(Vec::new).extend_from_slice(removed);
    }
}

/// The import window as an app holds it. A clone is the same window.
#[derive(Clone)]
pub struct Host {
    window: RefAny,
}

impl Default for Host {
    fn default() -> Self {
        Host { window: RefAny::new(Window::default()) }
    }
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Host")
    }
}

/// Two hosts are the same to an app's state: the window is no part of it.
impl PartialEq for Host {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Host {
    /// Opens the window for `target`; `layout` is the app's layout callback for it, `app` its state, `info` the main window's. One window at a time.
    pub fn open(&self, info: &mut CallbackInfo, app: &RefAny, target: Target, layout: LayoutCallbackType) {
        let mut window = self.window.clone();
        {
            let Some(mut w) = window.downcast_mut::<Window>() else { return };
            if w.open {
                return;
            }
            // an import that was left running by a closed window goes on: its result is shown again
            let running = matches!(w.stage, Stage::Busy { .. });
            if !running {
                // what the app has not heard yet stays
                let (news, watch) = (w.news.take(), w.watch);
                *w = Window { target: Some(target.clone()), app: Some(app.clone()), news, watch, ..Window::default() };
            }
            w.open = true;
            w.watch += 1;
        }
        watch(&window, info);
        let mut options = WindowCreateOptions::create(layout);
        let size = if target.phone { (390.0, 760.0) } else { (600.0, 640.0) };
        options.window_state.window_id = ids::id(ids::WINDOW);
        options.window_state.title = AzString::from(t("azimport-title"));
        options.window_state.size.dimensions = LogicalSize::create(size.0, size.1);
        options.window_state.flags.decorations = WindowDecorations::NoTitle;
        options.owned = true;
        info.create_window(options);
        look_around(&mut window, info);
    }

    /// Reads `files` as if they had been chosen in the window: a drop, a file of the system, a scenario.
    pub fn read(&self, info: &mut CallbackInfo, files: Vec<PathBuf>) {
        read(&mut self.window.clone(), info, files);
    }

    /// One word for a scenario: `closed`, `choose`, `busy`, `preview <new>`, `done <count>`.
    #[must_use]
    pub fn state(&self) -> String {
        let mut window = self.window.clone();
        let Some(w) = window.downcast_ref::<Window>() else { return String::from("closed") };
        match &w.stage {
            _ if !w.open => String::from("closed"),
            Stage::Choose => String::from("choose"),
            Stage::Busy { .. } => String::from("busy"),
            Stage::Preview(ready) => format!("preview {}", ready.plan.chosen(w.copies).count()),
            Stage::Done(done) => format!("done {}", done.outcome.total()),
        }
    }

    /// The window's content.
    #[must_use]
    pub fn dom(&self, info: &LayoutCallbackInfo) -> Dom {
        // reading the mode makes a light / dark switch rebuild the window
        let _mode = info.get_mode();
        let mut data = self.window.clone();
        let me = data.clone();
        let Some(w) = data.downcast_ref::<Window>() else { return Dom::create_body() };
        let content = column("flex-grow: 1; min-height: 0px; padding: 16px; gap: 12px; font-size: 0.875rem;", content(&w, &me));
        let shell = UtilityShell::create(content).with_title_row(kit::title_row(&t("azimport-title"))).with_label(AzString::from(t("azimport-title"))).dom();
        ShellThemeScope::create(shell)
            .with_accent(ShellThemeAccent::Blue)
            .body()
            .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), me, on_close_requested)
    }
}

// ==== What is shown ====

const SOFT: &str = "font-size: 0.8125rem; color: system:secondary-text;";
const LIST: &str = "flex-grow: 1; min-height: 0px; overflow-y: auto; gap: 4px;";

/// The services whose exports hold something for these kinds.
fn services(kinds: &[Kind]) -> String {
    let has = |k: Kind| kinds.contains(&k);
    let mut names = Vec::new();
    for (name, wanted) in [
        ("Google Takeout", true),
        ("iCloud", has(Kind::Notes) || has(Kind::Contacts) || has(Kind::Events) || has(Kind::Tasks)),
        ("Notion", has(Kind::Notes) || has(Kind::Files)),
        ("Trello", has(Kind::Tasks)),
        ("Todoist", has(Kind::Tasks)),
        ("WhatsApp", has(Kind::Notes) || has(Kind::Files)),
        ("Telegram", has(Kind::Notes) || has(Kind::Contacts) || has(Kind::Files)),
        (".md", has(Kind::Notes)),
        (".vcf", has(Kind::Contacts)),
        (".ics", has(Kind::Events) || has(Kind::Tasks)),
    ] {
        if wanted {
            names.push(name);
        }
    }
    names.join(", ")
}

fn line(css: &str, words: String) -> Dom {
    Dom::create_p_with_text(AzString::from(words)).with_css(format!("margin: 0px; {css}"))
}

fn content(w: &Window, me: &RefAny) -> Vec<Dom> {
    let mut out = Vec::new();
    if let Some(notice) = &w.notice {
        out.push(line("font-weight: bold;", t_text(notice)).with_id(ids::id(ids::NOTICE)));
    }
    if w.asking.is_some() {
        out.push(line("", t("azimport-undo-ask")));
        out.push(flex_row(
            "gap: 8px;",
            vec![
                primary("azimport-undo", ids::id(ids::UNDO_YES), me, on_undo_yes as ButtonOnClickCallbackType),
                button("azimport-cancel", ids::id(ids::CANCEL), me, on_undo_no as ButtonOnClickCallbackType),
            ],
        ));
        return out;
    }
    match &w.stage {
        Stage::Choose => out.extend(choose(w, me)),
        Stage::Busy { stop } => out.extend(busy(w, me, *stop)),
        Stage::Preview(ready) => out.extend(preview(w, me, ready)),
        Stage::Done(done) => out.extend(finished(done, me)),
    }
    out
}

fn choose(w: &Window, me: &RefAny) -> Vec<Dom> {
    let mut buttons = vec![
        primary("azimport-choose-file", ids::id(ids::CHOOSE_FILE), me, on_choose_file as ButtonOnClickCallbackType),
        button("azimport-choose-folder", ids::id(ids::CHOOSE_FOLDER), me, on_choose_folder as ButtonOnClickCallbackType),
    ];
    if let Some((_, runs)) = &w.look.drain {
        buttons.push(button(&t_args("azimport-from-extension", &[("count", Arg::from(*runs))]), ids::id(ids::FROM_DRAIN), me, on_from_drain as ButtonOnClickCallbackType));
    }
    let mut out = vec![flex_row("gap: 8px; flex-wrap: wrap;", buttons)];
    if let Some(target) = &w.target {
        out.push(line(SOFT, format!("{}: {}", t("azimport-sources"), services(target.kinds))));
    }
    if !w.kept.is_empty() {
        out.push(column(LIST, left_rows(&w.kept)).with_id(ids::id(ids::LEFT)));
    }
    if !w.look.runs.is_empty() {
        out.push(line("font-weight: bold; padding-top: 8px;", t("azimport-earlier")));
        let rows = w.look.runs.iter().enumerate().map(|(n, run)| {
            let when = crate::clean::local(run.started).map_or_else(String::new, |at| at.format("%Y-%m-%d %H:%M").to_string());
            let mut said = t_args("azimport-earlier-row", &[("when", Arg::from(when)), ("services", Arg::from(run.services.join(", "))), ("count", Arg::from(run.items))]);
            if run.ended == Ended::Running {
                said.push_str(&format!(" ({})", t("azimport-interrupted")));
            }
            let mut row = vec![text(AzString::from(said)).with_css("flex-grow: 1;")];
            if run.ended != Ended::Undone {
                let data = RefAny::new(RunRef { window: me.clone(), id: run.id.clone() });
                row.push(button("azimport-undo", ids::earlier(n), &data, on_undo_earlier as ButtonOnClickCallbackType));
            }
            flex_row("gap: 8px; min-height: 30px;", row)
        });
        out.push(column(LIST, rows.collect()).with_id(ids::id(ids::EARLIER)));
    }
    out
}

fn busy(w: &Window, me: &RefAny, stop: bool) -> Vec<Dom> {
    // the import reports on the token of its Stop, the other jobs on their own
    let shown = w.stopper.line().or_else(|| w.board.line());
    let mut out = Vec::new();
    if let Some(job) = &shown {
        let step = if job.progress.word.is_empty() { t_args(job.verb, &[("name", Arg::from(job.subject.as_str()))]) } else { t(job.progress.word) };
        let percent = job.percent().map(|p| format!(" {p} %")).unwrap_or_default();
        out.push(line("", format!("{step}{percent}")));
        if let Some(percent) = job.percent() {
            out.push(ProgressBar::create(percent as f32).with_accessibility_name(AzString::from(step)).dom());
        }
    }
    if stop {
        out.push(flex_row("", vec![button("azimport-stop", ids::id(ids::STOP), me, on_stop as ButtonOnClickCallbackType)]));
    }
    out
}

/// `300 new, 10 already there`: only the numbers that are not zero.
fn numbers(count: crate::plan::Count) -> String {
    [(count.new, "azimport-new"), (count.same, "azimport-there"), (count.changed, "azimport-changed"), (count.likely, "azimport-likely")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, key)| format!("{n} {}", t(key)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The lines of `left` as they are, up to the limit of the window.
fn left_rows(left: &[Left]) -> Vec<Dom> {
    let merged = report::merged(left);
    let mut out: Vec<Dom> = merged.iter().take(MAX_SHOWN_LINES).map(|l| line(SOFT, t_text(&report::line(l)))).collect();
    if merged.len() > MAX_SHOWN_LINES {
        out.push(line(SOFT, t_args("azimport-more-lines", &[("count", Arg::from(merged.len() - MAX_SHOWN_LINES))])));
    }
    out
}

/// What is missing and what is different, each under its number.
fn left_lines(left: &[Left]) -> Vec<Dom> {
    let merged = report::merged(left);
    let (lost, different) = report::numbers(left);
    let mut out = Vec::new();
    let mut shown = 0;
    for (title, count, missing) in [("azimport-left-title", lost, true), ("azimport-different-title", different, false)] {
        if count == 0 {
            continue;
        }
        out.push(line("font-weight: bold; padding-top: 6px;", t_args(title, &[("count", Arg::from(count))])));
        for left in merged.iter().filter(|l| l.why.is_lost() == missing) {
            shown += 1;
            if shown <= MAX_SHOWN_LINES {
                out.push(line(SOFT, t_text(&report::line(left))));
            }
        }
    }
    if shown > MAX_SHOWN_LINES {
        out.push(line(SOFT, t_args("azimport-more-lines", &[("count", Arg::from(shown - MAX_SHOWN_LINES))])));
    }
    out
}

fn preview(w: &Window, me: &RefAny, ready: &Ready) -> Vec<Dom> {
    let plan = &ready.plan;
    let kinds = w.target.as_ref().map_or(&[][..], |t| t.kinds);
    let mut out = Vec::new();
    let mut counts = Vec::new();
    let mut copies = 0;
    for kind in kinds {
        let count = plan.count(*kind);
        if count.total() > 0 {
            copies += count.changed + count.likely;
            counts.push(line("", format!("{}: {}", t_text(&report::counted(*kind, count.total())), numbers(count))));
        }
    }
    if counts.is_empty() {
        let name = w.target.as_ref().map_or("", |t| t.name);
        counts.push(line("", t_args("azimport-found-nothing", &[("app", Arg::from(name)), ("file", Arg::from(w.picked.as_str()))])));
    }
    if !plan.services.is_empty() {
        out.push(line("font-weight: bold;", plan.services.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")));
    }
    out.push(column("gap: 4px;", counts).with_id(ids::id(ids::COUNTS)));
    if copies > 0 {
        out.push(flex_row(
            "gap: 6px;",
            vec![
                CheckBox::create(w.copies)
                    .with_accessibility_name(label("azimport-copies"))
                    .with_on_toggle(me.clone(), on_copies as CheckBoxOnToggleCallbackType)
                    .dom()
                    .with_id(ids::id(ids::COPIES)),
                text(label("azimport-copies")),
            ],
        ));
    }
    let mut lines = left_lines(&plan.left);
    for (kind, count) in &plan.others {
        lines.push(line(SOFT, format!("{}: {}", t_args("azimport-for-other-app", &[("app", Arg::from(kind.app()))]), t_text(&report::counted(*kind, *count)))));
    }
    out.push(column(LIST, lines).with_id(ids::id(ids::LEFT)));
    let chosen = plan.chosen(w.copies).count();
    let mut buttons = Vec::new();
    if chosen > 0 {
        buttons.push(primary(&t_args("azimport-import", &[("count", Arg::from(chosen))]), ids::id(ids::IMPORT), me, on_import as ButtonOnClickCallbackType));
    }
    buttons.push(button("azimport-back", ids::id(ids::BACK), me, on_back as ButtonOnClickCallbackType));
    out.push(flex_row("gap: 8px; flex-shrink: 0;", buttons));
    out
}

fn finished(done: &Finished, me: &RefAny) -> Vec<Dom> {
    let outcome = &done.outcome;
    let mut out = Vec::new();
    let taken = outcome.written.iter().map(|(kind, n)| line("", t_text(&report::counted(*kind, *n)))).collect();
    out.push(column("gap: 4px;", taken).with_id(ids::id(ids::COUNTS)));
    let left: Vec<Left> = done.plan.left.iter().chain(&outcome.left).cloned().collect();
    out.push(column(LIST, left_lines(&left)).with_id(ids::id(ids::LEFT)));
    let mut buttons = Vec::new();
    if outcome.total() > 0 {
        buttons.push(button("azimport-undo", ids::id(ids::UNDO), me, on_undo as ButtonOnClickCallbackType));
    }
    buttons.push(button("azimport-save-report", ids::id(ids::REPORT), me, on_report as ButtonOnClickCallbackType));
    buttons.push(primary("azimport-back", ids::id(ids::BACK), me, on_back as ButtonOnClickCallbackType));
    out.push(flex_row("gap: 8px; flex-shrink: 0; flex-wrap: wrap;", buttons));
    out
}

// ==== What happens ====

/// A button of a past import.
struct RunRef {
    window: RefAny,
    id: String,
}

/// Runs `f` on the window's state and draws again.
fn with(data: &mut RefAny, f: impl FnOnce(&mut Window) -> Update) -> Update {
    data.downcast_mut::<Window>().map_or(Update::DoNothing, |mut w| f(&mut w))
}

fn look_around(data: &mut RefAny, info: &mut CallbackInfo) {
    let me = data.clone();
    let Some((target, board)) = data.downcast_ref::<Window>().and_then(|w| w.target.clone().map(|t| (t, w.board.clone()))) else { return };
    let spec = Spec { verb: "azimport-step-reading", subject: "", budget: None };
    job_ui::spawn_as(info, &me, &board, spec, How::Quiet, move |_| Ok(work::look(&target.places, target.app, target.downloads.as_deref())), on_looked, None);
}

extern "C" fn on_looked(mut data: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        if let Some((_, JobOutcome::Done(look))) = job_ui::finished::<Look>(&mut msg, &w.board) {
            w.look = look;
        }
        Update::RefreshDomAllWindows
    })
}

/// A timer of the main window, for as long as the import window is open or works.
struct Watch {
    window: RefAny,
    number: u64,
}

fn watch(window: &RefAny, info: &mut CallbackInfo) {
    let Some(number) = window.clone().downcast_ref::<Window>().map(|w| w.watch) else { return };
    let timer = Timer::create(RefAny::new(Watch { window: window.clone(), number }), on_watch, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(WATCH_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_watch(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((mut window, number)) = data.downcast_ref::<Watch>().map(|w| (w.window.clone(), w.number)) else { return TimerCallbackReturn::terminate_unchanged() };
    let (news, target, app, goes_on) = {
        let Some(mut w) = window.downcast_mut::<Window>() else { return TimerCallbackReturn::continue_unchanged() };
        if w.watch != number {
            return TimerCallbackReturn::terminate_unchanged();
        }
        (w.news.take(), w.target.clone(), w.app.clone(), w.open || matches!(w.stage, Stage::Busy { .. }))
    };
    // the window's state is let go before the app is asked: its answer may look at the host
    let shown = match (news, target, app) {
        (Some(removed), Some(target), Some(mut app)) => (target.on_changed)(&mut app, &mut info.callback_info, &removed),
        _ => false,
    };
    match (goes_on, shown) {
        (true, true) => TimerCallbackReturn::continue_and_refresh_dom(),
        (true, false) => TimerCallbackReturn::continue_unchanged(),
        (false, true) => TimerCallbackReturn::terminate_and_refresh_dom(),
        (false, false) => TimerCallbackReturn::terminate_unchanged(),
    }
}

/// Reads the picked files on a thread.
fn read(data: &mut RefAny, info: &mut CallbackInfo, files: Vec<PathBuf>) {
    let me = data.clone();
    if files.is_empty() {
        return;
    }
    // asked before the window's own state is taken
    let asked = data.downcast_ref::<Window>().and_then(|w| Some((w.target.as_ref()?.shown, w.app.clone()?)));
    let shown = asked.map(|(shown, mut app)| shown(&mut app)).unwrap_or_default();
    let words = Words { archive: t("azimport-word-archive"), comments: t("azimport-word-comments"), start: t("azimport-word-start"), created: t("azimport-word-created"), modified: t("azimport-word-modified") };
    let started = {
        let Some(mut w) = data.downcast_mut::<Window>() else { return };
        if !matches!(w.stage, Stage::Choose | Stage::Done(_)) {
            return;
        }
        let Some(target) = w.target.clone() else { return };
        let name = files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        w.picked = azul_storage::names::escaped(&name);
        w.notice = None;
        // a dialog answered while the question of an undo stands: the question is over
        w.asking = None;
        w.kept.clear();
        w.copies = false;
        w.stage = Stage::Busy { stop: true };
        (target, w.board.clone(), w.picked.clone())
    };
    let (target, board, name) = started;
    let spec = Spec { verb: "azimport-reading", subject: &name, budget: None };
    job_ui::spawn(info, &me, &board, spec, move |token| work::read(&files, target.kinds, &Places { shown, ..target.places }, &words, token), on_read, None);
}

extern "C" fn on_read(mut data: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        let Some((_, outcome)) = job_ui::finished::<Ready>(&mut msg, &w.board) else { return Update::DoNothing };
        w.stage = match outcome {
            JobOutcome::Done(ready) => Stage::Preview(Box::new(ready)),
            JobOutcome::Stopped(_) => Stage::Choose,
            JobOutcome::Failed(said) => {
                w.notice = Some(said);
                Stage::Choose
            }
        };
        Update::RefreshDomAllWindows
    })
}

extern "C" fn on_choose_file(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_multiple_files(label("azimport-title"), OptionString::None, OptionFileTypeList::None, data, on_files_picked);
    Update::DoNothing
}

extern "C" fn on_files_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenMultiResult::downcast(result).into_option() else { return Update::DoNothing };
    let files: Vec<PathBuf> = picked.paths.iter().map(|p| PathBuf::from(p.as_string().as_str())).collect();
    if files.is_empty() {
        return refused(&mut data, picked.error);
    }
    read(&mut data, &mut info, files);
    Update::RefreshDom
}

extern "C" fn on_choose_folder(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_directory(label("azimport-title"), OptionString::None, data, on_folder_picked);
    Update::DoNothing
}

extern "C" fn on_folder_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else { return Update::DoNothing };
    let Some(path) = picked.path.into_option() else { return refused(&mut data, picked.error) };
    read(&mut data, &mut info, vec![PathBuf::from(path.as_string().as_str())]);
    Update::RefreshDom
}

extern "C" fn on_from_drain(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let dir = data.downcast_ref::<Window>().and_then(|w| w.look.drain.as_ref().map(|(dir, _)| dir.clone()));
    if let Some(dir) = dir {
        read(&mut data, &mut info, vec![dir]);
    }
    Update::RefreshDom
}

extern "C" fn on_copies(mut data: RefAny, _info: CallbackInfo, state: CheckBoxState) -> Update {
    with(&mut data, |w| {
        w.copies = state.checked;
        Update::RefreshDom
    })
}

extern "C" fn on_back(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let drawn = with(&mut data, |w| {
        if !matches!(w.stage, Stage::Busy { .. }) {
            w.stage = Stage::Choose;
            w.notice = None;
        }
        Update::RefreshDom
    });
    look_around(&mut data, &mut info);
    drawn
}

extern "C" fn on_import(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let me = data.clone();
    let started = {
        let Some(mut w) = data.downcast_mut::<Window>() else { return Update::DoNothing };
        let Some(target) = w.target.clone() else { return Update::DoNothing };
        let ready = match std::mem::replace(&mut w.stage, Stage::Busy { stop: true }) {
            Stage::Preview(ready) => ready,
            // a second click while the first one works
            other => {
                w.stage = other;
                return Update::DoNothing;
            }
        };
        w.notice = None;
        // the Stop is a token of its own: the job is never thrown away with its result
        let (_, stop) = w.stopper.start("azimport-step-writing", "", None);
        (target, ready, stop, w.copies, w.board.clone())
    };
    let (target, ready, stop, copies, board) = started;
    let spec = Spec { verb: "azimport-step-writing", subject: "", budget: None };
    job_ui::spawn_as(&mut info, &me, &board, spec, How::Fixed, move |_| work::import(*ready, &target.places, target.app, copies, &stop), on_imported, None);
    Update::RefreshDom
}

extern "C" fn on_imported(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let me = data.clone();
    let (target, board, kept) = {
        let Some(mut w) = data.downcast_mut::<Window>() else { return Update::DoNothing };
        let Some((_, outcome)) = job_ui::finished::<Finished>(&mut msg, &w.board) else { return Update::DoNothing };
        w.stopper = Board::default();
        let mut kept = None;
        match outcome {
            JobOutcome::Done(done) => {
                w.tell(&done.outcome.removed);
                let count = done.outcome.total();
                let key = if done.outcome.run.ended == Ended::Stopped { "azimport-stopped" } else { "azimport-done" };
                w.notice = Some(Phrase::new(key).arg("count", count).into());
                kept = Some((done.outcome.run.id.clone(), report::text(&done.plan, Some(&done.outcome), &t_text)));
                println!("AZIMPORT_DONE {count}");
                w.stage = Stage::Done(Box::new(done));
            }
            JobOutcome::Failed(said) => {
                w.tell(&[]);
                w.notice = Some(said);
                w.stage = Stage::Choose;
            }
            JobOutcome::Stopped(_) => {
                w.tell(&[]);
                w.stage = Stage::Choose;
            }
        }
        (w.target.clone(), w.board.clone(), kept)
    };
    if let (Some(target), Some((id, text))) = (target, kept) {
        let spec = Spec { verb: "azimport-save-report", subject: "", budget: None };
        job_ui::spawn_as(&mut info, &me, &board, spec, How::Quiet, move |_| { work::keep_report(&target.places, target.app, &id, &text); Ok(()) }, on_kept, None);
    }
    Update::RefreshDomAllWindows
}

extern "C" fn on_kept(mut data: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        let _ = job_ui::finished::<()>(&mut msg, &w.board);
        Update::DoNothing
    })
}

extern "C" fn on_stop(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        if w.stopper.cancel_newest().is_none() {
            w.board.cancel_newest();
        }
        Update::RefreshDom
    })
}

extern "C" fn on_undo(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        if let Stage::Done(done) = &w.stage {
            w.asking = Some(done.outcome.run.id.clone());
        }
        Update::RefreshDom
    })
}

extern "C" fn on_undo_earlier(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut window, id)) = data.downcast_ref::<RunRef>().map(|r| (r.window.clone(), r.id.clone())) else { return Update::DoNothing };
    with(&mut window, |w| {
        w.asking = Some(id);
        Update::RefreshDom
    })
}

extern "C" fn on_undo_no(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        w.asking = None;
        Update::RefreshDom
    })
}

extern "C" fn on_undo_yes(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let me = data.clone();
    let started = {
        let Some(mut w) = data.downcast_mut::<Window>() else { return Update::DoNothing };
        let (Some(id), Some(target)) = (w.asking.take(), w.target.clone()) else { return Update::DoNothing };
        w.notice = None;
        w.stage = Stage::Busy { stop: false };
        (id, target, w.board.clone())
    };
    let (id, target, board) = started;
    let spec = Spec { verb: "azimport-step-undoing", subject: "", budget: None };
    job_ui::spawn_as(&mut info, &me, &board, spec, How::Fixed, move |token| work::undo(&target.places, target.app, &id, token), on_undone, None);
    Update::RefreshDom
}

extern "C" fn on_undone(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    {
        let Some(mut w) = data.downcast_mut::<Window>() else { return Update::DoNothing };
        let Some((_, outcome)) = job_ui::finished::<Undone>(&mut msg, &w.board) else { return Update::DoNothing };
        w.stage = Stage::Choose;
        w.tell(if let JobOutcome::Done(undone) = &outcome { &undone.files } else { &[] });
        w.notice = match outcome {
            JobOutcome::Done(undone) => {
                println!("AZIMPORT_UNDONE {} {}", undone.removed, undone.kept.len());
                w.kept = undone.kept.clone();
                let said = Text::from(Phrase::new("azimport-undone").arg("count", undone.removed));
                Some(if undone.kept.is_empty() { said } else { said.then(", ").then(Phrase::new("azimport-kept").arg("count", undone.kept.len())) })
            }
            JobOutcome::Failed(said) => Some(said),
            JobOutcome::Stopped(_) => None,
        };
    }
    look_around(&mut data, &mut info);
    Update::RefreshDomAllWindows
}

extern "C" fn on_report(mut data: RefAny, _info: CallbackInfo) -> Update {
    let said = data.downcast_ref::<Window>().and_then(|w| match &w.stage {
        Stage::Done(done) => Some(report::text(&done.plan, Some(&done.outcome), &t_text)),
        _ => None,
    });
    let Some(said) = said else { return Update::DoNothing };
    let _request = FileDialog::export_bytes(t("azimport-report-file").as_str(), "text/plain", said.into_bytes(), data, on_report_written);
    Update::DoNothing
}

extern "C" fn on_report_written(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(result) = ExportResult::downcast(result).into_option() else { return Update::DoNothing };
    if result.saved_as.is_some() {
        with(&mut data, |w| {
            w.notice = Some(Text::key("azimport-report-saved"));
            Update::RefreshDom
        })
    } else {
        refused(&mut data, result.error)
    }
}

/// The system could not do it: its reason. `None` is a cancel, which needs no word.
fn refused(data: &mut RefAny, error: OptionString) -> Update {
    let Some(why) = error.into_option() else { return Update::DoNothing };
    with(data, |w| {
        w.notice = Some(Text::plain(why.as_str()));
        Update::RefreshDom
    })
}

/// The window closes. A job that runs goes on: an import is not cut in the middle by a closed window, and opening the window again shows it.
extern "C" fn on_close_requested(mut data: RefAny, _info: CallbackInfo) -> Update {
    with(&mut data, |w| {
        w.open = false;
        if !matches!(w.stage, Stage::Busy { .. }) {
            // the picked files are let go
            w.stage = Stage::Choose;
        }
        Update::DoNothing
    })
}
