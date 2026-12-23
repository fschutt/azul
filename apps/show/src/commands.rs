//! Running a [`Command`]: the one place every button, menu item and
//! shortcut ends up. Storage work goes to the storage thread, the show and
//! its presenter window are opened and closed here, the text formats go to
//! the rich text model.

use std::{collections::HashMap, path::Path};

use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    dialog::{FileDialog, FileOpenResult},
    dom::{Callback, Dom, DomId, DomNodeId},
    image::ImageRef,
    option::{OptionFileTypeList, OptionString, OptionU32},
    pdf::Pdf,
    str::String as AzString,
    task::{TerminateTimer, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{RichFormat, RichTextEditorState},
    window::{WindowCreateOptions, WindowDecorations, WindowFrame},
};

use azul_appkit::{
    docs,
    flow::{self, Quick as TextTool},
    l10n::{t, t_args, Arg},
    own_version::without_mark,
};

use crate::{
    app::{
        AppState, BackstagePage, Command, CommandData, Export, OpenDeck, Play, PlayTick, Screen, ShowRuntime,
        TransitionFrom, View,
    },
    args::StartScreen,
    editor::Editor,
    flow_ui, limits,
    markdown::{ExportOptions, ImportOptions},
    model::{showcase_deck_in, Align, Deck, FontScheme, LayoutKind, ObjectKind, ShowMove, ShowState},
    quick,
    render::{self, RenderOptions},
    storage::Job,
    template_store::{self, Pick},
    text, themes,
    view_choice::{self, Origin},
};

/// How much larger or smaller one press makes the text of a box, in the units of the slide.
const GROW_STEP: f32 = 4.0;

