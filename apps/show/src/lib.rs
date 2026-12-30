//! AzShow: a PowerPoint-style presentation editor on the public azul API.
//!
//! The window is azul's `AppFrame` (`WindowDecorations::NoTitle`): a full-height SIDEBAR that
//! lists the open decks (each with its sync pie and its collaboration icon, UI only) and the
//! slides of the shown one and, collapsed to the 18 px rail, carries the quick access (a new
//! slide, the next layout, the next theme colour, the show, undo) at the bottom where the thumb
//! is; the tab RIBBON whose tabs are the title bar (File shows the location of the deck, then
//! Home, Insert, Design, Present); the deck as one flowing document (`flow_ui`), and at one switch
//! the slide on its desk with the thumbnails beside it; a notes
//! pane that comes on demand (azul's `Preview`, closed by default: the speaker notes while you
//! edit, the Find pane); the status bar. File's pages (Info, New, Open, Save, Export, Template, Close, Options, About) are the body of the
//! frame while FILE is the selected tab. All of it sits inside a `ShellThemeScope`, behind a `CloseGuard` that asks "Save
//! changes?"; it follows the app theme (flat / flora) and the OS mode, on a desktop and on a
//! phone from one model (a window under 600 dp is a phone's: the rail, the pushed drawer, icon
//! tabs, the bottom pane). The slide show runs full screen in the main window with the presenter
//! view in a second one. Decks are files (`show/<id>/deck.json`, `show/<id>/media/`) written
//! through azlin-storage from a `Thread`; a `.show` file from anywhere opens as a deck of its own.
//!
//! On stdout, for scripts (`scripts/azshow_e2e.py`): `AZSHOW_READY`,
//! `AZSHOW_DECK <id>` (a deck is open), `AZSHOW_SWITCHED <id>` (another open deck is shown),
//! `AZSHOW_SLIDE <n>` (1-based, the slide on the canvas), `AZSHOW_SLIDES <count> <current>` (a
//! new slide), `AZSHOW_ORDER <slide id,...>` (the rail / sorter moved slides),
//! `AZSHOW_FRAME <element id> x y w h rotation` (a drag or nudge committed),
//! `AZSHOW_VIEW <name>`, `AZSHOW_OBJECT <element id>` (an object was chosen in the flow), `AZSHOW_SHOW <slide> <step>` (the show moved),
//! `AZSHOW_SHOW_ENDED` (past the last slide), `AZSHOW_SHOW_CLOSED` (the show is over), `AZSHOW_SAVED <id>`,
//! `AZSHOW_OPENED <id>`, `AZSHOW_IMPORTED <id>` (a `.show` file became a deck), `AZSHOW_RENAMED <title>`,
//! `AZSHOW_LISTED <n>`, `AZSHOW_EXPORTED <kind> <bytes>`,
//! `AZSHOW_PREVIEW <transition <kind>|build <click>>` (a preview starts on the canvas),
//! `AZSHOW_PLAYED <transition|build> <frames> <ms>` (a transition or build played out, in the
//! show or as a preview, having drawn `<frames>` frames).

pub mod app;
pub mod args;
mod backstage;
pub mod commands;
pub mod editor;
pub mod find;
mod find_ui;
pub mod flow;
pub mod flow_doc;
mod flow_labels;
pub mod flow_ui;
pub mod flow_view;
pub mod ids;
pub mod insert;
mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod limits;
pub mod markdown;
mod md_dialect;
mod md_export;
pub mod md_files;
mod md_import;
mod md_read;
mod md_scan;
mod md_text;
pub mod model;
pub mod nav;
pub mod office;
pub mod opening;
pub mod pane;
pub mod quick;
pub mod render;
mod ribbon;
mod show;
mod sample_de;
pub mod storage;
pub mod structure;
pub mod template;
pub mod template_store;
pub mod text;
mod text_edit;
pub mod themes;
mod ui_frame;
mod ui_insert;
mod ui_location;
mod ui_notes;
mod ui_section;
mod ui_search;
mod ui_sheet;
mod ui_sidebar;
mod ui_template;
pub mod view_choice;
pub mod views;

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use azul::{
    callbacks::{
        CallbackInfo, CloseGuardDirtyCheckCallbackType, CloseGuardOnEventCallbackType, LayoutCallbackInfo,
        RefAny, TimerCallbackInfo,
        TimerCallbackReturn, Update,
    },
    css::EventFilter,
    dom::{Dom, DomId, LifecycleEvent, VirtualKeyCode},
    error::{ResultParsedSvgSvgParseError, ResultRawImageDecodeImageError},
    image::{ImageRef, RawImage},
    option::OptionLifecycleEvent,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    svg::{CssPath, CssPathSelector, ParsedSvg, SvgFitTo, SvgParseOptions, SvgRenderOptions},
    task::{
        TerminateTimer, Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg,
        Timer, TimerId,
    },
    time::{Duration, SystemTimeDiff},
    vec::U8VecRef,
    widgets::{CloseGuardDocumentState, CloseGuardEvent, CloseGuardEventKind, Titlebar},
    window::WindowEventFilter,
};
use azul_appkit::{
    flow::Quick as TextTool,
    l10n::{t, t_args, Arg},
    ui as kit, AboutInfo, Shortcut,
};
use azul_appkit::safe_write::Seen;
use azul_storage::Drive;

