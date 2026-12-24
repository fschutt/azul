//! AzWriter: a Word-style document editor on the public azul API.
//!
//! The window is azul's `AppFrame` (`WindowDecorations::NoTitle`): a full-height SIDEBAR that lists
//! the open documents (each row carries its save state as a dot on its icon, a shared one the people glyph; UI only) and, collapsed to
//! the 18 px rail, carries the formatting quick access at the bottom where the thumb is; the tab
//! RIBBON whose tabs are the title bar (File shows the location of the document, then Home, Insert,
//! Layout, Review, View); the text, which FLOWS like a mobile Markdown editor (the page layout is a
//! View option) with no Preview and no list beside it; the status bar. File's old pages are the
//! backstage under the app-drawn `Titlebar`. All of it sits inside a `ShellThemeScope`, behind a
//! `CloseGuard` that asks "Save changes?"; it follows the app theme (flat / flora) and the OS mode.
//! The text is azul's shared rich-text editor (`RichTextEditor` +
//! `RichTextDoc`, the one AzNotes and AzMail's compose window use, wrapped by azlin-appkit's flow
//! module): the open documents each have ONE undo history (Ctrl/Cmd+Z included), formats from the
//! engine, one editing host per page of the page layout (`RichTextEditor::page_doms`, the
//! pages from the engine's pagination). Documents are Markdown files in the
//! data tree, `writer/<uuid>.md`, exports in `writer/exports/`, written
//! through azlin-storage from a `Thread` (azlin-appkit's file jobs); args,
//! settings, About and the shortcuts are azlin-appkit's, and so is the update banner
//! ("A new version of AzWriter is available"; AzWorkspace installs it).
//!
//! On stdout, for scripts (`scripts/azwriter_e2e.py`): `AZWRITER_READY`,
//! `AZWRITER_LISTED <n>`, `AZWRITER_OPENED <id>`, `AZWRITER_SAVED <id>`,
//! `AZWRITER_EXPORTED <key>`, `AZWRITER_PAGES <n>`, `AZWRITER_DELETED <id>`.

pub mod app;
mod backstage;
pub mod commands;
pub mod docx;
pub mod exporting;
pub mod ids;
pub mod jobs;
mod jump;
pub mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod model;
pub mod nav;
pub mod office;
pub mod opening;
pub mod pages;
pub mod paginate;
mod place;
mod ribbon;
mod samples_de;
mod spelling;
pub mod storage;
mod together;
mod ui_frame;
mod ui_location;
mod ui_search;
mod ui_sheet;
mod ui_sidebar;
mod ui_styles;
mod ui_typography;
mod ui_words;

use azul::{
    callbacks::{
        CallbackInfo, CloseGuardDirtyCheckCallbackType, LayoutCallbackInfo, RefAny, StandardDialogOnEventCallbackType,
        TimerCallbackInfo, TimerCallbackReturn, Update,
    },
    css::EventFilter,
    dom::{Dom, LifecycleEvent, VirtualKeyCode},
    font::FontCacheSnapshot,
    option::OptionLifecycleEvent,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{
        AboutDialog, CloseGuardDocumentState, CloseGuardEvent, CloseGuardEventKind, MessageBox, MessageBoxKind, Modal, ModalState,
        StandardDialogEvent, StandardDialogEventKind,
    },
    window::WindowEventFilter,
};
use azlin_together_ui::program;
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec},
    files::FileOutcome,
    safe_write::Mark,
    shortcuts::{with_text, Shortcut},
    ui as kit,
};

pub use crate::app::AppState;
use crate::{
    app::{BackstagePage, Command, Screen},
    model::DocumentModel,
};

// ==== The app's facts ====

pub const SCREENS: [&str; 4] = ["editor", "open", "new", "settings"];

pub const SPEC: AppSpec = AppSpec {
    name: "AzWriter",
    binary: "AzWriter",
    summary: "documents that flow like a Markdown editor or sit on A4 pages, kept as Markdown files",
    screens: &SCREENS,
    files_help: "Markdown (.md), Word (.docx) or OpenDocument (.odt) files to import as new documents",
};

pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzWriter",
    version: env!("CARGO_PKG_VERSION"),
    // The About page says it by `azwriter-about-summary` (l10n::app_word).
    summary: "A document editor whose text flows like a Markdown editor (A4 pages are a View option): \
              headings, lists, tables, page breaks, Word import and PDF export. Every document is a \
              Markdown file in your data folder.",
    license: "MIT",
    app_folder: storage::APP_FOLDER,
};

pub static SHORTCUTS: [Shortcut; 8] = [
    Shortcut::new("azwriter-shortcut-document", "Mod+N", "azwriter-new-document"),
    Shortcut::new("azwriter-shortcut-document", "Mod+O", "azwriter-open-document"),
    Shortcut::new("azwriter-shortcut-document", "Mod+S", "azwriter-save"),
    Shortcut::new("azwriter-shortcut-document", "Mod+W", "azwriter-close-document"),
    Shortcut::new("azwriter-shortcut-document", "Mod+P", "azwriter-export-pdf"),
    Shortcut::new("azwriter-shortcut-document", "Mod+F", "azwriter-shortcut-search"),
    Shortcut::new("azwriter-group-window", "Escape", "azwriter-shortcut-escape"),
    Shortcut::new("azwriter-group-window", "F6", "azwriter-shortcut-next-pane"),
];

// ==== Start ====

pub fn start() {
    let args = match AppArgs::from_env(&SPEC) {
        Ok(a) => a,
        Err(message) => {
            println!("{message}");
            std::process::exit(if message.contains("USAGE") { 0 } else { 2 });
        }
    };
    let kit_ref = kit::create_kit(SPEC, ABOUT, &with_text(&SHORTCUTS), &[], args.clone());
    // AzWriter is always set in flora's blue, whatever the other apps show.
    kit::pin_theme(&kit_ref, azul_appkit::Theme::Flora);
    let data_root = {
        let mut k = kit_ref.clone();
        let root = k.downcast_ref::<kit::Kit>().map(|k| k.data_root.clone());
        root.unwrap_or_default()
    };
    // appkit's words and AzWriter's before any is said; the language chosen (Settings,
    // `--language`) says them from here.
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    // AzWorkspace keeps AzWriter current: the registration, the periodic check, the banner.
    azul_appkit::update::app::start(&kit_ref, &mut config, "azwriter");
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != azul_appkit::args::LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let mut st = AppState::new(kit_ref.clone(), data_root, args.sample);
    st.open.push(DocumentModel::untitled(model::new_document_id()));
    // The files named on the command line open like files the person picked, once the window is up: they are never read before the window.
    st.start_files = args.files.clone();
    match args.screen.as_deref() {
        Some("open") => {
            st.screen = Screen::Backstage;
            st.backstage = BackstagePage::Open;
        }
        Some("new") => {
            st.screen = Screen::Backstage;
            st.backstage = BackstagePage::New;
        }
        Some("settings") => kit::open_settings(&kit_ref, None),
        _ => {}
    }
    // A phone's window draws under the system bars: the ribbon's strip takes the status bar's band. A writing app's phone window starts with
    // the band folded, so that the page has the whole window.
    let window = azul_appkit::shell::start_folded(
        azul_appkit::shell::for_the_phone(kit::window_options(
            &kit_ref,
            layout,
            (1280.0, 800.0),
            (720.0, 480.0),
            on_window_created,
        )),
        azul_appkit::form::touch_platform(),
    );
    azlin_app_identity::this_app!().create_app(RefAny::new(st), config).run(window);
}

// ==== The window ====