/// The name of the file at `path` without its folder, for a sentence the person reads: the whole path when it has no name (`/`, `..`).
#[must_use]
pub(crate) fn file_name_of(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// A button / menu item: runs its [`CommandData`].
pub extern "C" fn on_command(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let (mut app, cmd) = match data.downcast_ref::<CommandData>() {
        Some(d) => (d.app.clone(), d.cmd.clone()),
        None => return Update::DoNothing,
    };
    run(&mut app, cmd, &mut info)
}

/// Runs `cmd` on the app.
pub fn run(app: &mut RefAny, cmd: Command, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let update = apply(&handle, &mut guard, cmd, info);
    flow_ui::arrive(&mut guard, info, &handle);
    update
}

/// Collaboration of open deck `index` switched on or off (UI only: switching it on says the sync kit is not there yet).
fn set_collab(s: &mut AppState, index: usize, on: bool) -> Update {
    let Some(d) = s.open.get_mut(index) else {
        return Update::DoNothing;
    };
    d.collab = on;
    s.message = if on { t(docs::COLLAB_NOTE_KEY) } else { String::new() };
    Update::RefreshDom
}

/// Collaboration of the shown deck switched: on when it is off, off when it is on (the command `/collaboration`).
fn toggle_collab(s: &mut AppState) -> Update {
    let index = s.active;
    match s.open.get(index) {
        Some(d) => set_collab(s, index, !d.collab),
        None => Update::DoNothing,
    }
}

/// A fresh deck id (the deck's folder under `show/`): random, so no launch
/// reuses another's - the one id mint of the Azlin apps
/// (`azul_storage::ids::new_uuid`, INFRA6).
#[must_use]
pub fn new_deck_id() -> String {
    azul_storage::ids::new_uuid()
}

/// The value of the settings key `key`; `None` without a kit (the unit tests).
fn setting(s: &AppState, key: &str) -> Option<String> {
    let mut kit_ref = s.kit.clone()?;
    let kit = kit_ref.downcast_ref::<azul_appkit::ui::Kit>()?;
    kit.settings.get(key).map(str::to_string)
}

/// The view open deck `index` is in is the one it opens in the next time: the flow or the slides (`view_choice`).
pub fn remember_view(s: &AppState, info: &mut CallbackInfo, index: usize) {
    let (Some(kit_ref), Some(d)) = (s.kit.as_ref(), s.open.get(index)) else {
        return;
    };
    let view = if index == s.active { s.view } else { d.view };
    if let Some(value) = view_choice::keep(setting(s, view_choice::SETTING).as_deref(), &d.editor.deck.id, view) {
        azul_appkit::ui::set_value(kit_ref, info, view_choice::SETTING, &value);
    }
}

/// [`open_deck_from`] for a deck that is no PowerPoint file.
pub fn open_deck(s: &mut AppState, deck: Deck, media: HashMap<String, ImageRef>, written: bool) -> bool {
    open_deck_from(s, deck, media, written, Origin::Own)
}

/// Opens `deck` for editing right after the shown one, on its first slide (or `--slide`); it takes
/// the screen, in the view the person chose for it last or the one its `origin` asks for. `written` says its file exists already (it was
/// read from it). A deck with this id that is open already is shown instead. `false` when [`limits::MAX_OPEN_DECKS`] are open:
/// nothing opens and the status bar says so.
pub fn open_deck_from(s: &mut AppState, deck: Deck, media: HashMap<String, ImageRef>, written: bool, origin: Origin) -> bool {
    let id = deck.id.clone();
    if let Some(at) = s.index_of(&id) {
        s.show_deck(at);
        s.screen = Screen::Editor;
        return true;
    }
    // the untouched blank deck of a new window makes room for the deck that replaces it
    if s.open.len() == 1 && s.deck().is_some_and(OpenDeck::is_pristine) {
        s.open.clear();
        s.active = 0;
        s.view = View::Flow;
        s.zoom = None;
    }
    if !s.can_open_more() {
        s.message = t_args("kit-doc-too-many", &[("count", Arg::from(limits::MAX_OPEN_DECKS))]);
        return false;
    }
    // a deck that was imported is in the data folder as it is here (one that was read there was seen by the thread that read it)
    if written {
        s.seen.made(&crate::storage::deck_key(&id), deck.to_json().as_bytes());
    }
    let mut open = OpenDeck::new(deck, media, written);
    open.view = match s.args.screen {
        // the view the command line asks for is the one of every deck this window opens
        StartScreen::Flow => View::Flow,
        StartScreen::Slides => View::Slides,
        _ => view_choice::start_view(origin, view_choice::chosen(setting(s, view_choice::SETTING).as_deref(), &id), s.phone),
    };
    if let Some(n) = s.args.slide.take() {
        open.editor.go_to(n.saturating_sub(1));
    }
    let at = docs::insert_at(s.open.len(), s.active);
    if s.open.is_empty() {
        // no deck is left behind: the window has nothing to keep for one, and would write its own view over the new deck's
        s.view = open.view;
        s.zoom = open.zoom;
    }
    s.open.insert(at, open);
    s.show_deck(at);
    s.screen = Screen::Editor;
    s.sheet_deck = None;
    println!("AZSHOW_DECK {id}");
    true
}

/// Folds what was typed and not reported yet into the text being edited
/// (the shared editor's state, then the body), or into the document of the flow. Whether anything changed.
pub fn sync_editing(s: &mut AppState, info: &mut CallbackInfo) -> bool {
    if flow_ui::sync(s, info) {
        return true;
    }
    let Some(ed) = s.editor_mut() else {
        return false;
    };
    let Some(id) = ed.editing else {
        return false;
    };
    let stored = ed.text.take();
    let Some(body) = ed.edited_body_mut() else {
        return false;
    };
    let mut state = text::state_for(body, id, stored.as_ref());
    let typed = state.sync(*info);
    if typed {
        return ed.type_text(state);
    }
    ed.text = Some(state);
    false
}

/// Hands `job` to a storage thread (on the app's one drive).
pub fn spawn(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, job: Job) {
    s.busy += 1;
    crate::spawn_storage(info, app, std::sync::Arc::clone(&s.drive), std::sync::Arc::clone(&s.seen), job);
}

/// Writes open deck `index` as it is on screen, on the storage thread. The deck counts as clean
/// from here: what is edited while the write is on its way marks it changed again, and the answer
/// (`on_storage_done`) says whether the write worked.
pub fn save_at(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) {
    // the first slides of a file that is still opening are a part of the file: they are not written (`crate::opening`)
    let Some(d) = s.open.get_mut(index).filter(|d| !d.is_loading()) else {
        return;
    };
    if d.saving {
        // two writes of one deck have no order: this one waits for the other (`write_again`)
        d.save_again = true;
        d.editor.dirty = true;
        return;
    }
    let deck = d.editor.deck.clone();
    d.editor.dirty = false;
    d.saving = true;
    d.save_failed = false;
    d.autosaved = false;
    let own_title = azul_appkit::own_version::title_now(&deck.title);
    spawn(info, app, s, Job::Save { deck: Box::new(deck), own_title });
}

/// The write of deck `id` landed: a Save that was asked for meanwhile is done now.
pub fn write_again(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str) {
    if let Some(index) = s.index_of(id).filter(|&index| core::mem::take(&mut s.open[index].save_again)) {
        save_at(s, info, app, index);
    }
}

/// Writes every open deck that has changes and is not being written already (what was typed and
/// not reported yet is folded into the shown deck first).
pub fn save_all(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    sync_editing(s, info);
    let due: Vec<usize> = (0..s.open.len())
        .filter(|&i| s.open[i].editor.dirty && !s.open[i].saving)
        .collect();
    for index in due {
        save_at(s, info, app, index);
    }
}

/// The seconds between two writes that come by themselves.
pub const AUTOSAVE_SECS: u32 = 15;

/// Called once a second: every [`AUTOSAVE_SECS`] the decks with changes are written without being asked, so that a crash or an empty
/// battery costs seconds of work and not all of it. The text being edited is written as far as it is typed.
pub fn autosave(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    s.autosave_secs = s.autosave_secs.saturating_add(1);
    if s.autosave_secs < AUTOSAVE_SECS {
        return;
    }
    s.autosave_secs = 0;
    let before: Vec<bool> = s.open.iter().map(|d| d.saving).collect();
    save_all(s, info, app);
    for (d, was_saving) in s.open.iter_mut().zip(before) {
        d.autosaved = d.saving && (!was_saving || d.autosaved);
    }
}

/// The write of deck `id` was answered: a deck that waited for it to close goes, or is written once more when it was edited meanwhile.
pub fn finish_closing(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str) {
    let Some(index) = s.index_of(id) else {
        return;
    };
    if s.may_go(index) {
        take_away(s, index);
    } else if s.open[index].closing && s.open[index].editor.dirty && !s.open[index].saving {
        save_at(s, info, app, index);
    }
}

/// Takes open deck `index` out of the window; the last one leaves File > New.
fn take_away(s: &mut AppState, index: usize) {
    let _ = s.remove_deck(index);
    if s.open.is_empty() {
        s.screen = Screen::Backstage;
        s.page = BackstagePage::New;
    } else if s.screen != Screen::Show {
        s.screen = Screen::Editor;
    }
}

/// The shown deck is written when it has changes: switching decks, opening or making another
/// never loses an edit.
fn save_if_dirty(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    sync_editing(s, info);
    let index = s.active;
    if s.deck().is_some_and(|d| d.editor.dirty && !d.saving) {
        save_at(s, info, app, index);
    }
}

/// The close question's "Save" went on: every deck with changes is written, and the window closes
/// once no write is on its way and nothing is left to write (a deck edited while its write was on
/// the way is written again first).
pub fn finish_close(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if !s.close_after_save {
        return;
    }
    save_all(s, info, app);
    if !s.is_saving() {
        s.close_after_save = false;
        info.close_window();
    }
}

/// Shows open deck `index`; the deck it takes the screen from is written when it has changes.
fn switch_to(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) -> Update {
    if index >= s.open.len() {
        return Update::DoNothing;
    }
    s.sheet_deck = None;
    s.screen = Screen::Editor;
    if index == s.active {
        return Update::RefreshDom;
    }
    sync_editing(s, info);
    if let Some(ed) = s.editor_mut() {
        ed.stop_editing();
    }
    save_if_dirty(s, info, app);
    s.show_deck(index);
    if let Some(ed) = s.editor() {
        println!("AZSHOW_SWITCHED {}", ed.deck.id);
    }
    Update::RefreshDom
}

/// Closes open deck `index`. One with changes is written first and goes when the write has landed ([`finish_closing`]); the deck that
/// takes the screen is the neighbour that slid into its place. Closing the last deck leaves File > New.
fn close_at(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) -> Update {
    if index >= s.open.len() {
        return Update::DoNothing;
    }
    // the first slides of a file that is still opening: closing the deck cancels the opening
    if s.open[index].is_loading() {
        let id = s.open[index].editor.deck.id.clone();
        if crate::opening::cancel_deck(s, &id) {
            return Update::RefreshDom;
        }
    }
    if index == s.active {
        sync_editing(s, info);
    }
    if s.open.get(index).is_some_and(|d| d.editor.dirty && !d.saving) {
        save_at(s, info, app, index);
    }
    if s.open[index].saving {
        s.open[index].closing = true;
        s.screen = Screen::Editor;
        return Update::RefreshDom;
    }
    take_away(s, index);
    Update::RefreshDom
}

/// The ONE function of AzShow for a file that comes in from outside the data tree (the dialog's
/// pick, a path on the command line, the file the system hands to the app once that API is on
/// master): a file above the cap is refused with a sentence, else it is read on the storage
/// thread through a drive at its folder (no manifest there); the answer (`Outcome::Imported`)
/// makes it a deck of its own in the data tree.
pub fn open_external(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, path: &Path) {
    if let Some(sentence) = azul_appkit::share::open_refusal_at(path, docs::MAX_OPEN_BYTES) {
        s.message = sentence;
        return;
    }
    if !s.can_open_more() {
        s.message = t_args("kit-doc-too-many", &[("count", Arg::from(limits::MAX_OPEN_DECKS))]);
        return;
    }
    // a PowerPoint file opens in two jobs, its first slides at once and the whole file behind them (`crate::opening`)
    if crate::storage::is_pptx(path) {
        crate::opening::begin(s, info, app, path);
        return;
    }
    // the notice names the file, not the folder it lies in
    s.message = t_args("azshow-importing", &[("name", Arg::from(file_name_of(path)))]);
    let (path, id) = (path.to_path_buf(), new_deck_id());
    let job = if crate::storage::is_markdown(&path) {
        let options = ImportOptions {
            id,
            theme: themes::theme(s.new_theme, s.new_variant, s.new_fonts),
            default_title: crate::storage::title_of_path(&path),
        };
        Job::ImportMarkdown { path, options }
    } else {
        Job::ImportDeck { path, id }
    };
    spawn(info, app, s, job);
}

/// The ONE function of AzShow for a file that goes out: what the person is told once the export
/// is written into the data tree's exports folder (`key`, `show/exports/<name>`); the platform's
/// share sheet takes the place of the sentence in `azul_appkit::share::share_out`.
#[must_use]
pub fn share_out(s: &AppState, info: &mut CallbackInfo, key: &str) -> String {
    let path = s.drive.local_path(key).map_or_else(|| key.to_string(), |p| p.display().to_string());
    azul_appkit::share::share_out(info, &path, key)
}

/// The file name of an export of `title` with `ext`: the title with what a
/// file system refuses replaced (azlin-storage's one sanitizer).
fn export_name(title: &str, ext: &str) -> String {
    azul_storage::key::safe_file_name(&format!("{}.{ext}", title.replace('/', "-")))
        .unwrap_or_else(|| format!("presentation.{ext}"))
}

/// The DOM node with the id attribute `id` in the window's DOM.
fn node_by_id(info: &CallbackInfo, id: &str) -> Option<DomNodeId> {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, id);
    (node.into_raw() != 0).then_some(DomNodeId { dom, node })
}