pub use crate::args::{Args, StartScreen};
use crate::{
    app::{AppState, BackstagePage, Command, Screen, View, NEW_SLIDE_LAYOUT},
    storage::{Job, Outcome},
};

/// A widget's text: a key said in the window's language, plain words (a deck's title) as they
/// are. Every module of AzShow says its words through it.
fn s(text: &str) -> AzString {
    azul_appkit::l10n::label(text)
}

/// The shell accent that goes with the deck's theme.
fn accent_of(st: &AppState) -> ShellThemeAccent {
    themes::accent(st.editor().map_or(1, |e| themes::index_of(&e.deck.theme)))
}

/// The main window's layout.
extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let app = data.clone();
    // Reading the mode and the theme makes a switch of either rebuild the window.
    let _mode = info.get_mode();
    let _theme = info.get_theme();
    let (w, h) = (info.get_window_width(), info.get_window_height());
    // The engine's one rule for a phone's layout, asked while the DOM is built (a resize across 600 dp builds it again).
    let phone = azul_appkit::shell::is_phone();
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.phone = phone;
        st.layouts = st.layouts.wrapping_add(1);
        // The sidebar is the rail on a phone and open on a desktop, from the first layout and whenever the window crosses between the two.
        // The thumbnails stand beside the slide on a desktop and under it on a phone.
        let st = &mut *st;
        azul_appkit::shell::follow_form_factor(&mut st.form_seen, &mut st.sidebar, phone);
        flow_ui::prepare(st);
        st.leave_format_tab();
    }
    let Some(guard) = data.downcast_ref::<AppState>() else {
        return Dom::create_body();
    };
    let st = &*guard;
    let content = if st.screen == Screen::Show {
        show::show_screen(&app, st, w, h)
    } else {
        // The frame: the sidebar, the ribbon (the tabs are the title bar; on a phone they stand in the status bar's band beside the
        // camera), the deck's view or the File pages, the status bar.
        ui_frame::editor_frame(st, &app, &info, phone)
    };
    // "Save changes?" before the window closes with an unsaved deck: the
    // close request is held while a deck is dirty, the standard question
    // shows, the answer comes to on_close_guard. Whether a deck is dirty is
    // asked when the close arrives (deck_dirty_now): typing in the speaker
    // notes or a text box marks it without a rebuild, so the state this DOM
    // was built with can be stale.
    let title = st.editor().map_or_else(|| t("azshow-presentation"), |e| e.deck.title.clone());
    let guarded = kit::close_guard(content, &title)
        .with_dirty_check(app.clone(), deck_dirty_now as CloseGuardDirtyCheckCallbackType)
        .with_asking(st.asking_close)
        .with_on_event(app.clone(), on_close_guard as CloseGuardOnEventCallbackType)
        .dom();
    let mut root = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(guarded);
    // A protected file asks for its password in a dialog over the window (`opening::ask_for_password`).
    if let Some(ask) = &st.password_ask {
        root.add_child(azul_appkit::office_password_ui::dialog::<AppState>(ask, &app));
    }
    // The scope as the window's body: no UA margin, the full window height.
    Dom::create_body()
        .with_css("display: flex; flex-direction: column; margin: 0px; padding: 0px; height: 100%;")
        .with_child(ShellThemeScope::create(root).with_accent(accent_of(st)).dom())
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app, on_window_key)
}

/// The close guard asks this when a close request arrives: does some open
/// deck have unsaved work now? The text being typed is folded into the shown
/// deck first, so typing not left yet counts.
extern "C" fn deck_dirty_now(mut data: RefAny, mut info: CallbackInfo) -> CloseGuardDocumentState {
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return CloseGuardDocumentState::Saved;
    };
    let st = &mut *guard;
    commands::sync_editing(st, &mut info);
    if st.any_dirty() {
        CloseGuardDocumentState::Unsaved
    } else {
        CloseGuardDocumentState::Saved
    }
}

/// The close guard's answers: ask, save every deck with changes then close,
/// close without saving, or stay.
extern "C" fn on_close_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match event.kind {
        CloseGuardEventKind::Ask => st.asking_close = true,
        CloseGuardEventKind::Save => {
            st.asking_close = false;
            st.close_after_save = true;
            // every deck with changes is written; the window goes once the last write answers
            commands::finish_close(st, &mut info, &handle);
        }
        CloseGuardEventKind::Discard => {
            // The guard closes the window itself, judged by the DOM rebuilt
            // from this state: the decks with changes close without writing,
            // so no text being typed is left to count as unsaved.
            st.discard_dirty();
        }
        CloseGuardEventKind::Cancel => st.asking_close = false,
    }
    Update::RefreshDom
}

/// The presenter window's layout.
pub extern "C" fn presenter_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<AppState>() else {
        return Dom::create_body();
    };
    let st = &*guard;
    let column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(Titlebar::create(s("azshow-presenter-title")).without_border_bottom().dom())
        .with_child(show::presenter(&app, st));
    Dom::create_body()
        .with_css("display: flex; flex-direction: column; margin: 0px; padding: 0px; height: 100%;")
        .with_child(ShellThemeScope::create(column).with_accent(accent_of(st)).dom())
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app, on_window_key)
}

