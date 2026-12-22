//! The File pages, inside the frame (`azul_appkit::pages_view`): FILE is the selected pill, the strip and the gold line stay. Info (the shown document: title, words, pages,
//! where its file is; Save, Export, Delete), New (a blank document, an
//! import), Open (the documents in the data tree, with the blank document and the
//! import beside them), Save, Export (PDF and Markdown into the data tree's exports), Close.
//! The `...` of the File tab's location opens Info; the sidebar's "New or open" row and the
//! location's "Documents" crumb open Open.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    str::String as AzString,
    widgets::{Button, ButtonType},
};
use azul_appkit::pages_view::{found_pages, pages_view, Page, SETTINGS_TERMS};

use crate::{
    app::{command, AppState, BackstagePage, Command, Screen},
    commands::on_command,
    ids, storage,
};

/// A key of the resources said, or words as they are (a document's title).
fn s(text: &str) -> AzString {
    azul_appkit::l10n::label(text)
}

fn button(app: &RefAny, id: AzString, label: &str, cmd: Command) -> Dom {
    Button::create(s(label))
        .with_on_click(command(app, cmd), on_command as ButtonOnClickCallbackType)
        .dom()
        .with_id(id)
}

fn primary(app: &RefAny, id: AzString, label: &str, cmd: Command) -> Dom {
    Button::create(s(label))
        .with_button_type(ButtonType::Primary)
        .with_on_click(command(app, cmd), on_command as ButtonOnClickCallbackType)
        .dom()
        .with_id(id)
}

fn heading(text: &str) -> Dom {
    Dom::create_h2_with_text(s(text))
        .with_css("margin: 0px 0px 16px 0px; font-size: 26px; font-weight: normal;")
}

fn line(text: &str) -> Dom {
    Dom::create_p_with_text(s(text)).with_css("margin: 0px 0px 8px 0px; font-size: 13px;")
}

fn buttons(children: Vec<Dom>) -> Dom {
    let mut row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; margin-top: 12px;");
    for child in children {
        row.add_child(Dom::create_div().with_css("margin-right: 8px; margin-bottom: 8px;").with_child(child));
    }
    row
}

fn pane(children: Vec<Dom>) -> Dom {
    let mut pane = Dom::create_div().with_css(
        "display: flex; flex-direction: column; flex-grow: 1; padding: 0px;",
    );
    for child in children {
        pane.add_child(child);
    }
    pane
}

/// Where the open document's file is, as the user reads it.
fn file_line(st: &AppState) -> String {
    match st.doc() {
        Some(doc) => azul_appkit::l10n::t_args(
            "azwriter-file",
            &[(
                "path",
                azul_appkit::l10n::Arg::from(
                    azul_appkit::data::local_path(&st.data_root, &doc.key()).display().to_string(),
                ),
            )],
        ),
        None => azul_appkit::l10n::t("azwriter-no-doc-open"),
    }
}

fn info_page(app: &RefAny, st: &AppState) -> Dom {
    let Some(doc) = st.doc() else {
        return pane(vec![
            heading("azwriter-page-info"),
            line("azwriter-no-doc-open"),
            buttons(vec![primary(app, ids::NEW_DOC, "azwriter-blank-document", Command::NewDocument)]),
        ]);
    };
    let pages = doc.pages.starts_for(doc.doc().block_count()).len();
    pane(vec![
        heading(&doc.shown_title()),
        line(&azul_appkit::l10n::t_args(
            if doc.is_dirty() { "azwriter-info-counts-unsaved" } else { "azwriter-info-counts" },
            &[
                ("words", azul_appkit::l10n::Arg::from(doc.word_count())),
                ("pages", azul_appkit::l10n::Arg::from(pages)),
            ],
        )),
        line(&file_line(st)),
        buttons(vec![
            primary(app, ids::SAVE, "azwriter-page-save", Command::Save),
            button(app, ids::EXPORT_PDF, "azwriter-export-pdf", Command::ExportPdf),
            button(app, ids::DELETE, "azwriter-delete", Command::DeleteDocument),
        ]),
    ])
}

fn new_page(app: &RefAny) -> Dom {
    pane(vec![
        heading("azwriter-page-new"),
        line("azwriter-new-what"),
        buttons(vec![
            primary(app, ids::NEW_DOC, "azwriter-blank-document", Command::NewDocument),
            button(app, ids::IMPORT, "azwriter-import-file", Command::Import),
        ]),
    ])
}