/// A tool of the text that is edited in its box: the shared editor's, over its selection or at its caret. `None`: the tool is not the
/// text's: no box is edited, the tool is the whole box's (its size, its alignment, its bullets), or the newest step is the deck's.
fn press_in_box(ed: &mut Editor, info: &mut CallbackInfo, tool: TextTool) -> Option<Update> {
    let of_the_text = match tool {
        TextTool::Bold | TextTool::Italic | TextTool::Underline | TextTool::Strike => true,
        TextTool::Cut | TextTool::Copy | TextTool::Paste => true,
        TextTool::Undo => ed.newest_text().is_some_and(RichTextEditorState::can_undo),
        TextTool::Redo => ed.newest_text().is_some_and(RichTextEditorState::can_redo),
        _ => false,
    };
    let id = ed.editing.filter(|_| of_the_text)?;
    let stored = ed.text.take();
    let mut state = text::state_for(ed.edited_body_mut()?, id, stored.as_ref());
    let _ = flow::press(&mut state, info, tool);
    ed.type_text(state);
    Some(Update::RefreshDom)
}

/// A tool of the text on the chosen boxes as a whole, and on the deck.
fn press_on_boxes(ed: &mut Editor, tool: TextTool) -> Update {
    match tool {
        TextTool::Undo | TextTool::Redo => {
            ed.stop_editing();
            let _ = if tool == TextTool::Undo { ed.undo() } else { ed.redo() };
        }
        TextTool::SizeUp => ed.grow_text(GROW_STEP),
        TextTool::SizeDown => ed.grow_text(-GROW_STEP),
        // a cell of a table is edited: it has no formats, and its clipboard keys are the engine's
        TextTool::Cut | TextTool::Copy | TextTool::Paste | TextTool::Bold | TextTool::Italic | TextTool::Underline | TextTool::Strike
            if ed.editing.is_some() =>
        {
            return Update::DoNothing;
        }
        TextTool::Cut => ed.cut(),
        TextTool::Copy => ed.copy(),
        TextTool::Paste => ed.paste(),
        TextTool::Bold => ed.with_bodies(|b| text::toggle_all(b, RichFormat::Bold)),
        TextTool::Italic => ed.with_bodies(|b| text::toggle_all(b, RichFormat::Italic)),
        TextTool::Underline => ed.with_bodies(|b| text::toggle_all(b, RichFormat::Underline)),
        TextTool::Strike => ed.with_bodies(|b| text::toggle_all(b, RichFormat::Strike)),
        TextTool::Bullets => ed.toggle_bullets(),
        TextTool::Outdent => ed.indent(-1),
        TextTool::Indent => ed.indent(1),
        TextTool::AlignLeft => ed.set_align(Align::Left),
        TextTool::AlignCenter => ed.set_align(Align::Center),
        TextTool::AlignRight => ed.set_align(Align::Right),
        TextTool::AlignJustify => ed.set_align(Align::Justify),
        _ => return Update::DoNothing,
    }
    Update::RefreshDom
}

/// Starts the show from the first slide or the current one: the window goes
/// full screen and stays awake, the presenter view opens in a second window.
pub fn start_show(s: &mut AppState, info: &mut CallbackInfo, app: &RefAny, from_current: bool) -> Update {
    if s.show.is_some() {
        return Update::DoNothing;
    }
    sync_editing(s, info);
    let Some(ed) = s.editor_mut() else {
        return Update::DoNothing;
    };
    ed.stop_editing();
    let from = if from_current { ed.current } else { 0 };
    let state = ShowState::start(&ed.deck, from);
    s.preview = None;
    // On a screen of its own, or the one picked under Slide Show > Monitors.
    let monitors: Vec<u32> = crate::app::PresenterMonitor::choices(&info.get_monitors())
        .into_iter()
        .map(|(index, _)| index)
        .collect();
    let show_monitor = info
        .get_current_monitor()
        .into_option()
        .map(|m| m.monitor_id.index as u32);
    let presenter_on = s.presenter_monitor.resolve(&monitors, show_monitor);
    let presenter = !s.args.no_presenter && crate::app::presenter_has_room(monitors.len(), presenter_on);
    let mut ws = info.get_current_window_state();
    s.show = Some(ShowRuntime {
        state,
        started: std::time::Instant::now(),
        presenter,
        play: None,
        typed: String::new(),
        return_view: s.view,
        return_frame: ws.flags.frame,
    });
    s.screen = Screen::Show;
    ws.flags.frame = WindowFrame::Fullscreen;
    ws.flags.prevent_system_sleep = true;
    info.modify_window_state(ws);
    if presenter {
        let mut options = WindowCreateOptions::create(crate::presenter_layout);
        options.window_state.title = AzString::from(t("azshow-presenter-title"));
        options.window_state.size.dimensions.width = 1100.0;
        options.window_state.size.dimensions.height = 700.0;
        options.window_state.flags.decorations = WindowDecorations::NoTitle;
        options.create_callback = Some(Callback::create(crate::on_presenter_created)).into();
        // The presenter's console belongs to the show: it closes with it.
        options.owned = true;
        if let Some(index) = presenter_on {
            options.window_state.monitor_id = OptionU32::Some(index);
            println!("AZSHOW_PRESENTER_ON {index}");
        }
        info.create_window(options);
    }
    // the show can end in the presenter's window, which cannot reach this one: this window leaves full screen by itself
    let timer = Timer::create(app.clone(), crate::on_show_watch, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(150)));
    info.add_timer(TimerId::unique(), timer);
    println!("AZSHOW_SHOW {} {}", state.slide + 1, state.step);
    Update::RefreshDomAllWindows
}

