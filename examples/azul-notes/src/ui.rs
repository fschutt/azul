//! The window: the notes in azul's app frame (`ui_frame.rs`), or the settings or a note's history
//! in its place, with the sheets (the command palette, a notebook's name, a link, a confirmation)
//! over it. The frame's parts have their files (`ui_sidebar`, `ui_ribbon`, `ui_location`,
//! `ui_page`, `ui_status`, `ui_sheet`, `ui_more`); what runs is `actions.rs`. What stays here is the
//! window's layout and its keys, the dropped files, the sheets over the window, the command
//! palette, the settings page, About, the exports and the version history.
//! The editor's own callbacks are in `editor.rs`, the storage answers in `jobs.rs`.

use std::path::PathBuf;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackInfo, LayoutCallbackInfo, RefAny, SegmentedOnChangeCallbackType,
        ShellCommandPaletteOnQueryCallbackType, ShellCommandPaletteOnRunCallbackType,
        StandardDialogOnEventCallbackType, TextInputOnTextInputCallbackType,
        TextInputOnVirtualKeyDownCallbackType, Update,
    },
    css::{DarkLightMode, EventFilter},
    dialog::{FileDialog, FileOpenResult},
    dom::{Dom, VirtualKeyCode},
    option::{OptionDarkLightMode, OptionFileTypeList, OptionString},
    shells::{ShellCommandPalette, ShellEmptyState, ShellPaletteCommand, ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    vec::StringVec,
    widgets::{
        AboutDialog, Button, ButtonType, Modal, ModalState, OnTextInputReturn, Segmented, SegmentedState,
        StandardDialogEvent, TextInput, TextInputState, TextInputValid,
    },
    window::WindowEventFilter,
};

use azul_appkit::{
    args::{ModePref, Theme},
    l10n::{label, t, t_args, Arg},
    settings::AppSettings,
    ui::{self as kit, AppSection},
};

use crate::{
    actions::{self, Action},
    arrive, editor, ids, jobs,
    look::{self, Look, TextSize},
    model::{self, Scope},
    store::Job,
    ui_frame, ui_sidebar, with_state, AppState, HistoryView, Overlay, Screen,
};

// ==== The window ====

/// The window's layout.
pub extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // The layout's language says the words (a switch of it too).
    azul_appkit::l10n::begin_layout(&info);
    // Reading the mode makes a light / dark switch rebuild the window (a
    // theme switch always does).
    let look = look::of(
        look::is_flora(info.get_theme().as_str()),
        matches!(info.get_mode(), DarkLightMode::Dark),
    );
    let app = data.clone();
    // Whether this layout is a phone's: what an event handler asks (the engine's rule reads the window being built).
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        s.phone = azul_appkit::form::phone_of(s.form);
        // a window that turned into a phone's (or a desktop's again) gets the sidebar of that form
        let s = &mut *s;
        azul_appkit::shell::follow_form_factor(&mut s.form_seen, &mut s.sidebar, s.phone);
    }
    let Some(guard) = data.downcast_ref::<AppState>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    // a page that is no frame (the settings, a page's versions) keeps clear of the system's bars itself: a phone's window draws under them
    let content = if kit::settings_open(&s.kit) {
        azul_appkit::shell::clear_of_bars(settings_screen(s, &app, look), &info)
    } else {
        match s.screen {
            Screen::Notes => ui_frame::frame(s, &app, &info, look),
            Screen::History => azul_appkit::shell::clear_of_bars(history_screen(s, &app, look), &info),
        }
    };
    let area = Dom::create_div()
        .with_id(ids::NOTES_AREA)
        .with_css("position: relative; display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(content)
        .with_child(overlay_dom(s, &app, look))
        .with_child(about_modal(s, &app));
    let column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(area);
    // No font here: the theme scope sets the hand every text inherits (the
    // system's UI font under flat, flora's Garamond under flora).
    Dom::create_body()
        .with_css("display: flex; flex-direction: column; height: 100%; margin: 0px;")
        .with_child(
            ShellThemeScope::create(column)
                .with_accent(ShellThemeAccent::Leaf)
                .dom(),
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_window_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::WindowFocusReceived),
            app.clone(),
            jobs::on_window_focus,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app.clone(),
            jobs::on_close_requested,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::DroppedFile),
            app,
            on_dropped_file,
        )
}

fn strs(items: &[&str]) -> StringVec {
    azul_appkit::l10n::labels(items)
}

/// A line of text.
/// (A key of the resources, or words as they are.)
fn text_line(text: &str, css: &str) -> Dom {
    Dom::create_p_with_text(label(text)).with_css(format!("margin: 0px; {css}"))
}

// ==== The window ====

/// The window's shortcuts (the editor's own are in `editor.rs`).
extern "C" fn on_window_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let keyboard = info.get_current_keyboard_state();
    let Some(key) = keyboard.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let modifiers = info.get_key_modifiers();
    let primary = modifiers.primary_down();
    let shift = modifiers.shift;
    // The kit's keys first: Mod+, (settings), F1 (the shortcuts), Escape
    // (leave the settings).
    if let Some(kit_ref) = data.downcast_ref::<AppState>().map(|s| s.kit.clone()) {
        if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
            return update;
        }
        if kit::settings_open(&kit_ref) {
            return Update::DoNothing;
        }
    }
    with_state(&mut data, &mut info, |s, info, app| match (key, primary, shift) {
        (VirtualKeyCode::N, true, false) => {
            info.prevent_default();
            jobs::new_note(info, app, s);
            Update::RefreshDom
        }
        (VirtualKeyCode::K, true, false) => {
            info.prevent_default();
            s.overlay = if s.overlay == Overlay::Palette {
                Overlay::None
            } else {
                s.palette_query.clear();
                Overlay::Palette
            };
            Update::RefreshDom
        }
        (VirtualKeyCode::K, true, true) => {
            info.prevent_default();
            open_link_sheet(s, info);
            Update::RefreshDom
        }
        (VirtualKeyCode::S, true, false) => {
            info.prevent_default();
            if let Some(note) = s.open_note_mut() {
                note.mark_dirty();
            }
            let started = jobs::save_all(info, app, s, true);
            crate::refresh_if(started)
        }
        (VirtualKeyCode::P, true, true) => {
            info.prevent_default();
            toggle_pin(info, app, s)
        }
        (VirtualKeyCode::H, true, true) => {
            info.prevent_default();
            show_history(info, app, s);
            Update::RefreshDom
        }
        (VirtualKeyCode::Escape, _, _) => {
            if s.about_open {
                s.about_open = false;
                Update::RefreshDom
            } else if s.overlay != Overlay::None {
                s.overlay = Overlay::None;
                Update::RefreshDom
            } else if s.screen != Screen::Notes {
                s.screen = Screen::Notes;
                s.history = None;
                println!("AZNOTES_SCREEN notes");
                Update::RefreshDom
            } else {
                Update::DoNothing
            }
        }
        _ => Update::DoNothing,
    })
}