/// The About box (open while `about_open`).
fn about_modal(app: &RefAny, st: &AppState) -> Dom {
    let version = azul_appkit::l10n::t_args(
        "azwriter-version",
        &[("version", azul_appkit::l10n::Arg::from(ABOUT.version))],
    );
    let about = AboutDialog::create(AzString::from(ABOUT.name), AzString::from(version))
        .with_icon(AzString::from("description"))
        .with_description(AzString::from(azul_appkit::l10n::app_word(
            ABOUT.name,
            "about-summary",
            ABOUT.summary,
        )))
        .with_copyright(AzString::from("Copyright 2026 the azul contributors"))
        .with_credit(AzString::from("azul"), AzString::from("MIT"))
        .with_credit(AzString::from("office_oxide"), AzString::from("MIT OR Apache-2.0"))
        .with_on_event(app.clone(), on_about)
        .dom()
        .with_id(ids::ABOUT);
    Modal::create(about)
        .with_title(azul_appkit::l10n::label("azwriter-about"))
        .with_open(st.about_open)
        .with_on_close(app.clone(), on_modal_close)
        .dom()
}

/// "Delete the document?": there is no way back from it, so it is asked.
fn delete_question(app: &RefAny, st: &AppState) -> Dom {
    let title = st.doc().map(DocumentModel::title).unwrap_or_default();
    let question = MessageBox::create(
        MessageBoxKind::Warning,
        AzString::from(azul_appkit::l10n::t_args("azwriter-delete-question", &[("title", azul_appkit::l10n::Arg::from(title.as_str()))])),
        azul_appkit::l10n::label("azwriter-delete-forever"),
    )
    .with_buttons(vec![azul_appkit::l10n::label("azwriter-delete"), azul_appkit::l10n::label("kit-button-cancel")], 1)
    .with_destructive_button(0, azul_appkit::l10n::label("azwriter-delete-forever"))
    .with_on_event(app.clone(), on_delete_answer as StandardDialogOnEventCallbackType);
    Modal::create(question.dom())
        .with_title("AzWriter")
        .with_open(true)
        .with_on_close(app.clone(), on_modal_close)
        .dom()
}

extern "C" fn on_delete_answer(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    if matches!((event.kind, event.index), (StandardDialogEventKind::Button, 0)) {
        return commands::run(&mut data, Command::DeleteConfirmed, &mut info);
    }
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.asking_delete = false;
    }
    Update::RefreshDom
}