/// Ends the show: the window comes back from full screen on the slide the
/// show was on. The callback can be one of the presenter's window: the window of the show is watched (`crate::on_show_watch`).
pub fn end_show(s: &mut AppState, info: &mut CallbackInfo) -> Update {
    let Some(rt) = s.show.take() else {
        return Update::DoNothing;
    };
    if let Some(ed) = s.editor_mut() {
        ed.go_to(rt.state.slide);
    }
    s.screen = Screen::Editor;
    s.view = rt.return_view;
    s.return_frame = rt.return_frame;
    leave_full_screen(s.return_frame, info);
    println!("AZSHOW_SHOW_CLOSED");
    Update::RefreshDomAllWindows
}

/// Takes the window of this callback out of full screen, back to `frame`, and lets the system sleep again. A window that is not in full
/// screen (the presenter's) stays as it is.
pub fn leave_full_screen(frame: WindowFrame, info: &mut CallbackInfo) {
    let mut ws = info.get_current_window_state();
    if ws.flags.frame != WindowFrame::Fullscreen {
        return;
    }
    ws.flags.frame = frame;
    ws.flags.prevent_system_sleep = false;
    info.modify_window_state(ws);
}

/// Arms the timer that plays `play` frame by frame (`on_play_tick`): every
/// play has its own (a timer finding another play in its place stops), so a
/// timer that died with its window - the presenter's, closed mid-play - can
/// never keep the next play from running.
#[must_use]
pub fn armed(app: &RefAny, info: &mut CallbackInfo, mut play: Play) -> Play {
    let id = TimerId::unique();
    play.timer = id.id;
    let tick = RefAny::new(PlayTick {
        app: app.clone(),
        timer: id.id,
    });
    let timer = Timer::create(tick, crate::on_play_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(16)));
    info.add_timer(id, timer);
    play
}

/// Plays `play` in the show.
fn play(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo, play: Play) {
    if let Some(rt) = s.show.as_mut() {
        rt.play = Some(armed(app, info, play));
    }
}

/// TRANSITIONS > Preview (and a pick in its gallery): the current slide's
/// transition on the canvas, from the slide before it (from black on the
/// first). Nothing without a transition.
pub fn preview_transition(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) {
    let Some(ed) = s.editor() else {
        return;
    };
    let t = ed.slide().transition;
    if t.kind == crate::model::TransitionKind::None || s.show.is_some() {
        return;
    }
    let from = match ed.current.checked_sub(1) {
        Some(i) => TransitionFrom::Slide(i),
        None => TransitionFrom::Black,
    };
    let preview = Play::new(ed.current, Vec::new(), Some(from), t.duration_ms);
    s.preview = Some(armed(app, info, preview));
    println!("AZSHOW_PREVIEW transition {}", t.kind.label());
}

/// ANIMATIONS > Preview (and a pick in its gallery): the build of the first
/// selected object that has one - else the slide's first build - on the
/// canvas, with every object of the same click.
pub fn preview_build(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) {
    let Some(ed) = s.editor() else {
        return;
    };
    if s.show.is_some() {
        return;
    }
    let slide = ed.slide();
    let steps = slide.build_steps();
    let step = ed
        .selection
        .keys
        .as_ref()
        .iter()
        .find_map(|id| slide.build_step_of(*id))
        .unwrap_or(0);
    let Some(ids) = steps.get(step).cloned() else {
        return;
    };
    let duration_ms = ids
        .iter()
        .filter_map(|id| slide.element(*id).and_then(|e| e.animation))
        .map(|a| a.duration_ms)
        .max()
        .unwrap_or(500);
    let preview = Play::new(ed.current, ids, None, duration_ms);
    s.preview = Some(armed(app, info, preview));
    println!("AZSHOW_PREVIEW build {}", step + 1);
}

/// A show key: forward, back, a blank screen, a jump.
pub fn show_move(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo, cmd: &Command) -> Update {
    let Some(deck) = s.editor().map(|e| e.deck.clone()) else {
        return Update::DoNothing;
    };
    let Some(rt) = s.show.as_mut() else {
        return Update::DoNothing;
    };
    if rt.state.ended && matches!(cmd, Command::ShowNext) {
        return end_show(s, info);
    }
    let before = rt.state;
    let moved = match cmd {
        Command::ShowNext => rt.state.next(&deck),
        Command::ShowPrev => rt.state.prev(&deck),
        Command::ShowBlank(b) => {
            rt.state.toggle_blank(*b);
            ShowMove::Stay
        }
        Command::ShowGoto(i) => {
            rt.state.goto(&deck, *i);
            ShowMove::Slide
        }
        _ => ShowMove::Stay,
    };
    let state = rt.state;
    let forward = matches!(cmd, Command::ShowNext);
    match moved {
        ShowMove::Step if forward => {
            let slide = &deck.slides[state.slide];
            let ids = slide.build_steps().get(state.step - 1).cloned().unwrap_or_default();
            let duration_ms = ids
                .iter()
                .filter_map(|id| slide.element(*id).and_then(|e| e.animation))
                .map(|a| a.duration_ms)
                .max()
                .unwrap_or(500);
            play(s, app, info, Play::new(state.slide, ids, None, duration_ms));
        }
        ShowMove::Slide if forward => {
            let t = deck.slides[state.slide].transition;
            if t.kind == crate::model::TransitionKind::None {
                if let Some(rt) = s.show.as_mut() {
                    rt.play = None;
                }
            } else {
                let from = Some(TransitionFrom::Slide(before.slide));
                play(s, app, info, Play::new(state.slide, Vec::new(), from, t.duration_ms));
            }
        }
        _ => {
            if let Some(rt) = s.show.as_mut() {
                rt.play = None;
            }
        }
    }
    if moved == ShowMove::End {
        println!("AZSHOW_SHOW_ENDED");
    } else {
        println!("AZSHOW_SHOW {} {}", state.slide + 1, state.step);
    }
    Update::RefreshDomAllWindows
}

/// Gives the person the file `name` that was just made. On a phone it is written into `show/exports/` of the data tree and offered to the
/// share sheet; on a desktop the person chooses where it goes.
fn hand_out(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo, name: String, mime: &str, bytes: Vec<u8>) {
    if azul_appkit::form::touch_platform() {
        s.message = t_args("azshow-exporting", &[("name", Arg::from(&name))]);
        spawn(info, app, s, Job::Export { name, bytes });
    } else {
        azul_appkit::share::save_copy(&name, mime, bytes, app.clone(), on_copy_saved);
    }
}

/// File > Export: every shown slide as a page of a PDF (960 x 540 px pages
/// for 16:9), through azul's PDF path.
pub fn export_pdf(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) -> Update {
    sync_editing(s, info);
    let (body, w, h, title) = {
        let Some(d) = s.deck() else {
            return Update::DoNothing;
        };
        let deck = &d.editor.deck;
        let scale = 0.5;
        let (w, h) = (deck.size.width() * scale, deck.size.height() * scale);
        let mut body = Dom::create_body().with_css("margin: 0px; padding: 0px;");
        for slide in deck.slides.iter().filter(|sl| !sl.hidden) {
            let opts = RenderOptions::still(scale, &d.media);
            body.add_child(
                Dom::create_div()
                    .with_css(format!("width: {w:.0}px; height: {h:.0}px; overflow: hidden;"))
                    .with_child(render::slide_dom(deck, slide, &opts)),
            );
        }
        (body, w, h, without_mark(&deck.title).to_string())
    };
    let bytes = Pdf::create().from_dom_in_callback(*info, body, w, h).as_ref().to_vec();
    if bytes.is_empty() {
        s.message = t("azshow-pdf-empty");
        return Update::RefreshDom;
    }
    hand_out(s, app, info, export_name(&title, "pdf"), "application/pdf", bytes);
    Update::RefreshDom
}