/// The presenter window is up: it refreshes its clock and closes itself
/// when the show is over.
pub extern "C" fn on_presenter_created(data: RefAny, mut info: CallbackInfo) -> Update {
    let timer = Timer::create(data, presenter_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(500)));
    info.add_timer(TimerId::unique(), timer);
    Update::DoNothing
}

extern "C" fn presenter_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let over = data.downcast_ref::<AppState>().is_none_or(|st| st.show.is_none());
    if over {
        info.callback_info.close_window();
        return TimerCallbackReturn {
            should_update: Update::DoNothing,
            should_terminate: TerminateTimer::Terminate,
        };
    }
    TimerCallbackReturn {
        should_update: Update::RefreshDom,
        should_terminate: TerminateTimer::Continue,
    }
}

/// The window of the show looks whether the show is over: it may have ended in the presenter's window.
pub extern "C" fn on_show_watch(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let frame = data.downcast_ref::<AppState>().and_then(|st| st.show.is_none().then_some(st.return_frame));
    let Some(frame) = frame else {
        return TimerCallbackReturn { should_update: Update::DoNothing, should_terminate: TerminateTimer::Continue };
    };
    commands::leave_full_screen(frame, &mut info.callback_info);
    let app = data.clone();
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        // the flow goes on at the slide the show ended on
        flow_ui::show_after(&mut st, &mut info.callback_info, &app);
    }
    TimerCallbackReturn { should_update: Update::DoNothing, should_terminate: TerminateTimer::Terminate }
}

/// Once a second: the decks with changes are written when it is time (`commands::autosave`).
extern "C" fn on_autosave_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let mut should_update = Update::DoNothing;
    if let Some(mut guard) = data.downcast_mut::<AppState>() {
        commands::autosave(&mut guard, &mut info.callback_info, &app);
        // the settings close without a word to the app
        flow_ui::arrive(&mut guard, &mut info.callback_info, &app);
        // a title was typed in the flow: the slide list says it
        if core::mem::take(&mut guard.flow_titles) {
            should_update = Update::RefreshDom;
        }
    }
    TimerCallbackReturn { should_update, should_terminate: TerminateTimer::Continue }
}

/// The build / transition player (`commands::armed`): rebuilds the windows
/// (the show and its presenter, or the editor with its preview) every frame
/// until its play is done; stops when another play took its place. On the
/// last frame `AZSHOW_PLAYED <transition|build> <frames drawn> <ms>`.
pub extern "C" fn on_play_tick(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let stop = TimerCallbackReturn {
        should_update: Update::DoNothing,
        should_terminate: TerminateTimer::Terminate,
    };
    let tick = data.downcast_ref::<crate::app::PlayTick>().map(|t| (t.app.clone(), t.timer));
    let Some((mut app, timer)) = tick else {
        return stop;
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return stop;
    };
    let st = &mut *guard;
    let in_show = st.show.is_some();
    let slot = match st.show.as_mut() {
        Some(rt) => &mut rt.play,
        None => &mut st.preview,
    };
    let Some((done, label, frames, ms)) = slot.as_ref().filter(|p| p.timer == timer).map(|p| {
        let label = if p.transition.is_some() { "transition" } else { "build" };
        (p.done(), label, p.frames.get(), p.duration_ms)
    }) else {
        return stop;
    };
    // The show runs in two windows; the preview in the editor's.
    let should_update = if in_show { Update::RefreshDomAllWindows } else { Update::RefreshDom };
    if done {
        *slot = None;
        println!("AZSHOW_PLAYED {label} {frames} {ms}");
        return TimerCallbackReturn {
            should_update,
            should_terminate: TerminateTimer::Terminate,
        };
    }
    TimerCallbackReturn {
        should_update,
        should_terminate: TerminateTimer::Continue,
    }
}

/// After the next layout, the focus goes into the text being edited.
pub fn focus_text_soon(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), focus_text_tick, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(80)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn focus_text_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let target = data
        .downcast_mut::<AppState>()
        .and_then(|mut st| st.focus_text.take());
    if let Some(id) = target {
        info.callback_info.set_focus_to_path(
            DomId { inner: 0 },
            CssPath {
                selectors: vec![CssPathSelector::Id(AzString::from(id))].into(),
            },
        );
    }
    TimerCallbackReturn {
        should_update: Update::DoNothing,
        should_terminate: TerminateTimer::Terminate,
    }
}

// ==== The storage thread ====

struct JobInit {
    job: Option<Job>,
    drive: Arc<dyn Drive>,
    seen: Arc<Seen>,
    number: u64,
}

struct JobDone {
    outcome: Option<Outcome>,
}

/// Runs `job` on a storage thread over the app's one drive. `seen`: what the window saw of its files.
pub fn spawn_storage(info: &mut CallbackInfo, app: &RefAny, drive: Arc<dyn Drive>, seen: Arc<Seen>, job: Job) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit { job: Some(job), number: seen.number(), drive, seen }),
            app.clone(),
            storage_thread,
        ),
    );
}

extern "C" fn storage_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((job, drive, seen, number)) = init.downcast_mut::<JobInit>().and_then(|mut i| {
        let job = i.job.take()?;
        Some((job, Arc::clone(&i.drive), Arc::clone(&i.seen), i.number))
    }) else {
        return;
    };
    let outcome = storage::run_job_seen(&*drive, &seen, job, number);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_storage_done,
        RefAny::new(JobDone { outcome: Some(outcome) }),
    )));
}