/// The close guard asks this when a close request arrives: what is typed and not reported yet counts, and so does a write on its way (a
/// window that goes takes its threads with it).
extern "C" fn dirty_now(mut data: RefAny, mut info: CallbackInfo) -> CloseGuardDocumentState {
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return CloseGuardDocumentState::Saved;
    };
    let st = &mut *guard;
    commands::sync_doc(st, &mut info);
    if st.any_dirty() || st.is_saving() {
        CloseGuardDocumentState::Unsaved
    } else {
        CloseGuardDocumentState::Saved
    }
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // The layout's language says the words (a switch of it too).
    // Reading the mode and the theme makes a switch of either rebuild the window.
    let _mode = info.get_mode();
    let _theme = info.get_theme();
    let app = data.clone();
    // The engine's one rule for a phone's layout, asked while the DOM is built (a resize across 600 dp builds it again).
    let phone = azul_appkit::shell::is_phone();
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        // The window's fonts, for the pagination thread.
        if st.fonts.is_none() {
            st.fonts = Some(FontCacheSnapshot::from_layout_info(&info));
        }
        st.phone = phone;
        // The sidebar is the rail on a phone and open on a desktop, from the first layout and whenever the window crosses between the two.
        let st = &mut *st;
        azul_appkit::shell::follow_form_factor(&mut st.form_seen, &mut st.sidebar, phone);
        // The view the person chose last time on this device (flow or pages), once, at the first layout: only a window that holds a
        // sheet takes it, a phone starts in the flow whatever was kept.
        if !st.view_applied {
            st.view_applied = true;
            if pages::holds_a_sheet(info.get_window_width(), st.zoom_percent / 100.0) {
                let mut kit_ref = st.kit.clone();
                let kept = kit_ref
                    .downcast_ref::<kit::Kit>()
                    .and_then(|k| pages::view_named(k.settings.get(pages::VIEW_KEY)));
                if let Some(view) = kept {
                    st.view = view;
                }
            }
        }
    }
    let Some(guard) = data.downcast_ref::<AppState>() else {
        return Dom::create_body();
    };
    let st = &*guard;
    // The frame: the sidebar, the ribbon (the tabs are the title bar; on a phone they stand in the status bar's band beside the camera),
    // the text. The File and settings pages are its body while FILE is the selected pill (`ui_frame::editor_frame`).
    let content = ui_frame::editor_frame(st, &app, &info, phone);
    let document_name = st.doc().map_or_else(|| "AzWriter".to_string(), DocumentModel::title);
    let guarded = kit::close_guard(content, &document_name)
        .with_dirty_check(app.clone(), dirty_now as CloseGuardDirtyCheckCallbackType)
        .with_asking(st.asking_close)
        .with_on_event(app.clone(), on_close_guard)
        .dom();
    // A newer AzWriter waiting: the update kit's banner over everything else.
    let mut children: Vec<Dom> = azul_appkit::update::app::banner(&st.kit).into_iter().collect();
    children.push(guarded);
    children.push(about_modal(&app, st));
    if st.asking_delete {
        children.push(delete_question(&app, st));
    }
    // A protected file asks for its password in a dialog over the window (`opening::ask_for_password`).
    children.extend(program::sheet(st, &app));
    if let Some(ask) = &st.password_ask {
        children.push(azul_appkit::office_password_ui::dialog::<AppState>(ask, &app));
    }
    let mut root =
        Dom::create_div().with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;");
    for child in children {
        root.add_child(child);
    }
    Dom::create_body()
        .with_css("display: flex; flex-direction: column; margin: 0px; padding: 0px; height: 100%;")
        .with_child(ShellThemeScope::create(root).with_accent(ShellThemeAccent::Blue).dom())
        .with_callback(EventFilter::Window(WindowEventFilter::WindowFocusReceived), app.clone(), on_focus)
        .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), app.clone(), on_closing)
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app, on_key)
}

// ==== Callbacks ====

/// The window is asked to close. With nothing left to write it goes (else `on_close_guard` is asked first).
extern "C" fn on_closing(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        commands::sync_doc(&mut st, &mut info);
        if !st.has_unwritten_changes() && !st.is_saving() {
            program::window_closes(&mut *st);
        }
    }
    Update::DoNothing
}

/// The window has the focus again: words another app learned meanwhile count here too.
extern "C" fn on_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(st) = data.downcast_ref::<AppState>() {
        azul_appkit::spelling::refresh(&st.spelling, &mut info);
    }
    Update::DoNothing
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    kit::on_window_created(&st.kit, &mut info);
    azul_appkit::spelling::attach(&st.spelling, &mut info, &app, spelling::HOOKS);
    commands::list_documents(st, &mut info, &app);
    for path in std::mem::take(&mut st.start_files) {
        // (A link to a document somebody shares, where a file would be.)
        if !path.to_str().is_some_and(|link| program::join(st, link, &mut info, &app)) {
            commands::open_external(st, &mut info, &app, &path);
        }
    }
    // The pagination keeps up with the document (one at a time).
    let timer = Timer::create(app.clone(), pagination_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(400)));
    info.add_timer(TimerId::unique(), timer);
    // What the app said stays for the time its length asks, then the timer takes it away.
    azul_appkit::notice::watch::<AppState>(&app, &mut info);
    // The app's life: the open document is written when the app leaves the foreground.
    info.set_lifecycle_handler(app.clone(), on_lifecycle);
    // What the system hands to the app (a file shared to it, "Open with"): the files open like a file the person picked.
    info.set_open_handler(app.clone(), on_open);
    println!("AZWRITER_READY");
    Update::DoNothing
}