/// Files dropped on the window: text files (Markdown, plain text) become pages of the shown
/// notebook, images go into the open note, after the block the caret was last in.
extern "C" fn on_dropped_file(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let dropped: Vec<PathBuf> = info
        .get_dropped_files()
        .as_ref()
        .iter()
        .map(|f| PathBuf::from(f.as_str()))
        .collect();
    let (texts, rest): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| arrive::is_text_file(p));
    let images: Vec<PathBuf> = rest
        .into_iter()
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
                    )
                })
        })
        .collect();
    if texts.is_empty() && images.is_empty() {
        return Update::DoNothing;
    }
    with_state(&mut data, &mut info, |s, info, app| {
        if !texts.is_empty() {
            jobs::open_text_files(info, app, s, &texts);
            // the pages are the main view: a phone's drawer gives way to them
            s.sidebar = azul_appkit::form::after_choice(s.sidebar, ui_frame::phone_now(s));
        }
        if images.is_empty() {
            return Update::RefreshDom;
        }
        let Some(note) = s.open_note() else {
            return Update::RefreshDom;
        };
        let job = Job::Import {
            id: note.id.clone(),
            prefix: note.assets_prefix(),
            sources: images,
            at: s.editor.caret_block,
        };
        jobs::spawn(info, app, s, job);
        Update::RefreshDom
    })
}

/// File's "Import a file": the system's file picker, then the arrival of what was picked.
pub(crate) fn open_file_dialog(data: &RefAny) {
    let _request = FileDialog::open_file(
        label("aznotes-open-dialog"),
        OptionString::None,
        OptionFileTypeList::None,
        data.clone(),
        on_file_picked,
    );
}

/// The picker answered: a file arrives as a page; no file picked is a cancel (silent) or a refusal
/// by the system, which the status line names.
extern "C" fn on_file_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let why = picked.error.into_option().map(|e| e.as_str().to_string());
    let path = picked
        .path
        .into_option()
        .map(|p| PathBuf::from(p.as_string().as_str()));
    with_state(&mut data, &mut info, |s, info, app| match path {
        Some(path) => {
            jobs::open_text_files(info, app, s, &[path]);
            s.sidebar = azul_appkit::form::after_choice(s.sidebar, ui_frame::phone_now(s));
            Update::RefreshDom
        }
        None => match why {
            Some(why) => {
                s.notice = t_args("aznotes-open-failed", &[("why", Arg::from(why))]);
                Update::RefreshDom
            }
            // cancelled
            None => Update::DoNothing,
        },
    })
}

// ==== The navigation pane ====

/// Shows `scope`; the open page stays open when the sidebar's pages hold it, else the first page
/// opens.
pub fn show_scope(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, scope: Scope) {
    s.query.scope = scope;
    s.screen = Screen::Notes;
    let listed: Vec<String> = ui_sidebar::pages_listed(s)
        .into_iter()
        .map(|i| s.library.notes[i].id.clone())
        .collect();
    let keep = s.open.as_ref().is_some_and(|id| listed.contains(id));
    if !keep {
        if let Some(first) = listed.first() {
            let first = first.clone();
            jobs::open_note(info, app, s, &first);
        }
    }
}

/// Pins or unpins the open note.
pub fn toggle_pin(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) -> Update {
    let Some(id) = s.open.clone() else {
        return Update::DoNothing;
    };
    if let Some(note) = s.library.get_mut(&id) {
        note.meta.pinned = !note.meta.pinned;
        note.mark_dirty();
    }
    jobs::save_note(info, app, s, &id, false);
    Update::RefreshDom
}

/// Opens the first page the sidebar lists other than `id`, or none.
fn open_next(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    let next = ui_sidebar::pages_listed(s)
        .into_iter()
        .find(|&i| s.library.notes[i].id != id)
        .map(|i| s.library.notes[i].id.clone());
    match next {
        Some(next) => jobs::open_note(info, app, s, &next),
        None => {
            if let Some(host) = editor::host_node(info, editor::root_dom()) {
                info.reset_editor_content(host, false);
            }
            s.open = None;
        }
    }
}

/// Delete in the list: a note goes to the Trash; in the Trash, a
/// confirmation deletes it for good.
pub fn delete_note(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    let Some(note) = s.library.get(id) else {
        return;
    };
    if note.is_trashed() {
        s.overlay = Overlay::ConfirmDelete { id: id.to_string() };
        return;
    }
    let trash = model::trash_path(note.home_notebook());
    if let Some(note) = s.library.get_mut(id) {
        note.move_to(&trash);
    }
    if s.open.as_deref() == Some(id) {
        open_next(info, app, s, id);
    }
    jobs::save_note(info, app, s, id, false);
}

/// Whether pages are being saved or wait for their save: a notebook's files do not move under them.
fn saves_pending(s: &AppState) -> bool {
    !s.saving.is_empty() || s.library.notes.iter().any(|n| n.dirty)
}

/// Calls the notebook `from` by the path `name` says: its pages, their images and the Trash's twin
/// move in one storage job. The reason (a key of the resources) when it cannot be done now.
pub(crate) fn rename_notebook(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut AppState,
    from: &str,
    name: &str,
) -> Result<(), &'static str> {
    let to = model::clean_notebook_path(name)?;
    if to == from {
        return Ok(());
    }
    if model::is_inside(&to, from) {
        return Err("aznotes-notebook-inside-itself");
    }
    if s.library.has_notebook(&to) {
        return Err("aznotes-notebook-exists");
    }
    if saves_pending(s) {
        return Err("aznotes-notebook-saving");
    }
    let moved = s.library.rename_notebook(from, &to);
    let open: Vec<String> = s.nav.expanded.iter().filter(|p| model::is_inside(p, from)).cloned().collect();
    for path in open {
        s.nav.expanded.remove(&path);
        if let Some(now) = model::renamed_path(&path, from, &to) {
            s.nav.expanded.insert(now);
        }
    }
    let mut so_far = String::new();
    for segment in to.split('/') {
        if !so_far.is_empty() {
            so_far.push('/');
        }
        so_far.push_str(segment);
        s.nav.expanded.insert(so_far.clone());
    }
    if let Scope::Notebook(shown) = &s.query.scope {
        if let Some(now) = model::renamed_path(shown, from, &to) {
            s.query.scope = Scope::Notebook(now);
        }
    }
    jobs::spawn(info, app, s, Job::MoveTrees { moves: crate::store::rename_moves(from, &to) });
    s.notice = t_args("aznotes-notebook-renamed", &[("name", Arg::from(to.as_str()))]);
    println!("AZNOTES_NOTEBOOK_RENAMED {from} {to} {moved}");
    Ok(())
}

/// A notebook with pages asks before its pages go to the Trash; an empty one just goes.
pub(crate) fn trash_notebook(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, path: &str) {
    if s.library.count_in(path) > 0 {
        s.overlay = Overlay::ConfirmTrashNotebook { path: path.to_string() };
    } else {
        trash_notebook_now(info, app, s, path);
    }
}