/// File > Export: the current slide as a PNG (a screenshot of the canvas). The File pages stand where the slide is: they go first, and the
/// picture is taken when the slide is in the window again.
pub fn export_image(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) -> Update {
    if s.view == View::Slides && s.screen == Screen::Backstage {
        s.screen = Screen::Editor;
        let every = Duration::System(SystemTimeDiff::from_millis(30));
        let timer = Timer::create(app.clone(), picture_tick, info.get_system_time_fn()).with_delay(every.clone()).with_interval(every);
        s.picture_waits = Some((s.layouts, 30));
        info.add_timer(TimerId::unique(), timer);
        return Update::RefreshDom;
    }
    let Some(node) = node_by_id(info, crate::ids::SLIDE.as_str()) else {
        s.message = t("azshow-picture-needs-slides");
        return Update::RefreshDom;
    };
    let (current, title) = s
        .editor()
        .map_or((0, String::new()), |e| (e.current, without_mark(&e.deck.title).to_string()));
    match info.take_screenshot_of_node(node).into_result() {
        Ok(png) => {
            let name = export_name(&format!("{title} - slide {}", current + 1), "png");
            hand_out(s, app, info, name, "image/png", png.as_ref().to_vec());
        }
        Err(e) => s.message = t_args("azshow-picture-failed", &[("why", Arg::from(e.as_str()))]),
    }
    Update::RefreshDom
}

extern "C" fn picture_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let s = &mut *guard;
    match s.picture_waits.take() {
        Some((asked, tries)) if asked == s.layouts && tries > 0 => {
            s.picture_waits = Some((asked, tries - 1));
            return TimerCallbackReturn::continue_unchanged();
        }
        Some(_) => {}
        None => return TimerCallbackReturn::terminate_unchanged(),
    }
    let _ = export_image(s, &app, &mut info.callback_info);
    TimerCallbackReturn { should_update: Update::RefreshDom, should_terminate: TerminateTimer::Terminate }
}

/// Asks for a picture file: one of its own on the slide, or the one that takes the place of the object `instead_of`.
fn ask_for_picture(s: &mut AppState, app: &RefAny, instead_of: Option<u64>) -> Update {
    s.replace_object = instead_of;
    let _request = FileDialog::open_file(
        AzString::from(t("azshow-insert-picture")),
        OptionString::None,
        picture_filter(),
        app.clone(),
        on_picture_picked,
    );
    Update::DoNothing
}

/// Insert > Pictures: the picked file goes into the deck's media folder.
extern "C" fn on_picture_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let path = FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option());
    let Some(path) = path else {
        // no file was picked: the next picture is one of its own
        if let Some(mut s) = data.downcast_mut::<AppState>() {
            s.replace_object = None;
        }
        return Update::DoNothing;
    };
    let path = std::path::PathBuf::from(path.as_string().as_str());
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(deck) = s.editor().map(|e| e.deck.id.clone()) else {
        return Update::DoNothing;
    };
    spawn(&mut info, &handle, &mut s, Job::ImportFile { deck, path });
    Update::DoNothing
}

fn picture_filter() -> OptionFileTypeList {
    use azul::file::FileTypeList;
    OptionFileTypeList::Some(FileTypeList {
        document_types: vec![
            AzString::from("*.png"),
            AzString::from("*.jpg"),
            AzString::from("*.jpeg"),
            AzString::from("*.gif"),
            AzString::from("*.bmp"),
            AzString::from("*.svg"),
        ]
        .into(),
        document_descriptor: AzString::from(t("azshow-pictures")),
    })
}

/// The dialog's filter for a file of AzShow: `.show`.
fn show_filter() -> OptionFileTypeList {
    use azul::file::FileTypeList;
    OptionFileTypeList::Some(FileTypeList {
        document_types: [
            "*.show", "*.pptx", "*.pptm", "*.ppsx", "*.ppsm", "*.potx", "*.potm", "*.ppt", "*.pps", "*.pot", "*.odp", "*.otp", "*.md",
            "*.markdown",
        ]
        .iter()
        .map(|t| AzString::from(*t))
        .collect::<Vec<_>>()
        .into(),
        document_descriptor: AzString::from(t("azshow-show-files")),
    })
}

/// The dialog's filter for a template file.
fn template_filter() -> OptionFileTypeList {
    use azul::file::FileTypeList;
    OptionFileTypeList::Some(FileTypeList {
        document_types: vec![AzString::from(format!("*.{}", crate::template::TEMPLATE_EXTENSION))].into(),
        document_descriptor: AzString::from(t("azshow-templates")),
    })
}

/// File > Template > Add a template: the picked file goes into the templates of the data folder.
extern "C" fn on_template_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(path) = FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option()) else {
        return Update::DoNothing;
    };
    let path = std::path::PathBuf::from(path.as_string().as_str());
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    spawn(&mut info, &handle, &mut s, Job::ImportTemplate { path });
    Update::DoNothing
}

/// The shown deck takes a template: one the app brings at once, a saved one when the storage thread has read it and copied its
/// pictures into the deck's folder (`Outcome::TemplateReady`).
fn take_template(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo, pick: Pick) -> Update {
    let Some(ed) = s.editor_mut() else {
        return Update::DoNothing;
    };
    match pick {
        Pick::Built(id) => {
            if let Some(template) = template_store::built_in(ed.deck.size, &id) {
                ed.take_template(&template);
                s.message = t_args("azshow-template-taken", &[("name", Arg::from(template.name))]);
            }
        }
        Pick::Saved(id) => {
            let deck = ed.deck.id.clone();
            spawn(info, app, s, Job::ReadyTemplate { deck, id });
        }
    }
    Update::RefreshDom
}

/// File > Export: the shown deck as Markdown, a folder with `deck.md` and the pictures it names, in `show/exports/`.
pub fn export_markdown(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) -> Update {
    sync_editing(s, info);
    let Some(ed) = s.editor() else {
        return Update::DoNothing;
    };
    let deck = Box::new(ed.deck.clone());
    let options = ExportOptions { lang: None, template: ed.deck.template.as_ref().map(|t| t.name.clone()) };
    s.message = t_args("azshow-exporting", &[("name", Arg::from(&deck.title))]);
    spawn(info, app, s, Job::ExportMarkdown { deck, options });
    Update::RefreshDom
}

/// File > Open > Open a file: the picked `.show` file becomes a deck of its own (`open_external`).
extern "C" fn on_deck_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing;
    };
    let path = std::path::PathBuf::from(path.as_string().as_str());
    let handle = data.clone();
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    open_external(&mut s, &mut info, &handle, &path);
    Update::RefreshDom
}