/// The pictures of a deck as the renderer takes them (media key, decoded image); one that cannot be decoded is a placeholder.
fn decode_pictures(media: Vec<(String, Vec<u8>)>) -> HashMap<String, ImageRef> {
    media.into_iter().filter_map(|(key, bytes)| decode_image(&bytes).map(|image| (key, image))).collect()
}

/// A picture's bytes decoded for the renderer: a raster image, or an SVG
/// drawn by azul's SVG renderer 1600 px wide (sharp on a full slide).
fn decode_image(bytes: &[u8]) -> Option<ImageRef> {
    if let ResultRawImageDecodeImageError::Ok(image) = RawImage::decode_image_bytes_any(U8VecRef::from(bytes)) {
        return ImageRef::create_rawimage(image).into_option();
    }
    if !bytes.windows(4).any(|w| w == b"<svg") {
        return None;
    }
    let parsed = match ParsedSvg::from_bytes(U8VecRef::from(bytes), SvgParseOptions::create_default()) {
        ResultParsedSvgSvgParseError::Ok(parsed) => parsed,
        ResultParsedSvgSvgParseError::Err(_) => return None,
    };
    let mut options = SvgRenderOptions::create_default();
    options.fit = SvgFitTo::Width(1600);
    ImageRef::create_rawimage(parsed.render(options).into_option()?).into_option()
}