/// The notebook `path` and its pages go to the Trash, in memory at once and in storage by one job;
/// what is shown moves to All pages, and the open page moves to the next one if it went.
fn trash_notebook_now(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, path: &str) {
    if saves_pending(s) {
        s.notice = t("aznotes-notebook-saving");
        return;
    }
    let open_went = s
        .open
        .as_deref()
        .and_then(|id| s.library.get(id))
        .is_some_and(|n| !n.is_trashed() && model::is_inside(n.home_notebook(), path));
    let moved = s.library.trash_notebook(path);
    s.nav.expanded.retain(|p| !model::is_inside(p, path));
    if matches!(&s.query.scope, Scope::Notebook(shown) if model::is_inside(shown, path)) {
        s.query.scope = Scope::All;
    }
    jobs::spawn(info, app, s, Job::MoveTrees { moves: crate::store::trash_moves(path) });
    if open_went {
        let id = s.open.clone().unwrap_or_default();
        open_next(info, app, s, &id);
    }
    s.notice = if moved == 0 {
        t("aznotes-notebook-removed")
    } else {
        t_args("aznotes-notebook-trashed", &[("count", Arg::from(moved))])
    };
    println!("AZNOTES_NOTEBOOK_TRASHED {path} {moved}");
}

/// Restores a trashed note into its notebook.
pub fn restore_note(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    let Some(home) = s.library.get(id).map(|n| n.home_notebook().to_string()) else {
        return;
    };
    if let Some(note) = s.library.get_mut(id) {
        note.move_to(&home);
    }
    jobs::save_note(info, app, s, id, false);
}

/// Deletes a note for good: its file, its images, its versions.
pub fn delete_forever(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    let Some(note) = s.library.get(id) else {
        return;
    };
    let mut keys = vec![note.key()];
    if let Some(old) = &note.moved_from {
        keys.push(old.clone());
    }
    let job = Job::Delete {
        id: id.to_string(),
        keys,
        prefixes: vec![note.assets_prefix(), model::history_prefix(id)],
    };
    let saved = !note.saved.is_empty();
    if s.open.as_deref() == Some(id) {
        open_next(info, app, s, id);
    }
    s.library.notes.retain(|n| n.id != id);
    if saved {
        jobs::spawn(info, app, s, job);
    }
}

// ==== The editor pane ====