/// What the system hands to the app (`CallbackInfo::set_open_handler`): every file of the request opens like a file the person picked
/// (`commands::open_external`: capped, read on a Thread, then a document of its own); one that did not arrive says why.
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
            azul_appkit::share::Arrived::Failed { sentence } => st.notice = sentence,
        }
    }
    Update::RefreshDom
}

/// The app's life (`CallbackInfo::set_lifecycle_handler`): a phone ends a background process without another word,
/// so the open document is written when the app leaves the foreground, and once more when it is about to end, if it
/// has changes (the file job `Save` runs on a Thread, as before).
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
    commands::save_on_pause(st, &mut info, &app);
    Update::DoNothing
}

extern "C" fn pagination_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.quiet_ticks = st.quiet_ticks.saturating_add(1);
        paginate::ensure_when_due(&mut st, &mut info.callback_info, &app);
        commands::autosave(&mut st, &mut info.callback_info, &app);
        program::follow(&mut *st, &mut info.callback_info, &app);
        spelling::follow(&mut st, &mut info.callback_info);
    }
    TimerCallbackReturn::continue_unchanged()
}

/// Makes the sample documents of `--sample`, once, when the data folder has no document and the open one is the untouched blank one.
/// The first is shown and the others stand beside it in the sidebar.
fn make_sample(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if !st.sample || st.sample_done || !st.docs.is_empty() || st.is_dirty() {
        return;
    }
    st.sample_done = true;
    for (index, markdown) in storage::samples(&azul_appkit::l10n::locale()).iter().copied().enumerate() {
        let doc = DocumentModel::from_doc(
            model::new_document_id(),
            azul::widgets::RichTextDoc::create_from_markdown(markdown),
            String::new(),
        );
        if index == 0 {
            commands::show_document(st, doc);
        } else if st.can_open_more() {
            st.open.push(doc);
        }
    }
    st.active = 0;
    commands::save_all(st, info, app, storage::tag::SAVE);
}