extern "C" fn on_storage_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(outcome) = msg.downcast_mut::<JobDone>().and_then(|mut d| d.outcome.take()) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    st.busy = st.busy.saturating_sub(1);
    // a deck that another device changed: this one goes on as a deck of its own, and its save is a save like any other
    let (outcome, parted) = match outcome {
        Outcome::Parted { from, to, title } => {
            // said once: a save that was sent before the window knew comes back the same way
            let known = st.open.iter().any(|d| d.editor.deck.id == to);
            let before = match st.open.iter_mut().find(|d| d.editor.deck.id == from) {
                Some(d) => Some(d.editor.part_as(&to, &title)),
                // it was closed meanwhile: the person hears that there are two now
                None if !known => Some(azul_appkit::own_version::without_mark(&title).to_string()),
                None => None,
            };
            if st.flow_at.as_deref() == Some(from.as_str()) {
                st.flow_at = Some(to.clone());
            }
            (Outcome::Saved(Ok(to)), before)
        }
        other => (other, None),
    };
    match outcome {
        // it was made into a save above
        Outcome::Parted { .. } => {}
        Outcome::Saved(Ok(id)) => {
            // the deck may have been closed while its write was on the way
            let mut quiet = false;
            if let Some(d) = st.open.iter_mut().find(|d| d.editor.deck.id == id) {
                d.saving = false;
                d.save_failed = false;
                d.written = true;
                quiet = d.autosaved;
            }
            if !quiet {
                st.message = t("azshow-saved");
            }
            if let Some(title) = parted {
                st.message = t_args("azshow-changed-elsewhere", &[("title", Arg::from(title))]);
            }
            println!("AZSHOW_SAVED {id}");
            commands::write_again(st, &mut info, &handle, &id);
            commands::finish_closing(st, &mut info, &handle, &id);
            // "Save" in the close question: the window goes once the last write is answered.
            commands::finish_close(st, &mut info, &handle);
        }
        Outcome::Saved(Err((id, why))) => {
            // A failed save keeps the window (and the work) open: the deck is changed still.
            if let Some(d) = st.open.iter_mut().find(|d| d.editor.deck.id == id) {
                d.saving = false;
                d.save_failed = true;
                d.closing = false;
                d.editor.dirty = true;
            }
            st.close_after_save = false;
            st.message = t_args("azshow-not-saved", &[("why", Arg::from(why))]);
        }
        Outcome::Exported(Ok(key)) => {
            let said = commands::share_out(st, &mut info, &key);
            st.message = said;
            println!("AZSHOW_EXPORTED {key}");
        }
        Outcome::Exported(Err(e)) => st.message = t_args("azshow-not-exported", &[("why", Arg::from(e.to_string()))]),
        Outcome::Loaded(Ok((deck, media))) => {
            let id = deck.id.clone();
            if commands::open_deck(st, *deck, decode_pictures(media), true) {
                st.message = t("azshow-opened");
            }
            println!("AZSHOW_OPENED {id}");
        }
        Outcome::Loaded(Err(e)) => st.message = t_args("azshow-open-failed", &[("why", Arg::from(e.to_string()))]),
        Outcome::Listed(Ok(decks)) => {
            println!("AZSHOW_LISTED {}", decks.len());
            st.decks = decks;
        }
        Outcome::Listed(Err(e)) => st.message = t_args("azshow-list-failed", &[("why", Arg::from(e.to_string()))]),
        Outcome::MediaStored(Ok((deck, key, bytes))) => match decode_image(&bytes) {
            Some(image) => {
                let size = image.get_size();
                // the picture goes to the deck it was picked for, shown or not
                if let Some(at) = st.index_of(&deck) {
                    st.open[at].media.insert(key.clone(), image);
                    let instead_of = st.replace_object.take();
                    if instead_of.is_some_and(|id| st.open[at].editor.replace_with_picture(id, &key)) {
                        flow_ui::after_command(st, &mut info, &handle);
                    } else {
                        let element = st.open[at].editor.insert_image(&key, size.width, size.height);
                        flow_ui::arrived(st, &mut info, &handle, at, element);
                    }
                }
            }
            None => st.message = t("azshow-picture-unreadable"),
        },
        Outcome::MediaStored(Err(e)) => {
            st.message = t_args("azshow-picture-not-stored", &[("why", Arg::from(azul_appkit::l10n::t_text(&e)))]);
        }
        Outcome::Imported(Ok((deck, media))) => {
            let id = deck.id.clone();
            let name = deck.title.clone();
            let missing = storage::pictures_missing(&deck, &media);
            // a deck of its own, pictures and all: the storage thread wrote it into the data tree (the pictures first, then
            // deck.json), so no write is left to answer with "Saved ..." over the sentence that says what was opened
            if commands::open_deck(st, *deck, decode_pictures(media), true) {
                st.message = if missing == 0 {
                    t_args("azshow-imported", &[("name", Arg::from(name))])
                } else {
                    t_args("azshow-imported-missing", &[("name", Arg::from(name)), ("count", Arg::from(missing))])
                };
                println!("AZSHOW_IMPORTED {id}");
            }
        }
        Outcome::Imported(Err(e)) => st.message = t_args("azshow-import-failed", &[("why", Arg::from(e))]),
        Outcome::ImportedOffice(Ok(import)) => {
            let (deck, media) = import.loaded;
            let id = deck.id.clone();
            let name = deck.title.clone();
            if commands::open_deck_from(st, *deck, decode_pictures(media), true, view_choice::Origin::PowerPoint) {
                st.message = t_args("azshow-imported", &[("name", Arg::from(name))]);
                commands::remember_view(st, &mut info, st.active);
                // "Imported X." and what the file has that the deck does not keep, and the slides over the limit
                if let Some(lost) = azul_appkit::office::lost(&import.lost) {
                    st.message = format!("{} {lost}", st.message);
                }
                if import.slides_cut > 0 {
                    let cut = t_args("azshow-slides-cut", &[("count", Arg::from(import.slides_cut)), ("max", Arg::from(limits::MAX_SLIDES))]);
                    st.message = format!("{} {cut}", st.message);
                }
                if let Some(note) = azul_appkit::office::origin_note(import.origin) {
                    st.message = format!("{} {note}", st.message);
                }
                println!("AZSHOW_IMPORTED {id}");
            }
        }
        Outcome::ImportedMarkdown(Ok(made)) => {
            let storage::MarkdownDeck { import, template_missing } = *made;
            let (deck, media) = import.loaded;
            let id = deck.id.clone();
            let name = deck.title.clone();
            if commands::open_deck(st, *deck, decode_pictures(media), true) {
                st.message = markdown_said(&name, &import.report, import.pictures_missing, template_missing.as_deref());
                println!("AZSHOW_IMPORTED {id}");
            }
        }
        Outcome::ImportedMarkdown(Err(e)) => st.message = t_args("azshow-import-failed", &[("why", Arg::from(e))]),
        Outcome::ExportedMarkdown(Ok(made)) => {
            let mut said = commands::share_out(st, &mut info, &made.key);
            for (key, count) in [
                ("azshow-markdown-overrides", made.report.text_overrides),
                ("azshow-markdown-pictures", made.pictures_missing),
            ] {
                if count > 0 {
                    said = format!("{said} {}", t_args(key, &[("count", Arg::from(count))]));
                }
            }
            st.message = said;
            println!("AZSHOW_EXPORTED {}", made.key);
        }
        Outcome::ExportedMarkdown(Err(e)) => st.message = t_args("azshow-not-exported", &[("why", Arg::from(e))]),
        Outcome::Templates(Ok(templates)) => {
            println!("AZSHOW_TEMPLATES {}", templates.len());
            st.templates = templates;
        }
        Outcome::Templates(Err(e)) => st.message = t_args("azshow-templates-failed", &[("why", Arg::from(e))]),
        Outcome::TemplateAdded(Ok(name)) => {
            st.message = t_args("azshow-template-added", &[("name", Arg::from(name))]);
            commands::spawn(&mut info, &handle, st, Job::ListTemplates);
        }
        Outcome::TemplateAdded(Err(e)) => st.message = t_args("azshow-template-not-added", &[("why", Arg::from(azul_appkit::l10n::t_text(&e)))]),
        Outcome::TemplateReady(Ok(ready)) => {
            // the deck it was picked for, shown or not: what was edited meanwhile stays
            if let Some(at) = st.index_of(&ready.deck) {
                commands::sync_editing(st, &mut info);
                st.open[at].media.extend(decode_pictures(ready.pictures));
                st.open[at].editor.take_template(&ready.template);
                flow_ui::after_command(st, &mut info, &handle);
                st.message = t_args("azshow-template-taken", &[("name", Arg::from(&ready.template.name))]);
            }
        }
        Outcome::TemplateReady(Err(e)) => st.message = t_args("azshow-templates-failed", &[("why", Arg::from(e))]),
        Outcome::ImportedOffice(Err(text)) => {
            st.message = t_args("azshow-import-failed", &[("why", Arg::from(azul_appkit::l10n::t_text(&text)))]);
        }
    }
    flow_ui::arrive(st, &mut info, &handle);
    Update::RefreshDom
}