fn text_return(update: Update) -> OnTextInputReturn {
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// The folder of the data root a phone's exports are written into.
const EXPORTS_FOLDER: &str = "exports";

/// A file name for an export of `title`.
fn export_name(title: &str, extension: &str) -> String {
    let base: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' })
        .collect();
    let base = base.trim();
    format!("{}.{extension}", if base.is_empty() { "note" } else { base })
}

/// The open note as a PDF (A4 at 96 dpi), through azul's paged pipeline;
/// the state is let go before the render.
pub(crate) fn export_pdf(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    // The paper is white in every theme (a print); the hand is the theme's:
    // flora's Garamond in flora's ink, flat's sans.
    let flora = look::is_flora(info.get_theme().as_str());
    let (name, dom) = {
        let Some(mut guard) = data.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let _ = editor::sync(s, info);
        let Some(note) = s.open_note() else {
            return Update::DoNothing;
        };
        let ink = if flora { "#262521" } else { look::LIGHT.text };
        let page = Dom::create_body()
            .with_css(format!(
                "margin: 0px; padding: 72px; background: white; color: {ink}; font-family: {};",
                look::paper_font(flora)
            ))
            .with_child(editor::print_dom(
                s,
                note,
                &note.doc,
                note.display_title(),
                look::TextSize::Medium.px_for(flora) - 1.0,
                flora,
            ));
        (export_name(note.display_title(), "pdf"), page)
    };
    let bytes = azul::pdf::Pdf::create()
        .from_dom_in_callback(*info, dom, 794.0, 1123.0)
        .as_ref()
        .to_vec();
    if bytes.is_empty() {
        eprintln!("[aznotes] the PDF export produced no bytes");
        return Update::DoNothing;
    }
    export_bytes(data, info, name.as_str(), "application/pdf", bytes, "pdf")
}

/// The open note's file as it is on disk (front matter and Markdown).
pub(crate) fn export_markdown(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let mut file: Option<(String, Vec<u8>)> = None;
    let update = with_state(data, info, |s, info, _| {
        let _ = editor::sync(s, info);
        if let Some(note) = s.open_note() {
            file = Some((export_name(note.display_title(), "md"), note.to_file().into_bytes()));
        }
        Update::DoNothing
    });
    match file {
        Some((name, bytes)) => export_bytes(data, info, &name, "text/markdown", bytes, "md"),
        None => update,
    }
}

/// The open note's words without any marks: the title, a blank line, then the text as the editor
/// shows it (a checklist's boxes and a list's bullets are the text's own).
pub(crate) fn export_text(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let mut file: Option<(String, Vec<u8>)> = None;
    let update = with_state(data, info, |s, info, _| {
        let _ = editor::sync(s, info);
        if let Some(note) = s.open_note() {
            let text = note.doc.to_plain_text();
            file = Some((export_name(note.display_title(), "txt"), text.as_str().as_bytes().to_vec()));
        }
        Update::DoNothing
    });
    match file {
        Some((name, bytes)) => export_bytes(data, info, &name, "text/plain", bytes, "txt"),
        None => update,
    }
}

/// How an export reaches the user: ONE function, so that every export does the same. A desktop shows
/// the save dialog. A phone has none (`FileDialog::save_bytes` answers false there): the file is
/// written into `<data>/exports` and handed to the system's share sheet (`azul_appkit::handover`), from which the
/// person saves it to Files, mails it or sends it on; where the platform has no sheet the status line says where
/// the file is, and where the sheet could not be shown it says why.
fn export_bytes(data: &mut RefAny, info: &mut CallbackInfo, name: &str, mime: &str, bytes: Vec<u8>, kind: &str) -> Update {
    let len = bytes.len();
    if !azul_appkit::form::touch_platform() {
        if FileDialog::save_bytes(name, mime, bytes) {
            println!("AZNOTES_EXPORTED {kind} {len}");
        }
        return Update::DoNothing;
    }
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let dir = s.root.join(EXPORTS_FOLDER);
    let path = dir.join(name);
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, &bytes)) {
        Ok(()) => {
            println!("AZNOTES_EXPORTED {kind} {len} {}", path.display());
            let handed = azul_appkit::handover::hand_file(info, &path, name);
            println!("AZNOTES_SHARED {} {}", path.display(), handed.word());
            s.notice = match handed {
                // the system's sheet is up: it says the rest
                azul_appkit::handover::Handed::Shown => String::new(),
                azul_appkit::handover::Handed::Unavailable(_) => {
                    t_args("aznotes-exported-to", &[("path", Arg::from(path.display().to_string()))])
                }
                azul_appkit::handover::Handed::Problem(why) => t_args("aznotes-share-failed", &[("why", Arg::from(why))]),
            };
        }
        Err(e) => {
            eprintln!("[aznotes] the export {} could not be written: {e}", path.display());
            s.notice = t_args("aznotes-export-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }
    Update::RefreshDom
}

// ==== Sheets over the window ====

/// A sheet: a panel centred over a backdrop, `id` on the panel.
fn sheet(look: &Look, id: AzString, title: &str, body: Dom, buttons: Dom) -> Dom {
    Dom::create_div()
        .with_id(ids::SHEET_BACKDROP)
        .with_css(format!(
            "position: absolute; left: 0px; top: 0px; right: 0px; bottom: 0px; background: {}; \
             display: flex; flex-direction: column; align-items: center; justify-content: center; \
             padding: 16px; box-sizing: border-box;",
            look.backdrop
        ))
        .with_child(
            Dom::create_div()
                .with_id(id)
                .with_accessibility_name(label(title))
                .with_css(format!(
                    "width: 100%; max-width: 440px; padding: 18px 20px; box-sizing: border-box; background: {}; color: {}; \
                     border-radius: {}; border: 1px solid {}; display: flex; flex-direction: column;",
                    look.sheet, look.text, look.sheet_radius, look.line
                ))
                .with_child(text_line(title, "font-size: 16px; font-weight: bold; margin-bottom: 12px;"))
                .with_child(body)
                .with_child(
                    buttons.with_css(
                        "display: flex; flex-direction: row; justify-content: flex-end; margin-top: 14px;",
                    ),
                ),
        )
}

/// A sheet's button.
fn sheet_button(app: &RefAny, id: AzString, text: &str, kind: ButtonType, action: ButtonOnClickCallbackType) -> Dom {
    Button::create(label(text))
        .with_button_type(kind)
        .with_on_click(app.clone(), action)
        .dom()
        .with_id(id)
        .with_css("margin-left: 6px;")
}

/// What is over the window, if anything.
fn overlay_dom(s: &AppState, app: &RefAny, look: &Look) -> Dom {
    match &s.overlay {
        Overlay::None => Dom::create_div(),
        Overlay::Palette => palette_dom(s, app),
        Overlay::NewNotebook { name, error } => {
            let mut body = Dom::create_div()
                .with_css("display: flex; flex-direction: column;")
                .with_child(text_line("aznotes-name-path-notebook-inside",
                    &format!("font-size: 12px; color: {}; margin-bottom: 8px;", look.muted),
                ))
                .with_child(
                    TextInput::create()
                        .with_text(name.as_str())
                        .with_placeholder(label("aznotes-notebook-name"))
                        .with_accessibility_name(label("aznotes-notebook-name"))
                        .with_on_text_input(app.clone(), on_sheet_text as TextInputOnTextInputCallbackType)
                        .with_on_virtual_key_down(app.clone(), on_sheet_key as TextInputOnVirtualKeyDownCallbackType)
                        .dom()
                        .with_id(ids::SHEET_FIELD),
                );
            if !error.is_empty() {
                body.add_child(text_line(error, &format!("font-size: 12px; color: {}; margin-top: 6px;", look.error)));
            }
            let buttons = Dom::create_div()
                .with_child(sheet_button(app, ids::SHEET_CANCEL, "kit-button-cancel", ButtonType::Default, on_sheet_cancel))
                .with_child(sheet_button(app, ids::SHEET_OK, "aznotes-create", ButtonType::Primary, on_sheet_ok));
            sheet(look, ids::SHEET_NEW_NOTEBOOK, "aznotes-new-notebook", body, buttons)
        }
        Overlay::Link { url, spans, .. } => {
            let hint = if spans.is_empty() {
                "aznotes-link-no-selection"
            } else {
                "aznotes-link-selection"
            };
            let body = Dom::create_div()
                .with_css("display: flex; flex-direction: column;")
                .with_child(text_line(hint, &format!("font-size: 12px; color: {}; margin-bottom: 8px;", look.muted)))
                .with_child(
                    TextInput::create_url()
                        .with_text(url.as_str())
                        .with_placeholder("https://")
                        .with_accessibility_name(label("aznotes-link-address"))
                        .with_on_text_input(app.clone(), on_sheet_text as TextInputOnTextInputCallbackType)
                        .with_on_virtual_key_down(app.clone(), on_sheet_key as TextInputOnVirtualKeyDownCallbackType)
                        .dom()
                        .with_id(ids::SHEET_FIELD),
                );
            let mut buttons = Dom::create_div();
            if !url.trim().is_empty() {
                buttons.add_child(sheet_button(app, ids::SHEET_OPEN, "aznotes-open", ButtonType::Link, on_link_open));
            }
            let buttons = buttons
                .with_child(sheet_button(app, ids::SHEET_REMOVE, "aznotes-remove-link", ButtonType::Default, on_link_remove))
                .with_child(sheet_button(app, ids::SHEET_CANCEL, "kit-button-cancel", ButtonType::Default, on_sheet_cancel))
                .with_child(sheet_button(app, ids::SHEET_OK, "aznotes-link", ButtonType::Primary, on_sheet_ok));
            sheet(look, ids::SHEET_LINK, "aznotes-link", body, buttons)
        }
        Overlay::ConfirmDelete { id } => {
            let title = s.library.get(id).map_or(model::UNTITLED, |n| n.display_title());
            let body = text_line(
                &t_args("aznotes-delete-forever-what", &[("title", Arg::from(title))]),
                "font-size: 13px;",
            );
            let buttons = Dom::create_div()
                .with_child(sheet_button(app, ids::SHEET_CANCEL, "kit-button-cancel", ButtonType::Default, on_sheet_cancel))
                .with_child(sheet_button(app, ids::SHEET_OK, "aznotes-delete-forever", ButtonType::Danger, on_sheet_ok));
            sheet(look, ids::SHEET_DELETE, "aznotes-delete-forever-ask", body, buttons)
        }
        Overlay::RenameNotebook { name, error, .. } => {
            let mut body = Dom::create_div()
                .with_css("display: flex; flex-direction: column;")
                .with_child(text_line("aznotes-rename-notebook-hint",
                    &format!("font-size: 12px; color: {}; margin-bottom: 8px;", look.muted),
                ))
                .with_child(
                    TextInput::create()
                        .with_text(name.as_str())
                        .with_placeholder(label("aznotes-notebook-name"))
                        .with_accessibility_name(label("aznotes-notebook-name"))
                        .with_on_text_input(app.clone(), on_sheet_text as TextInputOnTextInputCallbackType)
                        .with_on_virtual_key_down(app.clone(), on_sheet_key as TextInputOnVirtualKeyDownCallbackType)
                        .dom()
                        .with_id(ids::SHEET_FIELD),
                );
            if !error.is_empty() {
                body.add_child(text_line(error, &format!("font-size: 12px; color: {}; margin-top: 6px;", look.error)));
            }
            let buttons = Dom::create_div()
                .with_child(sheet_button(app, ids::SHEET_CANCEL, "kit-button-cancel", ButtonType::Default, on_sheet_cancel))
                .with_child(sheet_button(app, ids::SHEET_OK, "aznotes-rename", ButtonType::Primary, on_sheet_ok));
            sheet(look, ids::SHEET_RENAME_NOTEBOOK, "aznotes-rename-notebook", body, buttons)
        }
        Overlay::ConfirmTrashNotebook { path } => {
            let body = text_line(
                &t_args(
                    "aznotes-trash-notebook-what",
                    &[
                        ("name", Arg::from(model::notebook_name(path))),
                        ("count", Arg::from(s.library.count_in(path))),
                    ],
                ),
                "font-size: 13px;",
            );
            let buttons = Dom::create_div()
                .with_child(sheet_button(app, ids::SHEET_CANCEL, "kit-button-cancel", ButtonType::Default, on_sheet_cancel))
                .with_child(sheet_button(app, ids::SHEET_OK, "aznotes-trash-notebook", ButtonType::Danger, on_sheet_ok));
            sheet(look, ids::SHEET_TRASH_NOTEBOOK, "aznotes-trash-notebook", body, buttons)
        }
    }
}

/// Opens the link sheet for the editor's selection (taken now: the sheet's
/// field takes the focus); its address field starts with the link the
/// selection (or the caret) is on.
pub fn open_link_sheet(s: &mut AppState, info: &mut CallbackInfo) {
    let _ = editor::sync(s, info);
    let spans = editor::selection(s, info);
    let (block, at) = spans
        .first()
        .map_or((s.editor.caret_block, s.editor.caret_byte), |(b, start, _)| (*b, *start));
    let url = s
        .editor
        .doc
        .blocks
        .get(block)
        .and_then(|blk| {
            let mut offset = 0usize;
            blk.runs.iter().find_map(|r| {
                let len = r.text.as_str().len();
                let hit = offset <= at && at < offset + len.max(1);
                offset += len;
                match &r.link {
                    azul::option::OptionString::Some(link) if hit => Some(link.as_str().to_string()),
                    _ => None,
                }
            })
        })
        .unwrap_or_default();
    s.overlay = Overlay::Link { url, spans };
}

extern "C" fn on_sheet_text(mut data: RefAny, mut info: CallbackInfo, field: TextInputState) -> OnTextInputReturn {
    let text = field.get_text().as_str().to_string();
    with_state(&mut data, &mut info, |s, _, _| {
        match &mut s.overlay {
            Overlay::NewNotebook { name, error } | Overlay::RenameNotebook { name, error, .. } => {
                *name = text;
                error.clear();
            }
            Overlay::Link { url, .. } => *url = text,
            _ => {}
        }
        Update::DoNothing
    });
    text_return(Update::DoNothing)
}

extern "C" fn on_sheet_key(mut data: RefAny, mut info: CallbackInfo, _field: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            with_state(&mut data, &mut info, |s, info, app| sheet_ok(info, app, s))
        }
        Some(VirtualKeyCode::Escape) => with_state(&mut data, &mut info, |s, _, _| {
            s.overlay = Overlay::None;
            Update::RefreshDom
        }),
        _ => Update::DoNothing,
    };
    text_return(update)
}