/// The answers of the file jobs (`storage::tag`).
pub extern "C" fn on_files_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let mut close = false;
    // the Word file the document of this reply was made from, and the document as it was then (they are read before it)
    let (mut original, mut imported): (Option<Vec<u8>>, Option<Vec<u8>>) = (None, None);
    for outcome in reply.outcomes {
        match outcome {
            FileOutcome::Got { key, result } if storage::id_of_origin(&key).is_some() => {
                let is_file = storage::id_of_origin(&key).is_some_and(|(_, is_file)| is_file);
                let slot = if is_file { &mut original } else { &mut imported };
                match result {
                    Ok(bytes) => *slot = bytes,
                    Err(e) => {
                        st.notice = azul_appkit::l10n::t_args("azwriter-doc-unread", &[("why", azul_appkit::l10n::Arg::from(e))]);
                    }
                }
            }
            FileOutcome::Changed { key, theirs } => {
                let id = storage::id_of_key(&key).unwrap_or_default().to_string();
                if let Some(at) = st.pending_saves.iter().position(|(i, _)| *i == id) {
                    let (_, markdown) = st.pending_saves.remove(at);
                    if commands::changed_with_others(st, &mut info, &handle, &id, &theirs)
                        || commands::go_on_with_file(st, &mut info, &handle, &id, &markdown, &theirs)
                    {
                        close = true;
                    } else {
                        commands::changed_elsewhere(st, &mut info, &handle, &id, &markdown);
                    }
                }
            }
            FileOutcome::GotAll { files, errors, .. } => {
                st.docs = storage::entries_from(&files);
                st.listed = true;
                if let Some(e) = errors.first() {
                    st.notice = azul_appkit::l10n::t_args(
                        "azwriter-some-unread",
                        &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                    );
                }
                println!("AZWRITER_LISTED {}", st.docs.len());
            }
            FileOutcome::Got { key, result } if reply.tag == storage::tag::IMPORT => {
                commands::finish_import(st, &mut info, &handle, &key, result);
            }
            FileOutcome::Got { key, result } => match result {
                Ok(Some(bytes)) => {
                    let id = storage::id_of_key(&key).unwrap_or_default().to_string();
                    // asked for twice (a double click): the one that is open may have new text by now
                    if let Some(at) = st.index_of(&id) {
                        st.active = at;
                        st.screen = Screen::Editor;
                        continue;
                    }
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let storage::FileText { markdown, from_word, own, together } = storage::from_file_text(&text);
                    st.on_disk.insert(id.clone(), Mark::of(&bytes));
                    // drop: the mark of the file as it was before
                    let _ = st.text_marks.remove(&id);
                    if let Some(mark) = together {
                        st.text_marks.insert(id.clone(), mark);
                    }
                    let mut doc = DocumentModel::from_markdown(id, &markdown);
                    doc.docx_missing = original.is_none() && from_word;
                    if let Some(own) = own {
                        doc.mark_own(own.to_string());
                    }
                    if let Some(file) = original.take() {
                        let was = imported.take().map(|was| azul::widgets::RichTextDoc::create_from_markdown(String::from_utf8_lossy(&was).into_owned()));
                        doc.docx_origin = Some(model::DocxOrigin { bytes: std::sync::Arc::new(file), doc: was });
                    }
                    commands::show_document(st, doc);
                }
                Ok(None) => match storage::id_of_key(&key).filter(|id| st.shared.is_awaited(id)) {
                    Some(id) => {
                        commands::show_document(st, DocumentModel::untitled(id.to_string()));
                    }
                    None => st.notice = azul_appkit::l10n::t("azwriter-doc-gone"),
                },
                Err(e) => {
                    st.notice = azul_appkit::l10n::t_args(
                        "azwriter-doc-unread",
                        &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                    );
                }
            },
            FileOutcome::Put { key, result } if storage::id_of_origin(&key).is_some() => {
                st.keeping = st.keeping.saturating_sub(1);
                close = true;
                if let Err(e) = result {
                    st.close_after_save = false;
                    st.notice = azul_appkit::l10n::t_args("azwriter-word-not-kept", &[("why", azul_appkit::l10n::Arg::from(e))]);
                }
            }
            FileOutcome::Put { key, result } => {
                let save = storage::id_of_key(&key).map(str::to_string);
                match (save, result) {
                    (Some(id), Ok(())) => {
                        if let Some(at) = st.pending_saves.iter().position(|(i, _)| *i == id) {
                            let (_, markdown) = st.pending_saves.remove(at);
                            if let Some(mark) = st.sent.remove(&id) {
                                st.on_disk.insert(id.clone(), mark);
                            }
                            let waits = st.queued_text(&id).is_some();
                            // the document may have been closed while its write was on the way
                            if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
                                // (The mark is that of the text that waits: for a shared one that was opened again, this text is no older file.)
                                if !(waits && doc.saved.is_empty()) {
                                    doc.saved = markdown;
                                }
                                doc.save_failed = false;
                            } else if let Some(known) = st.closed_files.get_mut(&id) {
                                known.text = markdown;
                            }
                        }
                        println!("AZWRITER_SAVED {id}");
                        close = true;
                        commands::after_write(st, &mut info, &handle, &id);
                        if !st.is_saving_doc(&id) {
                            st.forget_closed(&id);
                        }
                    }
                    (Some(id), Err(e)) => {
                        let unwritten = st.pending_saves.iter().position(|(i, _)| *i == id).map(|at| st.pending_saves.remove(at).1);
                        if let Some(markdown) = unwritten {
                            st.keep_unwritten(&id, &markdown);
                        }
                        st.close_after_save = false;
                        if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
                            doc.save_failed = true;
                            // (It is tried again, also when only its mark was new.)
                            doc.is_mark_old = !doc.saved.is_empty();
                        }
                        st.notice = azul_appkit::l10n::t_args(
                            "azwriter-doc-unsaved",
                            &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                        );
                        commands::after_write(st, &mut info, &handle, &id);
                    }
                    (None, Ok(())) => {
                        st.notice = commands::share_out(st, &mut info, &key);
                        println!("AZWRITER_EXPORTED {key}");
                    }
                    (None, Err(e)) => {
                        st.notice = azul_appkit::l10n::t_args(
                            "azwriter-export-failed",
                            &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                        );
                    }
                }
            }
            FileOutcome::Deleted { key, result } => match result {
                Ok(()) => println!(
                    "AZWRITER_DELETED {}",
                    storage::id_of_key(&key).unwrap_or_default()
                ),
                Err(e) => {
                    st.notice = azul_appkit::l10n::t_args(
                        "azwriter-doc-undeleted",
                        &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                    );
                }
            },
        }
    }
    if reply.tag == storage::tag::LIST {
        make_sample(st, &mut info, &handle);
    }
    if reply.tag == storage::tag::SAVE && st.screen == Screen::Backstage && st.backstage == BackstagePage::Open {
        commands::list_documents(st, &mut info, &handle);
    }
    if close && st.close_after_save && !st.is_saving() {
        info.close_window();
    }
    Update::RefreshDom
}