/// What the window says of a Markdown file it opened: its name, and what of the file is not in the deck as it was written.
fn markdown_said(name: &str, report: &markdown::ImportReport, pictures: usize, template: Option<&str>) -> String {
    let mut said = t_args("azshow-imported", &[("name", Arg::from(name))]);
    if report.plain_parts > 0 {
        said = format!("{said} {}", t_args("azshow-markdown-plain", &[("count", Arg::from(report.plain_parts))]));
    }
    if pictures > 0 {
        said = format!("{said} {}", t_args("azshow-markdown-pictures", &[("count", Arg::from(pictures))]));
    }
    if let Some(cut) = report.diagnostics.iter().find_map(|d| match d {
        markdown::Diag::SlidesCut { kept, found } => Some((*kept, found.saturating_sub(*kept))),
        _ => None,
    }) {
        said = format!("{said} {}", t_args("azshow-slides-cut", &[("max", Arg::from(cut.0)), ("count", Arg::from(cut.1))]));
    } else if !report.diagnostics.is_empty() {
        said = format!("{said} {}", t("azshow-markdown-cut"));
    }
    if let Some(template) = template {
        said = format!("{said} {}", t_args("azshow-template-missing", &[("name", Arg::from(template))]));
    }
    said
}

// ==== Keys ====

/// Whether the keyboard is on the canvas, the rail, a button or nowhere, so the
/// clipboard keys and Undo are the slide's, not a text field's. A button of the ribbon keeps the focus after a click: Undo right after
/// it takes back what the button did.
fn canvas_has_focus(info: &CallbackInfo) -> bool {
    let Some(node) = info.get_focused_node().into_option() else {
        return true;
    };
    !info.get_node_attribute(node, "contenteditable").into_option().is_some_and(|v| v.as_str() == "true")
}

/// The editor's shortcuts.
fn editor_shortcut(
    key: VirtualKeyCode,
    primary: bool,
    shift: bool,
    slide_keys: bool,
    editing: bool,
    screen: Screen,
) -> Option<Command> {
    use VirtualKeyCode as K;
    Some(match key {
        K::Escape if editing => Command::StopEditing,
        K::F5 if shift => Command::StartShow { from_current: true },
        K::F5 => Command::StartShow { from_current: false },
        K::S if primary => Command::Save,
        K::M if primary => Command::NewSlide(NEW_SLIDE_LAYOUT),
        K::N if primary && shift => Command::ToggleNotes,
        K::N if primary => Command::NewDeck,
        K::O if primary => Command::OpenBackstage(BackstagePage::Open),
        K::W if primary => Command::CloseDeck,
        K::P if primary => Command::ExportPdf,
        K::Z if primary && shift && slide_keys => Command::Text(TextTool::Redo),
        K::Z if primary && slide_keys => Command::Text(TextTool::Undo),
        K::Y if primary && slide_keys => Command::Text(TextTool::Redo),
        K::D if primary && slide_keys => Command::Duplicate,
        K::G if primary && shift && slide_keys => Command::Ungroup,
        K::G if primary && slide_keys => Command::Group,
        K::C if primary && slide_keys => Command::Text(TextTool::Copy),
        K::X if primary && slide_keys => Command::Text(TextTool::Cut),
        K::V if primary && slide_keys => Command::Text(TextTool::Paste),
        K::A if primary && slide_keys => Command::SelectAll,
        K::H if primary => Command::Find(true),
        K::B if primary => Command::Text(TextTool::Bold),
        K::I if primary => Command::Text(TextTool::Italic),
        K::U if primary => Command::Text(TextTool::Underline),
        K::Escape if screen == Screen::Backstage => Command::CloseBackstage,
        _ => return None,
    })
}

/// A key anywhere in a window: the show's keys during the show, the
/// editor's shortcuts otherwise.
extern "C" fn on_window_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // The kit's settings page covers the window: its keys (Escape = Cancel, F1), and no
    // editor key acts under it.
    let kit_ref = data.downcast_ref::<AppState>().and_then(|st| st.kit.clone());
    if let Some(kit_ref) = kit_ref.filter(kit::settings_open) {
        return kit::handle_key(&kit_ref, &mut info).unwrap_or(Update::DoNothing);
    }
    // The kit's keys outside the show: Mod+, opens the settings, F1 the shortcuts.
    let kit_ref = data.downcast_ref::<AppState>().filter(|st| st.screen != Screen::Show).and_then(|st| st.kit.clone());
    if let Some(update) = kit_ref.and_then(|kit_ref| kit::handle_key(&kit_ref, &mut info)) {
        return update;
    }
    let ks = info.get_current_keyboard_state();
    let Some(key) = ks.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let mods = info.get_key_modifiers();
    let primary = mods.primary_down();
    let cmd = {
        let Some(mut st) = data.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        if st.screen == Screen::Show {
            let last = st.editor().map_or(0, |e| e.deck.shown_slides().last().copied().unwrap_or(0));
            match st.show.as_mut() {
                Some(_) if key == VirtualKeyCode::End => Some(Command::ShowGoto(last)),
                Some(rt) => show::show_key_command(key, &mut rt.typed),
                None => None,
            }
        } else {
            let editing = st.editor().is_some_and(|e| e.editing.is_some());
            // the pages of File cover the slide: no key changes it under them
            let slide_keys = !editing && st.screen == Screen::Editor && canvas_has_focus(&info);
            let cmd = editor_shortcut(key, primary, mods.shift, slide_keys, editing, st.screen);
            // Ctrl+B / I / U in the text being edited are the shared
            // editor's own keys (its selection, its history); the window's
            // only while the canvas has the keys (the whole boxes' text).
            match cmd {
                Some(Command::Text(TextTool::Bold | TextTool::Italic | TextTool::Underline)) if editing || !slide_keys => None,
                other => other,
            }
        }
    };
    match cmd {
        Some(cmd) => {
            info.prevent_default();
            commands::run(&mut data, cmd, &mut info)
        }
        None => Update::DoNothing,
    }
}