extern "C" fn on_sheet_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, info, _| {
        s.overlay = Overlay::None;
        editor::focus_editor(info);
        Update::RefreshDom
    })
}

extern "C" fn on_sheet_ok(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, info, app| sheet_ok(info, app, s))
}

/// The link sheet's Open: the address with the system's handler.
extern "C" fn on_link_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        if let Overlay::Link { url, .. } = &s.overlay {
            let url = url.trim().to_string();
            if editor::open_url(&url) {
                println!("AZNOTES_OPENED_LINK {url}");
            }
        }
        Update::DoNothing
    })
}

extern "C" fn on_link_remove(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, info, _| {
        if let Overlay::Link { url, .. } = &mut s.overlay {
            url.clear();
        }
        apply_link(s, info, None);
        s.overlay = Overlay::None;
        editor::focus_editor(info);
        Update::RefreshDom
    })
}

/// Links the sheet's selection to `url` (`None`: unlinks it); with nothing
/// selected, the address goes in at the caret as its own linked text.
fn apply_link(s: &mut AppState, info: &mut CallbackInfo, url: Option<String>) {
    let Overlay::Link { spans, .. } = s.overlay.clone() else {
        return;
    };
    let _ = editor::link(s, info, &spans, url);
}

/// The sheet's main button (or Enter in its field).
fn sheet_ok(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) -> Update {
    match s.overlay.clone() {
        Overlay::NewNotebook { name, .. } => match model::clean_notebook_path(&name) {
            Ok(path) => {
                s.library.notebooks.insert(path.clone());
                let mut so_far = String::new();
                for segment in path.split('/') {
                    if !so_far.is_empty() {
                        so_far.push('/');
                    }
                    so_far.push_str(segment);
                    s.nav.expanded.insert(so_far.clone());
                }
                s.overlay = Overlay::None;
                let job = Job::PutText {
                    key: model::marker_key(&path),
                    text: String::new(),
                };
                jobs::spawn(info, app, s, job);
                println!("AZNOTES_NOTEBOOK {path}");
                show_scope(info, app, s, Scope::Notebook(path));
                Update::RefreshDom
            }
            Err(e) => {
                s.overlay = Overlay::NewNotebook {
                    name,
                    error: e.to_string(),
                };
                Update::RefreshDom
            }
        },
        Overlay::Link { url, .. } => {
            let url = url.trim().to_string();
            apply_link(s, info, if url.is_empty() { None } else { Some(url) });
            s.overlay = Overlay::None;
            editor::focus_editor(info);
            Update::RefreshDom
        }
        Overlay::ConfirmDelete { id } => {
            s.overlay = Overlay::None;
            delete_forever(info, app, s, &id);
            Update::RefreshDom
        }
        Overlay::RenameNotebook { from, name, .. } => {
            match rename_notebook(info, app, s, &from, &name) {
                Ok(()) => s.overlay = Overlay::None,
                Err(why) => {
                    s.overlay = Overlay::RenameNotebook {
                        from,
                        name,
                        error: why.to_string(),
                    };
                }
            }
            Update::RefreshDom
        }
        Overlay::ConfirmTrashNotebook { path } => {
            s.overlay = Overlay::None;
            trash_notebook_now(info, app, s, &path);
            Update::RefreshDom
        }
        Overlay::None | Overlay::Palette => Update::DoNothing,
    }
}

// ==== The command palette ====