/// File > Export: a copy of the shown deck as `<title>.show`, the file another AzShow opens: the deck's JSON and the pictures it uses
/// (read from the deck's folder: on a phone by the storage thread, on a desktop here, so that the dialog gets the whole file).
pub fn export_deck(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) -> Update {
    sync_editing(s, info);
    let Some(ed) = s.editor() else {
        return Update::DoNothing;
    };
    let mut deck = Box::new(ed.deck.clone());
    deck.title = without_mark(&deck.title).to_string();
    let name = export_name(&deck.title, "show");
    if !azul_appkit::form::touch_platform() {
        match crate::storage::show_copy(&*s.drive, &deck) {
            Ok(bytes) => hand_out(s, app, info, name, "application/octet-stream", bytes),
            Err(why) => s.message = t_args("azshow-not-exported", &[("why", Arg::from(why))]),
        }
        return Update::RefreshDom;
    }
    s.message = t_args("azshow-exporting", &[("name", Arg::from(&name))]);
    spawn(info, app, s, Job::ExportDeck { name, deck });
    Update::RefreshDom
}

/// File > Export: the shown deck as `<title>.pptx`, a file PowerPoint opens: the shapes, their text and places, the notes, the pictures.
/// On a phone the storage thread writes it into `show/exports/` for the share sheet; on a desktop the person chooses where it goes.
pub fn export_pptx(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) -> Update {
    if !azul_appkit::form::touch_platform() {
        return save_copy_pptx(s, app, info);
    }
    sync_editing(s, info);
    let Some(ed) = s.editor() else {
        return Update::DoNothing;
    };
    let name = export_name(without_mark(&ed.deck.title), "pptx");
    let deck = Box::new(ed.deck.clone());
    s.message = t_args("azshow-exporting", &[("name", Arg::from(&name))]);
    spawn(info, app, s, Job::ExportPptx { name, deck });
    Update::RefreshDom
}

/// The MIME type of a PowerPoint file.
const PPTX_MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

/// The person answered the "Save a copy" dialog (a cancel says nothing).
extern "C" fn on_copy_saved(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(answer) = azul_appkit::share::copy_answer(result) else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    s.message = azul_appkit::share::copy_sentence(&answer);
    Update::RefreshDom
}

/// File > Export > "Save as PowerPoint...": the deck as a file where the person chooses. The pictures are read from the deck's
/// folder here (a few megabytes at most: `limits::MAX_FILE_PICTURE_BYTES`), so the dialog gets the whole file at once.
pub fn save_copy_pptx(s: &mut AppState, app: &RefAny, info: &mut CallbackInfo) -> Update {
    sync_editing(s, info);
    let Some(ed) = s.editor() else {
        return Update::DoNothing;
    };
    let name = export_name(without_mark(&ed.deck.title), "pptx");
    let deck = ed.deck.clone();
    // the person is told before the dialog: a deck that changed is written again, and what the app does not show is not in the new file
    if crate::storage::rewritten_from_deck(&*s.drive, &deck) == Some(true) {
        s.message = t("azshow-pptx-rewritten");
    }
    match crate::storage::pptx_file(&*s.drive, &deck) {
        Ok(bytes) => azul_appkit::share::save_copy(&name, PPTX_MIME, bytes, app.clone(), on_copy_saved),
        Err(why) => s.message = t_args("azshow-pptx-failed", &[("why", Arg::from(why))]),
    }
    Update::RefreshDom
}

/// The kit's settings are a page of File: a row of another page leaves them (what was changed stays).
fn leave_settings(s: &AppState) {
    if let Some(kit_ref) = &s.kit {
        azul_appkit::ui::close_settings(kit_ref);
    }
}

