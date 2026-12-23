//! The File pages, inside the frame (`azul_appkit::pages_view`): FILE is the selected pill, the strip and the gold line stay. Info (the shown document: title, words, pages,
//! whether it is saved; Save, Delete), New (a blank document), Open (a file of any folder, the documents in the data tree), Save,
//! Export (PDF, Word and Markdown into the data tree's exports, a Word file anywhere), Close.
//! The `...` of the File tab's location opens Info; the sidebar's "New or open" row and the
//! location's "Documents" crumb open Open.

use std::path::{Path, PathBuf};

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, RefAny},
    dom::Dom,
    file::FilePath,
    str::String as AzString,
};
use azul_appkit::{
    file_pages::{self, actions, line, page, FileRow},
    l10n::{t_args, Arg},
    pages_view::{found_pages, pages_view, Page, SETTINGS_TERMS},
    ui::AppSection,
};

use crate::{
    app::{command, AppState, BackstagePage, Command, Screen},
    commands::on_command,
    ids,
    model::DocumentModel,
    storage,
};

/// A button of a page that runs `cmd`; `main` is what the page is for.
fn button(app: &RefAny, id: AzString, label: &str, main: bool, cmd: Command) -> Dom {
    file_pages::button(label, main, command(app, cmd), on_command as ButtonOnClickCallbackType).with_id(id)
}

/// A command of the app as a row of a page.
fn command_row(app: &RefAny, id: AzString, icon: &str, title: &str, cmd: Command) -> FileRow {
    FileRow::create(icon, title, command(app, cmd), on_command as ButtonOnClickCallbackType).with_id(id)
}

/// A page without a document: it says so and offers a blank one.
fn no_document(app: &RefAny) -> Dom {
    page(vec![
        line("azwriter-no-doc-open"),
        actions(vec![button(app, ids::NEW_DOC, "azwriter-blank-document", true, Command::NewDocument)]),
    ])
}

/// Whether the document has changes its file does not.
fn saved_line(doc: &DocumentModel) -> Dom {
    line(if doc.is_dirty() { file_pages::CHANGED_KEY } else { file_pages::SAVED_KEY })
}

fn info_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(doc) = st.doc() else {
        return no_document(app);
    };
    let pages = doc.pages.starts_for(doc.doc().block_count()).len();
    page(vec![
        file_pages::title(&doc.shown_title()),
        line(&t_args("azwriter-info-counts", &[("words", Arg::from(doc.word_count())), ("pages", Arg::from(pages))])),
        saved_line(doc),
        actions(vec![
            button(app, ids::SAVE, "azwriter-page-save", true, Command::Save),
            button(app, ids::DELETE, "azwriter-delete", false, Command::DeleteDocument),
        ]),
    ])
}

fn new_page(app: &RefAny) -> Dom {
    page(vec![actions(vec![button(app, ids::NEW_DOC, "azwriter-blank-document", true, Command::NewDocument)])])
}

/// Open: a file of any folder (Markdown, Word, OpenDocument), then the documents of the data folder.
fn open_page(app: &RefAny, st: &AppState) -> Dom {
    let mut parts = vec![actions(vec![button(app, ids::IMPORT, file_pages::OPEN_FILE_KEY, true, Command::Import)])];
    if st.listed && st.docs.is_empty() {
        parts.push(line("azwriter-no-documents"));
    }
    if !st.docs.is_empty() {
        let row = |(i, entry): (usize, &storage::DocEntry)| {
            command_row(app, AzString::from(format!("{}{i}", ids::OPEN_ROW)), "description", &entry.title, Command::OpenDocument(i))
                .with_detail(&t_args("azwriter-doc-words", &[("words", Arg::from(entry.words))]))
        };
        parts.push(file_pages::rows(st.docs.iter().enumerate().map(row).collect()).with_id(ids::DOC_LIST));
    }
    page(parts)
}

fn save_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(doc) = st.doc() else {
        return no_document(app);
    };
    page(vec![saved_line(doc), actions(vec![button(app, ids::SAVE, "azwriter-page-save", true, Command::Save)])])
}

/// A folder as a page names it: what lies in the home folder starts with `~`.
fn folder_words(folder: &Path, home: Option<&Path>) -> String {
    match home.filter(|home| home.components().count() > 1).and_then(|home| folder.strip_prefix(home).ok()) {
        Some(inside) => Path::new("~").join(inside).display().to_string(),
        None => folder.display().to_string(),
    }
}