fn open_page(app: &RefAny, st: &AppState) -> Dom {
    let mut list = Dom::create_div()
        .with_id(ids::DOC_LIST)
        .with_css("display: flex; flex-direction: column; margin-top: 8px;");
    if st.listed && st.docs.is_empty() {
        list.add_child(line("azwriter-no-documents"));
    }
    for (i, entry) in st.docs.iter().enumerate() {
        let label = azul_appkit::l10n::t_args(
            "azwriter-doc-row",
            &[
                ("title", azul_appkit::l10n::Arg::from(entry.title.as_str())),
                ("words", azul_appkit::l10n::Arg::from(entry.words)),
            ],
        );
        list.add_child(
            Dom::create_div()
                .with_css("margin-bottom: 6px;")
                .with_child(button(
                    app,
                    s(&format!("{}{i}", ids::OPEN_ROW)),
                    &label,
                    Command::OpenDocument(i),
                )),
        );
    }
    pane(vec![
        heading("azwriter-page-open"),
        buttons(vec![
            primary(app, ids::NEW_DOC, "azwriter-blank-document", Command::NewDocument),
            button(app, ids::IMPORT, "azwriter-import-file", Command::Import),
        ]),
        line(&azul_appkit::l10n::t_args(
            "azwriter-your-documents",
            &[(
                "folder",
                azul_appkit::l10n::Arg::from(
                    azul_appkit::data::local_path(&st.data_root, storage::APP_FOLDER).display().to_string(),
                ),
            )],
        )),
        list,
    ])
}

fn save_page(app: &RefAny, st: &AppState) -> Dom {
    pane(vec![
        heading("azwriter-page-save"),
        line("azwriter-save-what"),
        line(&file_line(st)),
        buttons(vec![primary(app, ids::SAVE, "azwriter-page-save", Command::Save)]),
    ])
}

fn export_page(app: &RefAny, st: &AppState) -> Dom {
    let folder = azul_appkit::data::local_path(
        &st.data_root,
        &azul_appkit::data::app_key(storage::APP_FOLDER, "exports"),
    );
    pane(vec![
        heading("azwriter-page-export"),
        line("azwriter-export-what"),
        line(&azul_appkit::l10n::t_args(
            "azwriter-exports-go-to",
            &[("folder", azul_appkit::l10n::Arg::from(folder.display().to_string()))],
        )),
        buttons(vec![
            primary(app, ids::EXPORT_PDF, "azwriter-export-pdf", Command::ExportPdf),
            button(app, ids::EXPORT_DOCX, "azwriter-export-word", Command::ExportWord),
            button(app, ids::SAVE_COPY_DOCX, "azwriter-save-copy-word", Command::SaveCopyWord),
            button(app, ids::EXPORT_MD, "azwriter-export-markdown", Command::ExportMarkdown),
        ]),
    ])
}

/// Whether the File and settings pages are the body of the frame: the backstage was asked for or the settings are open.
#[must_use]
pub fn shown(st: &AppState) -> bool {
    st.screen == Screen::Backstage || azul_appkit::ui::settings_open(&st.kit)
}

/// The page that a click on the Close row runs: the shown document closes.
fn close_page(app: &RefAny) -> Dom {
    pane(vec![buttons(vec![button(app, ids::CLOSE_DOCUMENT, "azwriter-close-document", Command::OpenBackstage(BackstagePage::Close))])])
}

/// The File and settings pages for the app's state, as the body of the frame: Info, New, Open, Save, Export, Settings, then Close.
#[must_use]
pub fn backstage(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let settings_open = azul_appkit::ui::settings_open(&st.kit);
    let page = |p: BackstagePage, icon: &str, content: Dom| {
        Page::create(p.label(), icon, content, command(app, Command::OpenBackstage(p)), on_command as ButtonOnClickCallbackType)
    };
    // the settings' own page is built only where it shows: it is the kit's, and it reads the kit's snapshot of the settings
    let settings = if settings_open {
        azul_appkit::ui::settings_page(&st.kit, Vec::new())
    } else {
        pane(vec![buttons(vec![button(app, ids::OPEN_SETTINGS, "azwriter-settings", Command::Settings)])])
    };
    let pages = vec![
        page(BackstagePage::Info, "info", info_page(app, st)),
        page(BackstagePage::New, "note_add", new_page(app)),
        page(BackstagePage::Open, "folder_open", open_page(app, st)),
        page(BackstagePage::Save, "save", save_page(app, st)),
        page(BackstagePage::Export, "ios_share", export_page(app, st)),
        Page::create("azwriter-settings", "settings", settings, command(app, Command::Settings), on_command as ButtonOnClickCallbackType)
            .with_terms(SETTINGS_TERMS),
        page(BackstagePage::Close, "close", close_page(app)).with_gap_before(),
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