/// Runs `cmd` with the state at hand.
pub fn apply(app: &RefAny, s: &mut AppState, cmd: Command, info: &mut CallbackInfo) -> Update {
    use Command as C;

    // Commands that need no deck.
    match &cmd {
        // File > Options: azlin-appkit's settings page (Outlook's Options dialog) is a page of File,
        // inside the frame; its OK / Cancel return to where the user was.
        C::OpenBackstage(BackstagePage::Options) if s.kit.is_some() => {
            sync_editing(s, info);
            if let Some(ed) = s.editor_mut() {
                ed.stop_editing();
            }
            if let Some(kit_ref) = &s.kit {
                azul_appkit::ui::open_settings(kit_ref, None);
            }
            return Update::RefreshDom;
        }
        C::OpenBackstage(page) => {
            sync_editing(s, info);
            if let Some(ed) = s.editor_mut() {
                ed.stop_editing();
            }
            leave_settings(s);
            s.screen = Screen::Backstage;
            s.page = *page;
            s.sheet_deck = None;
            if *page == BackstagePage::Open {
                spawn(info, app, s, Job::List);
            }
            if *page == BackstagePage::Template {
                spawn(info, app, s, Job::ListTemplates);
            }
            if *page == BackstagePage::Save {
                return apply(app, s, C::Save, info);
            }
            return Update::RefreshDom;
        }
        C::CloseBackstage => {
            leave_settings(s);
            if s.editor().is_some() {
                s.screen = Screen::Editor;
            }
            return Update::RefreshDom;
        }
        C::NewTheme(i) => {
            s.new_theme = *i;
            return Update::RefreshDom;
        }
        C::NewVariant(i) => {
            s.new_variant = *i;
            return Update::RefreshDom;
        }
        C::NewFonts(i) => {
            s.new_fonts = *i;
            return Update::RefreshDom;
        }
        C::NewSize(size) => {
            s.new_size = *size;
            return Update::RefreshDom;
        }
        C::NewDeck => {
            save_if_dirty(s, info, app);
            let theme = themes::theme(s.new_theme, s.new_variant, s.new_fonts);
            let deck = Deck::new(&new_deck_id(), &t("azshow-presentation"), theme, s.new_size);
            if open_deck(s, deck, HashMap::new(), false) {
                s.message = t("azshow-new-presentation-made");
            }
            return Update::RefreshDom;
        }
        C::OpenSample => {
            save_if_dirty(s, info, app);
            let deck = showcase_deck_in(&new_deck_id(), &azul_appkit::l10n::locale());
            if open_deck(s, deck, HashMap::new(), false) {
                s.message = t("azshow-sample-opened");
            }
            return Update::RefreshDom;
        }
        C::OpenDeck(id) => {
            // open already: it takes the screen
            if let Some(at) = s.index_of(id) {
                return switch_to(s, info, app, at);
            }
            if !s.can_open_more() {
                s.message = t_args("kit-doc-too-many", &[("count", Arg::from(limits::MAX_OPEN_DECKS))]);
                return Update::RefreshDom;
            }
            save_if_dirty(s, info, app);
            s.message = t_args("azshow-opening", &[("id", Arg::from(id.as_str()))]);
            spawn(info, app, s, Job::Load { id: id.clone() });
            return Update::RefreshDom;
        }
        C::ImportDeck => {
            let _request = FileDialog::open_file(
                AzString::from(t("azshow-open-file")),
                OptionString::None,
                show_filter(),
                app.clone(),
                on_deck_picked,
            );
            return Update::DoNothing;
        }
        C::ImportTemplate => {
            let _request = FileDialog::open_file(
                AzString::from(t("azshow-template-add")),
                OptionString::None,
                template_filter(),
                app.clone(),
                on_template_picked,
            );
            return Update::DoNothing;
        }
        C::ExportTemplate(id) => {
            spawn(info, app, s, Job::ExportTemplate { id: id.clone() });
            return Update::DoNothing;
        }
        C::SwitchDeck(index) => return switch_to(s, info, app, *index),
        C::CloseDeckAt(index) => return close_at(s, info, app, *index),
        C::Collab(index, on) => return set_collab(s, *index, *on),
        C::ToggleCollab => return toggle_collab(s),
        C::ExportOf(index, kind) => {
            // the deck of the row is shown first: the export lays out the deck on screen
            if matches!(switch_to(s, info, app, *index), Update::DoNothing) {
                return Update::DoNothing;
            }
            if s.is_frozen() {
                s.message = t("azshow-read-only-opening");
                return Update::RefreshDom;
            }
            return match kind {
                Export::Pdf => export_pdf(s, app, info),
                Export::Deck => export_deck(s, app, info),
                Export::Pptx => export_pptx(s, app, info),
                Export::Markdown => export_markdown(s, app, info),
            };
        }
        C::RibbonTab(i) => {
            s.ribbon_tab = *i;
            if *i != 0 {
                flow_ui::focus_text(s, info);
            }
            if *i == 0 {
                // FILE: its pages are the body of the frame (at Info, unless they are shown already)
                sync_editing(s, info);
                if let Some(ed) = s.editor_mut() {
                    ed.stop_editing();
                }
                if s.screen != Screen::Backstage {
                    s.screen = Screen::Backstage;
                    s.page = BackstagePage::Info;
                    s.sheet_deck = None;
                }
            } else {
                // any other pill is the deck again (or the empty window while no deck is open)
                leave_settings(s);
                if s.screen == Screen::Backstage {
                    s.screen = Screen::Editor;
                }
            }
            return Update::RefreshDom;
        }
        C::Overflow(list) => {
            if s.editor().is_none() {
                return Update::DoNothing;
            }
            return crate::ui_insert::open(info, app, s, *list);
        }
        C::PresenterMonitor(choice) => {
            s.presenter_monitor = *choice;
            if let Some(kit_ref) = s.kit.as_ref() {
                azul_appkit::ui::set_value(
                    kit_ref,
                    info,
                    crate::app::PresenterMonitor::SETTING,
                    &choice.to_setting(),
                );
            }
            println!("AZSHOW_PRESENTER_MONITOR {}", choice.to_setting());
            return Update::RefreshDom;
        }
        C::Find(_) if s.is_frozen() => {
            s.message = t("azshow-read-only-opening");
            return Update::RefreshDom;
        }
        C::Find(replace) => {
            // The pane keeps what was searched for; Mod+H adds the replace
            // field to an open Find.
            let f = s.find.get_or_insert_with(crate::find::FindState::default);
            f.show_replace = f.show_replace || *replace;
            f.status.clear();
            return Update::RefreshDom;
        }
        C::ToggleNotes => {
            s.notes_open = !s.notes_open;
            // A phone's pane opens at 40 % of the window height the first time. The default peek shows a line or two of the notes.
            // A size the person dragged the pane to is kept.
            if s.notes_open && s.phone && s.notes_size <= 0.0 {
                s.notes_size = (info.get_current_window_state().size.dimensions.height * 0.4).round();
            }
            return Update::RefreshDom;
        }
        C::ClosePane => {
            s.notes_open = false;
            s.find = None;
            return Update::RefreshDom;
        }
        C::ToggleThumbs => {
            s.thumbs = !s.thumbs;
            return Update::RefreshDom;
        }
        C::SlideCount => {
            s.message = crate::ui_location::where_text(s);
            return Update::RefreshDom;
        }
        C::NextTheme => {
            let Some(ed) = s.editor() else {
                return Update::DoNothing;
            };
            let current = themes::index_of(&ed.deck.theme);
            let next = quick::next_index(current, themes::names().len());
            return apply(app, s, C::Theme(next), info);
        }
        C::ShowNext | C::ShowPrev | C::ShowBlank(_) | C::ShowGoto(_) => {
            return show_move(s, app, info, &cmd);
        }
        C::ShowEnd => return end_show(s, info),
        _ => {}
    }

    if s.editor().is_none() {
        return Update::DoNothing;
    }
    // Typing first, so every command sees the text as it is on screen.
    sync_editing(s, info);
    // the first slides of a file that is still opening are read-only (`crate::opening`)
    if s.is_frozen() && crate::opening::edits_the_deck(&cmd) {
        s.message = t("azshow-read-only-opening");
        return Update::RefreshDom;
    }
    if let Some(update) = flow_ui::command(app, s, &cmd, info) {
        flow_ui::after_command(s, info, app);
        return update;
    }

    match cmd {
        C::Save => {
            let index = s.active;
            s.message = t("azshow-saving");
            save_at(s, info, app, index);
            if s.screen == Screen::Backstage {
                s.screen = Screen::Editor;
            }
            return Update::RefreshDom;
        }
        C::ExportPdf => return export_pdf(s, app, info),
        C::SaveCopyPptx => return save_copy_pptx(s, app, info),
        C::ExportImages => return export_image(s, app, info),
        C::CloseDeck => {
            leave_settings(s);
            let index = s.active;
            return close_at(s, info, app, index);
        }
        C::Rename(typed) => {
            s.renaming = false;
            s.rename_text.clear();
            let title = match limits::clean_title(&typed) {
                limits::Title::Kept(title) => title,
                limits::Title::Cut(title) => {
                    s.message = t_args("azshow-title-cut", &[("count", Arg::from(limits::MAX_TITLE_CHARS))]);
                    title
                }
                limits::Title::Blank => {
                    s.message = t("azshow-title-blank");
                    return Update::RefreshDom;
                }
            };
            if let Some(ed) = s.editor_mut() {
                if ed.rename(&title) {
                    println!("AZSHOW_RENAMED {title}");
                }
            }
            return Update::RefreshDom;
        }
        C::RenameSection(slide_id, typed) => {
            s.renaming_section = None;
            let title = match limits::clean_title(&typed) {
                limits::Title::Kept(title) => title,
                limits::Title::Cut(title) => {
                    s.message = t_args("azshow-title-cut", &[("count", Arg::from(limits::MAX_TITLE_CHARS))]);
                    title
                }
                limits::Title::Blank => {
                    s.message = t("azshow-section-blank");
                    return Update::RefreshDom;
                }
            };
            if let Some(ed) = s.editor_mut() {
                if ed.rename_section_of(slide_id, &title) {
                    let place = ed.deck.slides.iter().position(|sl| sl.id == slide_id).map_or(0, |at| at + 1);
                    println!("AZSHOW_SECTION {place} {title}");
                }
            }
            return Update::RefreshDom;
        }
        C::StartShow { from_current } => return start_show(s, info, app, from_current),
        C::PreviewTransition => {
            preview_transition(s, app, info);
            return Update::RefreshDom;
        }
        C::PreviewBuild => {
            preview_build(s, app, info);
            return Update::RefreshDom;
        }
        C::View(v) => {
            if let Some(ed) = s.editor_mut() {
                ed.stop_editing();
                ed.clear_selection();
            }
            let was = s.view;
            s.view = v;
            s.screen = Screen::Editor;
            remember_view(s, info, s.active);
            if v == View::Flow && was != v {
                flow_ui::show_current(s, info, app);
            }
            println!("AZSHOW_VIEW {}", v.label());
            return Update::RefreshDom;
        }
        C::TakeTemplate(pick) => return take_template(s, app, info, pick),
        C::StopEditing => {
            if let Some(ed) = s.editor_mut() {
                ed.stop_editing();
            }
            return Update::RefreshDom;
        }
        C::GoToSlide(i) => {
            if let Some(ed) = s.editor_mut() {
                ed.go_to(i);
                println!("AZSHOW_SLIDE {}", ed.current + 1);
            }
            s.screen = Screen::Editor;
            if s.view == View::Flow {
                // it was chosen from a page of File, in front of the flow
                flow_ui::show_current(s, info, app);
            } else {
                s.view = View::Slides;
            }
            return Update::RefreshDom;
        }
        C::Zoom(delta) => {
            let now = s.zoom.unwrap_or_else(|| s.fit_percent.get());
            s.zoom = Some((now + delta as f32).clamp(crate::app::ZOOM_MIN, crate::app::ZOOM_MAX));
            return Update::RefreshDom;
        }
        C::ZoomFit => {
            s.zoom = None;
            return Update::RefreshDom;
        }
        C::Picture => return ask_for_picture(s, app, None),
        C::ObjectKind(ObjectKind::Image) => {
            let object = s.editor().and_then(|ed| ed.selected_ids().first().copied());
            return ask_for_picture(s, app, object);
        }
        C::Text(tool) => {
            if matches!(tool, TextTool::Cut | TextTool::Copy) && s.editor().is_some_and(|ed| ed.editing.is_none()) {
                s.object_copied_over = flow_ui::clipboard_text(info);
            }
            let Some(ed) = s.editor_mut() else {
                return Update::DoNothing;
            };
            let update = press_in_box(ed, info, tool).unwrap_or_else(|| press_on_boxes(ed, tool));
            flow_ui::after_command(s, info, app);
            return update;
        }
        _ => {}
    }

    // A pick in the TRANSITIONS / ANIMATIONS galleries plays at once, as
    // PowerPoint previews it.
    let on_canvas = s.view == View::Slides;
    let preview_transition_after = on_canvas && matches!(cmd, C::Transition(_));
    let preview_build_after = on_canvas && matches!(cmd, C::Animation(Some(_)));
    let Some(ed) = s.editor_mut() else {
        return Update::DoNothing;
    };
    let editing = ed.editing.is_some();
    match cmd {
        C::Duplicate if !editing => ed.duplicate(),
        C::Delete if !editing => ed.delete_selection(),
        C::SelectAll if !editing => {
            let all: Vec<usize> = (0..ed.slide().elements.len()).collect();
            ed.select_indices(&all);
        }
        C::Duplicate | C::Delete | C::SelectAll => return Update::DoNothing,
        C::NewSlide(layout) => {
            if !limits::can_add_slides(ed.deck.slides.len(), 1) {
                s.message = t_args("azshow-too-many-slides", &[("count", Arg::from(limits::MAX_SLIDES))]);
                return Update::RefreshDom;
            }
            ed.new_slide(layout);
            println!("AZSHOW_SLIDES {} {}", ed.deck.slides.len(), ed.current + 1);
        }
        C::Layout(layout) => ed.apply_layout(layout),
        C::NextLayout => {
            let at = LayoutKind::ALL.iter().position(|l| *l == ed.slide().layout).unwrap_or(0);
            ed.apply_layout(LayoutKind::ALL[quick::next_index(at, LayoutKind::ALL.len())]);
        }
        C::ResetSlide => ed.reset_slide(),
        C::AddSection => {
            let n = ed.deck.slides.iter().filter(|sl| sl.section.is_some()).count() + 1;
            ed.add_section(&t_args("azshow-section-n", &[("n", Arg::from(n.to_string()))]));
        }
        C::ToggleHidden => ed.toggle_hidden(),
        C::DuplicateSlides => {
            if !limits::can_add_slides(ed.deck.slides.len(), ed.selected_slides().len()) {
                s.message = t_args("azshow-too-many-slides", &[("count", Arg::from(limits::MAX_SLIDES))]);
                return Update::RefreshDom;
            }
            ed.duplicate_slides();
        }
        C::DeleteSlides => ed.delete_slides(),
        C::TextColor(c) => ed.set_text_color(c),
        C::Font(f) => ed.set_font(f),
        C::Shape(kind) => {
            ed.insert_shape(kind);
        }
        C::TextBox => {
            let id = ed.insert_text_box();
            s.focus_text = Some(text::host_id(id));
            crate::focus_text_soon(info, app);
        }
        C::Table => {
            ed.insert_table(3, 3);
        }
        C::Chart(kind) => {
            ed.insert_chart(kind);
        }
        C::Video => {
            ed.insert_video("");
        }
        C::Arrange(how) => ed.arrange(how),
        C::ImageFit(fit) => ed.set_image_fit(fit),
        C::ObjectKind(kind) => {
            let _ = ed.switch_object(kind);
        }
        C::Group => ed.group(),
        C::Ungroup => ed.ungroup(),
        C::Fill(c) => ed.set_fill(c),
        C::Outline(c) => ed.set_outline(c, if c.is_some() { 4.0 } else { 0.0 }),
        C::Theme(i) => {
            let fonts = FontScheme::all()
                .iter()
                .position(|f| *f == ed.deck.theme.fonts)
                .unwrap_or(0);
            ed.set_theme(themes::theme(i, 0, fonts));
        }
        C::Variant(v) => {
            let fonts = FontScheme::all()
                .iter()
                .position(|f| *f == ed.deck.theme.fonts)
                .unwrap_or(0);
            let index = themes::index_of(&ed.deck.theme);
            ed.set_theme(themes::theme(index, v, fonts));
        }
        C::FontScheme(f) => {
            let mut theme = ed.deck.theme.clone();
            if let Some(scheme) = FontScheme::all().get(f) {
                theme.fonts = scheme.clone();
                ed.set_theme(theme);
            }
        }
        C::SlideSize(size) => ed.set_size(size),
        C::Background(bg, all) => ed.set_background(bg, all),
        C::Transition(kind) => ed.set_transition(kind),
        C::TransitionDuration(d) => ed.transition_duration(d),
        C::TransitionToAll => ed.transition_to_all(),
        C::Animation(effect) => ed.set_animation(effect),
        C::MoveAnimation(d) => ed.move_animation(d),
        _ => return Update::DoNothing,
    }
    if preview_transition_after {
        preview_transition(s, app, info);
    } else if preview_build_after {
        preview_build(s, app, info);
    }
    flow_ui::after_command(s, info, app);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