/// Export: a row for each format, into the exports folder the line under them names, and a Word file wherever the person wants it.
fn export_page(app: &RefAny, st: &AppState) -> Dom {
    if st.doc().is_none() {
        return no_document(app);
    }
    let folder = azul_appkit::data::local_path(&st.data_root, &azul_appkit::data::app_key(storage::APP_FOLDER, "exports"));
    let home = FilePath::get_home_dir().into_option().map(|dir| PathBuf::from(dir.inner.as_str()));
    page(vec![
        file_pages::rows(vec![
            command_row(app, ids::EXPORT_PDF, "picture_as_pdf", "azwriter-format-pdf", Command::ExportPdf),
            command_row(app, ids::EXPORT_DOCX, "description", "azwriter-format-word", Command::ExportWord),
            command_row(app, ids::EXPORT_MD, "notes", "azwriter-format-markdown", Command::ExportMarkdown),
        ]),
        Dom::create_div().with_css("height: 12px; flex-shrink: 0;"),
        line(&t_args("azwriter-exports-go-to", &[("folder", Arg::from(folder_words(&folder, home.as_deref())))])),
        actions(vec![button(app, ids::SAVE_COPY_DOCX, "azwriter-save-copy-word", false, Command::SaveCopyWord)]),
    ])
}

/// Cancel on the settings page may have put the language of the spelling back.
fn on_cancelled(app: &mut RefAny, info: &mut CallbackInfo, _settings: &azul_appkit::settings::AppSettings) {
    if let Some(st) = app.downcast_ref::<AppState>() {
        azul_appkit::spelling::refresh(&st.spelling, info);
    }
}

/// Whether the File and settings pages are the body of the frame: the backstage was asked for or the settings are open.
#[must_use]
pub fn shown(st: &AppState) -> bool {
    st.screen == Screen::Backstage || azul_appkit::ui::settings_open(&st.kit)
}

/// The page that a click on the Close row runs: the shown document closes.
fn close_page(app: &RefAny) -> Dom {
    page(vec![actions(vec![button(app, ids::CLOSE_DOCUMENT, "azwriter-close-document", true, Command::OpenBackstage(BackstagePage::Close))])])
}

/// The File and settings pages for the app's state, as the body of the frame: Info, New, Open, Save, Export, Settings, then Close.
#[must_use]
pub fn backstage(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let settings_open = azul_appkit::ui::settings_open(&st.kit);
    let of = |p: BackstagePage, icon: &str, content: Dom| {
        Page::create(p.label(), icon, content, command(app, Command::OpenBackstage(p)), on_command as ButtonOnClickCallbackType)
    };
    // the settings' own page is built only where it shows: it is the kit's, and it reads the kit's snapshot of the settings
    let settings = if settings_open {
        let spelling = AppSection { category: 0, title: String::from("spell-title"), content: azul_appkit::spelling::content(&st.spelling) };
        azul_appkit::ui::settings_page_with_reload(&st.kit, vec![spelling], app, on_cancelled)
    } else {
        page(vec![actions(vec![button(app, ids::OPEN_SETTINGS, "azwriter-settings", true, Command::Settings)])])
    };
    let pages = vec![
        of(BackstagePage::Info, "info", info_page(app, st)),
        of(BackstagePage::New, "note_add", new_page(app)),
        of(BackstagePage::Open, "folder_open", open_page(app, st)),
        of(BackstagePage::Save, "save", save_page(app, st)),
        of(BackstagePage::Export, "ios_share", export_page(app, st)),
        Page::create("azwriter-settings", "settings", settings, command(app, Command::Settings), on_command as ButtonOnClickCallbackType)
            .with_terms(SETTINGS_TERMS),
        of(BackstagePage::Close, "close", close_page(app)).with_gap_before(),
    ];
    let selected = if settings_open {
        SETTINGS_ROW
    } else {
        match st.backstage {
            BackstagePage::Close => 0,
            other => other.index(),
        }
    };
    // the band's search line finds pages by their names and the names of their settings
    let (pages, selected) = found_pages(pages, selected, azul_appkit::pages_view::needle_of(&st.bar, phone));
    pages_view(pages, selected, phone)
}

/// The row of the settings in the list: after Export.
const SETTINGS_ROW: usize = 5;

#[cfg(test)]
#[path = "backstage_test.rs"]
mod backstage_test;