/// The palette's table: `(action, label, category, icon, shortcut)`, built
/// from the state alone (a run names a row of the same table).
pub(crate) fn palette_actions(s: &AppState) -> Vec<(Action, String, &'static str, &'static str, &'static str)> {
    let mut out = vec![
        (Action::NewPage, t("aznotes-new-page"), "aznotes-notes", "note_add", "Ctrl+N"),
        (Action::NewNotebook, t("aznotes-new-notebook"), "aznotes-notes", "create_new_folder", ""),
    ];
    if let Some(note) = s.open_note() {
        out.push((
            Action::Pin,
            t(if note.meta.pinned { "aznotes-unpin-note" } else { "aznotes-pin-note" }),
            "aznotes-palette-note",
            "push_pin",
            "Ctrl+Shift+P",
        ));
        out.push((Action::History, t("aznotes-version-history"), "aznotes-palette-note", "history", "Ctrl+Shift+H"));
        out.push((Action::ExportPdf, t("aznotes-export-pdf"), "aznotes-palette-note", "picture_as_pdf", ""));
        out.push((Action::ExportMarkdown, t("aznotes-export-markdown"), "aznotes-palette-note", "file_download", ""));
        out.push((Action::ExportText, t("aznotes-export-text"), "aznotes-palette-note", "description", ""));
        out.push((Action::Trash, t("aznotes-move-to-trash"), "aznotes-palette-note", "delete", ""));
        let here = note.home_notebook().to_string();
        for path in s.library.notebook_paths() {
            if path != here {
                out.push((Action::MoveTo(path.clone()), t_args("aznotes-palette-move-to", &[("path", Arg::from(path.as_str()))]), "aznotes-palette-move", "drive_file_move", ""));
            }
        }
    }
    // the notebook the sidebar shows: what a right click or a long press on its row offers
    if let Scope::Notebook(path) = &s.query.scope {
        let named = |key: &str| t_args(key, &[("path", Arg::from(path.as_str()))]);
        out.push((Action::NewNotebookIn(path.clone()), named("aznotes-palette-new-notebook-inside"), "aznotes-notes", "create_new_folder", ""));
        out.push((Action::RenameNotebook(path.clone()), named("aznotes-palette-rename-notebook"), "aznotes-notes", "drive_file_rename_outline", ""));
        out.push((Action::TrashNotebook(path.clone()), named("aznotes-palette-trash-notebook"), "aznotes-notes", "delete", ""));
    }
    out.push((Action::ShowScope(Scope::All), t("aznotes-palette-show-all"), "aznotes-palette-go", "notes", ""));
    out.push((Action::ShowScope(Scope::Pinned), t("aznotes-palette-show-pinned"), "aznotes-palette-go", "push_pin", ""));
    out.push((Action::ShowScope(Scope::Trash), t("aznotes-palette-show-trash"), "aznotes-palette-go", "delete", ""));
    for path in s.library.notebook_paths() {
        out.push((Action::ShowScope(Scope::Notebook(path.clone())), t_args("aznotes-palette-show", &[("what", Arg::from(path.as_str()))]), "aznotes-palette-go", "folder", ""));
    }
    for (tag, _) in s.library.tags() {
        out.push((Action::ShowScope(Scope::Tag(tag.clone())), t_args("aznotes-palette-show", &[("what", Arg::from(format!("#{tag}")))]), "aznotes-palette-go", "tag", ""));
    }
    out.push((Action::Settings, t("aznotes-settings"), "aznotes-palette-app", "settings", "Ctrl+,"));
    out.push((Action::Shortcuts, t("aznotes-palette-shortcuts"), "aznotes-palette-app", "keyboard", "F1"));
    out.push((Action::About, t("aznotes-about-aznotes"), "aznotes-palette-app", "info", ""));
    out.push((Action::SetTheme("flat"), t("aznotes-palette-theme-flat"), "aznotes-palette-app", "palette", ""));
    out.push((Action::SetTheme("flora"), t("aznotes-palette-theme-flora"), "aznotes-palette-app", "palette", ""));
    out.push((Action::SetMode("light"), t("aznotes-palette-mode-light"), "aznotes-palette-app", "light_mode", ""));
    out.push((Action::SetMode("dark"), t("aznotes-palette-mode-dark"), "aznotes-palette-app", "dark_mode", ""));
    out.push((Action::SetMode("system"), t("aznotes-palette-mode-system"), "aznotes-palette-app", "contrast", ""));
    // Jump to a note: the most recently edited first.
    let mut notes: Vec<&model::Note> = s.library.notes.iter().filter(|n| !n.is_trashed()).collect();
    notes.sort_by(|a, b| b.meta.modified.cmp(&a.meta.modified));
    for note in notes.into_iter().take(500) {
        out.push((Action::Open(note.id.clone()), note.display_title().to_string(), "aznotes-open", "description", ""));
    }
    out
}

fn palette_dom(s: &AppState, app: &RefAny) -> Dom {
    let commands: Vec<ShellPaletteCommand> = palette_actions(s)
        .into_iter()
        .map(|(_, name, category, icon, shortcut)| {
            let mut c = ShellPaletteCommand::create(name).with_category(label(category)).with_icon(icon);
            if !shortcut.is_empty() {
                c = c.with_shortcut(shortcut);
            }
            c
        })
        .collect();
    ShellCommandPalette::create()
        .with_commands(commands)
        .with_query(s.palette_query.as_str())
        .with_placeholder(label("aznotes-open-note-move-run"))
        .with_open(true)
        .with_on_query(app.clone(), on_palette_query as ShellCommandPaletteOnQueryCallbackType)
        .with_on_run(app.clone(), on_palette_run as ShellCommandPaletteOnRunCallbackType)
        .with_on_close(app.clone(), on_palette_close as ButtonOnClickCallbackType)
        .dom()
}

extern "C" fn on_palette_query(mut data: RefAny, mut info: CallbackInfo, query: AzString) -> Update {
    let query = query.as_str().to_string();
    with_state(&mut data, &mut info, |s, _, _| {
        s.palette_query = query;
        Update::RefreshDom
    })
}

extern "C" fn on_palette_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        s.overlay = Overlay::None;
        Update::RefreshDom
    })
}

extern "C" fn on_palette_run(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    // The palette closes, then the command runs (an export renders with the state let go).
    let chosen = match data.downcast_mut::<AppState>() {
        Some(mut s) => {
            let chosen = palette_actions(&s).into_iter().nth(index);
            if let Some((_, name, ..)) = &chosen {
                println!("AZNOTES_RUN {name}");
                s.overlay = Overlay::None;
                s.palette_query.clear();
            }
            chosen
        }
        None => None,
    };
    match chosen {
        Some((action, ..)) => actions::run(&mut data, &mut info, action),
        None => Update::DoNothing,
    }
}

/// Applies the app theme / mode and keeps it in the settings.
pub(crate) fn set_look(info: &mut CallbackInfo, _app: &RefAny, s: &mut AppState, theme: Option<&str>, mode: Option<&str>) {
    {
        let mut kit_ref = s.kit.clone();
        let Some(mut k) = kit_ref.downcast_mut::<kit::Kit>() else {
            return;
        };
        if let Some(theme) = theme.and_then(Theme::parse) {
            k.settings.theme = theme;
            k.args.theme = None;
            info.set_theme(theme.name());
        }
        if let Some(mode) = mode.and_then(ModePref::parse) {
            k.settings.mode = mode;
            k.args.mode = None;
            info.set_mode(match mode {
                ModePref::Light => OptionDarkLightMode::Some(DarkLightMode::Light),
                ModePref::Dark => OptionDarkLightMode::Some(DarkLightMode::Dark),
                ModePref::System => OptionDarkLightMode::None,
            });
        }
    }
    kit::save_settings(&s.kit, info);
}

/// Writes AzNotes' values into the kit's settings file (on a Thread).
pub(crate) fn save_settings(info: &mut CallbackInfo, _app: &RefAny, s: &mut AppState) {
    for (key, value) in s.settings.values() {
        kit::set_value(&s.kit, info, key, &value);
    }
}

/// Which setting a segmented control sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    TextSize,
    Autosave,
    Versions,
}

/// The payload of a setting's control.
struct SettingRef {
    app: RefAny,
    setting: Setting,
}

const AUTOSAVE_MS: [u64; 3] = [500, 2000, 5000];

const VERSION_MINUTES: [u64; 4] = [0, 5, 15, 60];

/// A segmented control for `setting`.
fn choice(app: &RefAny, setting: Setting, labels: &[&str], selected: usize, id: AzString) -> Dom {
    Segmented::create(strs(labels))
        .with_selected_index(selected)
        .with_on_change(
            RefAny::new(SettingRef {
                app: app.clone(),
                setting,
            }),
            on_setting as SegmentedOnChangeCallbackType,
        )
        .dom()
        .with_id(id)
}

/// A paragraph of a settings section.
fn info_text(text: &str, look: &Look) -> Dom {
    text_line(text, &format!("font-size: 13px; color: {}; margin-bottom: 6px;", look.text))
}