// ==== Start ====

/// What the About box and the settings page say.
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzShow",
    version: env!("CARGO_PKG_VERSION"),
    summary: "Presentations: decks as show/<id>/deck.json files, the slide show full screen with a \
              presenter window. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: storage::APP_FOLDER,
};

/// The keys AzShow answers, as the settings page lists them (`Mod` = Cmd
/// on macOS, Ctrl elsewhere). The window's and the canvas's handlers act;
/// this table is what they do.
pub const SHORTCUTS: [Shortcut; 21] = [
    Shortcut::new("azshow-shortcuts-file", "Mod+S", "azshow-shortcut-save"),
    Shortcut::new("azshow-shortcuts-file", "Mod+N", "azshow-shortcut-new"),
    Shortcut::new("azshow-shortcuts-file", "Mod+O", "azshow-shortcut-open"),
    Shortcut::new("azshow-shortcuts-file", "Mod+W", "azshow-shortcut-close"),
    Shortcut::new("azshow-shortcuts-file", "Mod+P", "azshow-shortcut-pdf"),
    Shortcut::new("azshow-shortcuts-slides", "Mod+M", "azshow-shortcut-new-slide"),
    Shortcut::new("azshow-shortcuts-slides", "Mod+D", "azshow-shortcut-duplicate"),
    Shortcut::new("azshow-shortcuts-edit", "Mod+Z / Mod+Y / Mod+Shift+Z", "azshow-shortcut-undo"),
    Shortcut::new("azshow-shortcuts-edit", "Mod+C / Mod+X / Mod+V", "azshow-shortcut-clipboard"),
    Shortcut::new("azshow-shortcuts-edit", "Mod+A", "azshow-shortcut-select-all"),
    Shortcut::new("azshow-shortcuts-edit", "Mod+G / Mod+Shift+G", "azshow-shortcut-group"),
    Shortcut::new("azshow-shortcuts-edit", "Mod+F", "azshow-shortcut-find"),
    Shortcut::new("azshow-shortcuts-text", "Mod+B / Mod+I / Mod+U", "azshow-shortcut-font"),
    Shortcut::new("azshow-shortcuts-canvas", "Arrows", "azshow-shortcut-nudge"),
    Shortcut::new("azshow-shortcuts-canvas", "Tab / Shift+Tab", "azshow-shortcut-next-object"),
    Shortcut::new("azshow-shortcuts-canvas", "Enter / F2", "azshow-shortcut-edit-text"),
    Shortcut::new("azshow-shortcuts-show", "F5 / Shift+F5", "azshow-shortcut-start"),
    Shortcut::new("azshow-shortcuts-show", "Space / Right / Left", "azshow-shortcut-step"),
    Shortcut::new("azshow-shortcuts-show", "B / W", "azshow-shortcut-blank"),
    Shortcut::new("azshow-shortcuts-show", "Escape", "azshow-shortcut-end"),
    Shortcut::new("azshow-shortcuts-view", "Mod+Shift+N", "azshow-shortcut-notes"),
];

/// The data root the kit resolved (`--data-dir`, `AZLIN_DATA`, the user's
/// data folder).
fn kit_data_root(kit_ref: &RefAny) -> PathBuf {
    let mut k = kit_ref.clone();
    k.downcast_ref::<kit::Kit>()
        .map_or_else(|| PathBuf::from(azul_appkit::data::ROOT_DIR), |k| k.data_root.clone())
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    // appkit's --shot.
    if let Some(kit_ref) = st.kit.clone() {
        kit::on_window_created(&kit_ref, &mut info);
    }
    let mut update = Update::DoNothing;
    // The bare argument: the id of a deck of the data folder, or a `.show` file from anywhere.
    if let Some(open) = st.args.open.clone() {
        match args::open_target(&open) {
            args::OpenTarget::Deck(id) => commands::spawn(&mut info, &handle, st, Job::Load { id }),
            args::OpenTarget::File(path) => commands::open_external(st, &mut info, &handle, &path),
        }
    }
    match st.args.screen {
        StartScreen::BackstageOpen => commands::spawn(&mut info, &handle, st, Job::List),
        StartScreen::Show if st.editor().is_some() => update = commands::start_show(st, &mut info, &handle, false),
        _ => {}
    }
    flow_ui::arrive(st, &mut info, &handle);
    // What the system hands to the app (a `.show` file shared to it, "Open with"): the files open like a file the person picked.
    info.set_open_handler(handle.clone(), on_open);
    // What the app said stays for the time its length asks, then the timer takes it away.
    azul_appkit::notice::watch::<AppState>(&handle, &mut info);
    let timer = Timer::create(handle.clone(), on_autosave_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(1_000)));
    info.add_timer(TimerId::unique(), timer);
    // The app's life: a deck with changes is written when the app leaves the foreground.
    info.set_lifecycle_handler(handle, on_lifecycle);
    println!("AZSHOW_READY");
    update
}