/// The close guard: a close was asked while the document has changes, or
/// the question was answered.
extern "C" fn on_close_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match event.kind {
        CloseGuardEventKind::Ask => {
            commands::sync_doc(st, &mut info);
            commands::write_undone(st, &mut info, &handle);
            // everything is on its way to its file: the window goes when the last write lands
            if st.has_unwritten_changes() {
                st.asking_close = true;
            } else {
                st.close_after_save = true;
            }
        }
        CloseGuardEventKind::Save => {
            st.asking_close = false;
            st.close_after_save = true;
            commands::save_all(st, &mut info, &handle, storage::tag::SAVE_AND_CLOSE);
            // the last write landed while the question stood: there is no answer to wait for
            if !st.is_saving() {
                info.close_window();
            }
        }
        // The guard closes the window itself.
        CloseGuardEventKind::Discard => st.discard_document(),
        CloseGuardEventKind::Cancel => st.asking_close = false,
    }
    Update::RefreshDom
}

extern "C" fn on_about(mut data: RefAny, _info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.about_open = false;
    }
    Update::RefreshDom
}

extern "C" fn on_modal_close(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    if let Some(mut st) = data.downcast_mut::<AppState>() {
        st.about_open = false;
        st.asking_delete = false;
    }
    Update::RefreshDom
}

/// The window's keys: the kit's first (settings, F1), then the document's.
/// The text's keys (formats, undo) are the editor's.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((kit_ref, screen, about_open, asking_delete)) = data
        .downcast_ref::<AppState>()
        .map(|s| (s.kit.clone(), s.screen, s.about_open, s.asking_delete))
    else {
        return Update::DoNothing;
    };
    // the question is about the document that is shown: no key changes which one that is under it
    if asking_delete {
        return Update::DoNothing;
    }
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    if kit::settings_open(&kit_ref) {
        return Update::DoNothing;
    }
    let Some(key) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let modifiers = info.get_key_modifiers();
    let primary = modifiers.primary_down();
    let cmd = match (key, primary, modifiers.shift) {
        (VirtualKeyCode::S, true, false) => Command::Save,
        (VirtualKeyCode::N, true, false) => Command::NewDocument,
        (VirtualKeyCode::O, true, false) => Command::OpenBackstage(BackstagePage::Open),
        (VirtualKeyCode::P, true, false) => Command::ExportPdf,
        (VirtualKeyCode::W, true, false) => Command::CloseDocument,
        (VirtualKeyCode::Escape, false, _) if about_open => {
            if let Some(mut st) = data.downcast_mut::<AppState>() {
                st.about_open = false;
            }
            info.prevent_default();
            return Update::RefreshDom;
        }
        (VirtualKeyCode::Escape, false, _) if screen == Screen::Backstage => Command::CloseBackstage,
        _ => return Update::DoNothing,
    };
    info.prevent_default();
    commands::run(&mut data, cmd, &mut info)
}

#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}