/// AzNotes' own sections of the settings page (the kit adds Appearance,
/// Data, Shortcuts and About): Editor (category 0), Storage (category 1).
fn app_sections(s: &AppState, app: &RefAny, look: &Look) -> Vec<AppSection> {
    let section = |category: usize, title: &str, content: Dom| AppSection {
        category,
        title: title.to_string(),
        content,
    };
    let folder = s.root.join(model::APP_FOLDER);
    vec![
        section(
            0,
            "aznotes-text-size",
            choice(
                app,
                Setting::TextSize,
                &["aznotes-text-small", "aznotes-text-medium", "aznotes-text-large"],
                TextSize::ALL.iter().position(|t| *t == s.settings.text_size).unwrap_or(1),
                ids::SETTING_TEXT_SIZE,
            ),
        ),
        section(
            0,
            "aznotes-save-after",
            choice(
                app,
                Setting::Autosave,
                &["0.5 s", "2 s", "5 s"],
                AUTOSAVE_MS.iter().position(|m| *m == s.settings.autosave_ms).unwrap_or(0),
                ids::SETTING_AUTOSAVE,
            ),
        ),
        section(
            0,
            "aznotes-keep-version",
            choice(
                app,
                Setting::Versions,
                &["aznotes-every-save", "aznotes-every-5-minutes", "aznotes-every-15-minutes", "aznotes-every-hour"],
                VERSION_MINUTES
                    .iter()
                    .position(|m| *m == s.settings.version_minutes)
                    .unwrap_or(1),
                ids::SETTING_VERSIONS,
            ),
        ),
        section(
            0,
            "aznotes-markdown-shortcuts",
            info_text("aznotes-type-1-at-start",
                look,
            ),
        ),
        section(
            1,
            "aznotes-files",
            Dom::create_div()
                .with_css("display: flex; flex-direction: column;")
                .with_child(
                    info_text(&t_args("aznotes-notes-folder", &[("folder", Arg::from(folder.display().to_string()))]), look)
                        .with_id(ids::SETTING_FOLDER),
                )
                .with_child(info_text(
                    "aznotes-every-note-file",
                    look,
                ))
                .with_child(
                    Button::create(label("aznotes-read-folder-again"))
                        .with_icon("refresh")
                        .with_on_click(app.clone(), on_reload as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::SETTING_RELOAD),
                ),
        ),
    ]
}

/// The settings page: azul-appkit's (Outlook's Options dialog), AzNotes' categories first.
fn settings_screen(s: &AppState, app: &RefAny, look: &Look) -> Dom {
    Dom::create_div()
        .with_id(ids::SETTINGS)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(kit::settings_page_with_reload(
            &s.kit,
            app_sections(s, app, look),
            app,
            reload_settings,
        ))
}

/// Cancel on the settings page put the settings back: AzNotes' copy of its values follows.
fn reload_settings(app: &mut RefAny, _info: &mut CallbackInfo, settings: &AppSettings) {
    let read = crate::Settings::from_values(|key| settings.get(key).map(str::to_string));
    if let Some(mut s) = app.downcast_mut::<AppState>() {
        s.settings = read;
    };
}

extern "C" fn on_setting(mut data: RefAny, mut info: CallbackInfo, control: SegmentedState) -> Update {
    let (mut app, setting) = match data.downcast_ref::<SettingRef>() {
        Some(r) => (r.app.clone(), r.setting),
        None => return Update::DoNothing,
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let i = control.selected_index;
    match setting {
        Setting::TextSize => s.settings.text_size = TextSize::ALL.get(i).copied().unwrap_or_default(),
        Setting::Autosave => s.settings.autosave_ms = AUTOSAVE_MS.get(i).copied().unwrap_or(500),
        Setting::Versions => s.settings.version_minutes = VERSION_MINUTES.get(i).copied().unwrap_or(5),
    }
    save_settings(&mut info, &handle, s);
    Update::RefreshDom
}

extern "C" fn on_reload(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, info, app| {
        let known = s
            .library
            .notes
            .iter()
            .filter(|n| !n.saved.is_empty())
            .map(|n| (n.key(), n.file_modified))
            .collect();
        jobs::spawn(info, app, s, Job::Rescan { known });
        Update::DoNothing
    })
}

/// Back from the history to the notes.
extern "C" fn on_back_to_notes(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        s.screen = Screen::Notes;
        s.history = None;
        println!("AZNOTES_SCREEN notes");
        Update::RefreshDom
    })
}

// ==== About ====

/// The About box: azul's standard AboutDialog in a Modal (open while
/// `about_open`).
fn about_modal(s: &AppState, app: &RefAny) -> Dom {
    let counts = s.library.counts();
    let about = AboutDialog::create("AzNotes", format!("Version {}", crate::ABOUT.version))
        .with_icon("sticky_note_2")
        .with_description(t_args(
            "aznotes-about-counts",
            &[
                (
                    "summary",
                    Arg::from(azul_appkit::l10n::app_word(crate::ABOUT.name, "about-summary", crate::ABOUT.summary)),
                ),
                ("notes", Arg::from(counts.all)),
                ("notebooks", Arg::from(s.library.notebook_paths().len())),
                ("pinned", Arg::from(counts.pinned)),
                ("trash", Arg::from(counts.trash)),
            ],
        ))
        .with_copyright("Copyright 2026 the azul contributors")
        .with_credit("azul", "MIT")
        .with_on_event(app.clone(), on_about as StandardDialogOnEventCallbackType)
        .dom()
        .with_id(ids::ABOUT);
    Modal::create(about)
        .with_title(label("aznotes-about-aznotes"))
        .with_open(s.about_open)
        .with_on_close(app.clone(), on_about_close)
        .dom()
}

extern "C" fn on_about(mut data: RefAny, mut info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        s.about_open = false;
        Update::RefreshDom
    })
}

extern "C" fn on_about_close(mut data: RefAny, mut info: CallbackInfo, _state: ModalState) -> Update {
    with_state(&mut data, &mut info, |s, _, _| {
        s.about_open = false;
        Update::RefreshDom
    })
}

// ==== Version history ====

/// Shows the open note's versions (the newest first).
pub fn show_history(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    let Some(id) = s.open.clone() else {
        return;
    };
    // The note as it is now becomes a version too, once saved.
    if s.open_note().is_some_and(|n| n.dirty) {
        jobs::save_note(info, app, s, &id, true);
    }
    s.history = Some(HistoryView {
        id: id.clone(),
        loading: true,
        ..HistoryView::default()
    });
    s.screen = Screen::History;
    s.overlay = Overlay::None;
    println!("AZNOTES_SCREEN history");
    jobs::spawn(info, app, s, Job::History { id });
}

/// The payload of a version row.
struct VersionRef {
    app: RefAny,
    index: usize,
}