/// What the system hands to the app (`CallbackInfo::set_open_handler`): every file of the request opens like a file the person picked
/// (`commands::open_external`: capped, read on a Thread, then a deck of its own); one that did not arrive says why.
extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let arrived = azul_appkit::share::arrived_files(&request);
    if arrived.is_empty() {
        return Update::DoNothing;
    }
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    for file in arrived {
        match file {
            azul_appkit::share::Arrived::File { path, .. } => commands::open_external(st, &mut info, &handle, &path),
            azul_appkit::share::Arrived::Failed { sentence } => st.message = sentence,
        }
    }
    Update::RefreshDom
}

/// The app's life (`CallbackInfo::set_lifecycle_handler`): a phone ends a background process
/// without another word, so every deck with changes is written when the app leaves the foreground,
/// and once more when it is about to end (the file job `Save` runs on a Thread, as before).
extern "C" fn on_lifecycle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let leaving = matches!(
        info.get_lifecycle_event(),
        OptionLifecycleEvent::Some(LifecycleEvent::Paused | LifecycleEvent::WillTerminate)
    );
    if !leaving {
        return Update::DoNothing;
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    commands::save_all(st, &mut info, &app);
    Update::DoNothing
}

/// The deck a start with nothing to open makes: one title slide in the default theme, titled
/// "Presentation" in the language of the thread (`start` runs before a window exists).
fn blank_deck(st: &AppState) -> model::Deck {
    let theme = themes::theme(st.new_theme, st.new_variant, st.new_fonts);
    model::Deck::new(&commands::new_deck_id(), &t("azshow-presentation"), theme, st.new_size)
}

/// Starts AzShow on azlin-appkit: the kit reads the settings file (the app
/// theme and the mode the user picked last time), the data root and the
/// switches; the window is the kit's (`NoTitle`, `--size`, a minimum).
pub fn start(args: Args) {
    let kit_ref = kit::create_kit(args::SPEC, ABOUT, &SHORTCUTS, &[], args.kit.clone());
    // AzShow is always set in flora's red, whatever the other apps show.
    kit::pin_theme(&kit_ref, azul_appkit::Theme::FloraRed);
    // The words first: from here on everything is said in the language chosen (Settings,
    // `--language`; the system's otherwise) - a blank deck's title too.
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != azul_appkit::args::LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let root = kit_data_root(&kit_ref);
    let mut st = AppState::new(args.clone(), root.clone());
    st.kit = Some(kit_ref.clone());
    // Slide Show > Monitors, as it was left.
    st.presenter_monitor = {
        let mut k = kit_ref.clone();
        let value = k
            .downcast_ref::<kit::Kit>()
            .and_then(|k| k.settings.get(crate::app::PresenterMonitor::SETTING).map(str::to_string));
        crate::app::PresenterMonitor::parse(value.as_deref())
    };
    if args.sample() {
        let deck = model::showcase_deck_in(&commands::new_deck_id(), &azul_appkit::l10n::locale());
        commands::open_deck(&mut st, deck, HashMap::new(), false);
    } else if args.starts_with_a_blank_deck() {
        // Nothing to open: a blank presentation, as File > New > Create makes it (one title
        // slide, the default theme), so there is always a deck to type into. It is written when
        // it is saved, not before - an untouched start leaves nothing in the data folder.
        let deck = blank_deck(&st);
        commands::open_deck(&mut st, deck, HashMap::new(), false);
    }
    match args.screen {
        StartScreen::Normal | StartScreen::Show => {}
        StartScreen::Flow => st.view = View::Flow,
        StartScreen::Slides => st.view = View::Slides,
        StartScreen::Sorter => st.view = View::Sorter,
        StartScreen::Notes => st.view = View::NotesPage,
        StartScreen::BackstageNew => {
            st.screen = Screen::Backstage;
            st.page = BackstagePage::New;
        }
        StartScreen::BackstageOpen => {
            st.screen = Screen::Backstage;
            st.page = BackstagePage::Open;
        }
        // The kit's settings page over the window; OK / Cancel show the start screen.
        StartScreen::Options => kit::open_settings(&kit_ref, None),
    }
    eprintln!("[azshow] data root {}", root.display());
    // A phone's window draws under the system bars: the ribbon's strip takes the status bar's band.
    let window = azul_appkit::shell::for_the_phone(kit::window_options(
        &kit_ref,
        layout,
        (1280.0, 800.0),
        (800.0, 520.0),
        on_window_created,
    ));
    azlin_app_identity::this_app!().create_app(RefAny::new(st), config).run(window);
}

#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start(Args::default());
}

#[cfg(test)]
mod ids_tests;
#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