fn history_screen(s: &AppState, app: &RefAny, look: &Look) -> Dom {
    let (Some(view), Some(note)) = (s.history.as_ref(), s.open_note()) else {
        return ShellEmptyState::create(label("aznotes-no-note-open"))
            .with_icon("history")
            .with_action_label(label("aznotes-back-notes"))
            .with_on_action(app.clone(), on_back_to_notes as ButtonOnClickCallbackType)
            .dom();
    };
    let offset = AppState::utc_offset();
    // a phone's window is one column: the versions above the version, the header's buttons wrap
    let phone = ui_frame::phone_now(s);
    let header = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 6px; padding: 6px 12px; flex-shrink: 0;")
        .with_child(
            Button::create(label("aznotes-back-note"))
                .with_icon("arrow_back")
                .with_on_click(app.clone(), on_back_to_notes as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::HISTORY_BACK),
        )
        .with_child(text_line(
            &t_args("aznotes-history-of", &[("title", Arg::from(note.display_title()))]),
            "flex-grow: 1; min-width: 8rem; font-size: 15px; font-weight: bold; margin-left: 12px;",
        ))
        .with_child(
            Button::create(label("aznotes-restore-version"))
                .with_icon("restore")
                .with_button_type(ButtonType::Primary)
                .with_on_click(app.clone(), on_restore_version as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::HISTORY_RESTORE),
        );

    // The versions, newest first.
    let mut list = Dom::create_div().with_id(ids::HISTORY_VERSIONS).with_css(if phone {
        format!(
            "display: flex; flex-direction: column; width: 100%; max-height: 12rem; flex-shrink: 0; overflow-y: auto; \
             border-bottom: 1px solid {}; padding: 6px; box-sizing: border-box;",
            look.line
        )
    } else {
        format!(
            "display: flex; flex-direction: column; width: 240px; flex-shrink: 0; overflow-y: auto; \
             border-right: 1px solid {}; padding: 6px;",
            look.line
        )
    });
    if view.loading {
        list.add_child(text_line("aznotes-loading-versions", "font-size: 13px; padding: 6px;"));
    } else if view.versions.is_empty() {
        list.add_child(text_line("aznotes-no-versions-yet-aznotes",
            &format!("font-size: 13px; padding: 6px; color: {};", look.muted),
        ));
    }
    for (index, (_, time)) in view.versions.iter().enumerate() {
        let selected = view.selected == Some(index);
        let mut row = Button::create(model::long_date(*time, offset)).with_on_click(
            RefAny::new(VersionRef {
                app: app.clone(),
                index,
            }),
            on_version_click as ButtonOnClickCallbackType,
        );
        if selected {
            row = row.with_button_type(ButtonType::Primary);
        }
        list.add_child(
            row.dom()
                .with_id(format!("{}{index}", ids::VERSION_PREFIX))
                .with_css("margin-bottom: 4px;"),
        );
    }

    // The selected version, then what changed from it to now.
    let mut detail = Dom::create_div().with_id(ids::HISTORY_DETAIL).with_css(format!(
        "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; overflow-y: auto; \
         padding: 12px 24px; background: {}; color: {};",
        look.paper, look.text
    ));
    if !view.error.is_empty() {
        detail.add_child(text_line(&view.error, &format!("color: {}; font-size: 13px;", look.error)));
    }
    match &view.text {
        None => detail.add_child(text_line(
            if view.selected.is_some() {
                "aznotes-loading-version"
            } else {
                "aznotes-choose-version"
            },
            &format!("font-size: 13px; color: {};", look.muted),
        )),
        Some(text) => {
            let (meta, doc) = crate::markdown::parse_note(text, 0);
            let title = if meta.title.trim().is_empty() {
                model::UNTITLED
            } else {
                meta.title.as_str()
            };
            detail.add_child(
                editor::print_dom(s, note, &doc, title, s.settings.text_size.px_for(look.flora), look.flora)
                    .with_id(ids::HISTORY_VERSION),
            );
            let then = doc.to_markdown();
            let now = note.doc.to_markdown();
            if let Some(diff) = model::line_diff(then.as_str(), now.as_str()) {
                let mut changes = Dom::create_div().with_id(ids::HISTORY_CHANGES).with_css(format!(
                    "display: flex; flex-direction: column; margin-top: 18px; padding-top: 8px; \
                     border-top: 1px solid {}; font-family: monospace; font-size: 12px;",
                    look.line
                ));
                // The heading over the (monospace) diff, in the theme's hand.
                changes.add_child(text_line("aznotes-changes-from-version-now",
                    &format!(
                        "font-family: {}; font-weight: bold; margin-bottom: 6px;",
                        look::paper_font(look.flora)
                    ),
                ));
                let changed = diff.iter().filter(|(c, _)| *c != model::Change::Kept).count();
                if changed == 0 {
                    changes.add_child(text_line("aznotes-no-changes", ""));
                }
                for (change, line) in diff {
                    let (mark, colour) = match change {
                        model::Change::Kept => continue,
                        model::Change::Removed => ("- ", look.error),
                        model::Change::Added => ("+ ", look.accent),
                    };
                    changes.add_child(
                        Dom::create_p_with_text(format!("{mark}{line}"))
                            .with_css(format!("margin: 0px; white-space: pre-wrap; color: {colour};")),
                    );
                }
                detail.add_child(changes);
            }
        }
    }
    Dom::create_div()
        .with_id(ids::HISTORY)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(header)
        .with_child(
            Dom::create_div()
                .with_css(if phone {
                    "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;"
                } else {
                    "display: flex; flex-direction: row; flex-grow: 1; min-height: 0px;"
                })
                .with_child(list)
                .with_child(detail),
        )
}

extern "C" fn on_version_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let (mut app, index) = match data.downcast_ref::<VersionRef>() {
        Some(r) => (r.app.clone(), r.index),
        None => return Update::DoNothing,
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(view) = s.history.as_mut() else {
        return Update::DoNothing;
    };
    let Some((key, _)) = view.versions.get(index).cloned() else {
        return Update::DoNothing;
    };
    view.selected = Some(index);
    view.text = None;
    view.error.clear();
    let id = view.id.clone();
    jobs::spawn(&mut info, &handle, s, Job::Version { id, key });
    Update::RefreshDom
}

/// Restores the selected version: the note as it is now is kept as a
/// version first, then the version's title, tags and text become the
/// note's (saved, with the editor's content replaced).
extern "C" fn on_restore_version(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |s, info, app| {
        let Some(text) = s.history.as_ref().and_then(|h| h.text.clone()) else {
            return Update::DoNothing;
        };
        let Some(id) = s.open.clone() else {
            return Update::DoNothing;
        };
        let now = azul_storage::time::now_unix();
        if let Some(current) = s.library.get(&id).filter(|n| !n.saved.is_empty()) {
            let job = Job::PutText {
                key: model::history_key(&id, now),
                text: current.saved.clone(),
            };
            jobs::spawn(info, app, s, job);
        }
        let (meta, doc) = crate::markdown::parse_note(&text, now);
        if let Some(host) = editor::host_node(info, editor::root_dom()) {
            info.reset_editor_content(host, false);
        }
        s.editor = editor::state_for(&doc);
        if let Some(note) = s.library.get_mut(&id) {
            note.meta.title = meta.title;
            note.meta.tags = meta.tags;
            note.meta.pinned = meta.pinned;
            note.doc = doc;
            note.touch(now + 1);
            note.refresh();
        }
        s.screen = Screen::Notes;
        s.history = None;
        println!("AZNOTES_RESTORED {id}");
        jobs::save_note(info, app, s, &id, false);
        Update::RefreshDom
    })
}
