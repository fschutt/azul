//! The page: the main view of the window and ALL of it. AzNotes is a writing app, so the body holds no
//! list and no Preview - the notes' list is the sidebar's pages section - and the text flows like a
//! mobile Markdown editor on `azul_appkit::flow`'s canvas (the one AzWriter shares): the page's first
//! line is its title, the column of text is at most as wide as the flow's measure, centered on a wide
//! window and the whole width of a phone, with the margins of the form factor.
//!
//! A page in the Trash has a banner over it (Restore, Delete forever). With no page open the body says
//! so and offers a new one; before the library is read it says it is loading.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    prelude::*,
    shells::ShellEmptyState,
    widgets::{Button, ButtonType},
};
use azul_appkit::{
    flow::{self, FlowOptions, FlowPaper},
    l10n::{label, t},
};

use crate::{
    actions::{action_ref, on_action, Action},
    editor, ids,
    look::Look,
    model::Note,
    ui_frame, AppState,
};

/// What the canvas needs for `note`: the scroller's id, the plain page (the page IS the window), a
/// phone's margins, the placeholder of a blank page. The text never takes the keyboard by itself (a
/// tap does; a desktop's new page and the palette focus it explicitly): opening a page from the
/// sidebar must not raise a phone's keyboard, nor steal the focus from the search field.
#[must_use]
pub(crate) fn options(note: &Note, phone: bool) -> FlowOptions {
    FlowOptions {
        dom_id: ids::NOTE_SCROLL.as_str().to_string(),
        paper: FlowPaper::Plain,
        phone,
        // the editing host has 14 px of its own at each side
        margin: if phone { 6.0 } else { 0.0 },
        blank: note.doc.is_blank(),
        placeholder: t("aznotes-page-placeholder"),
        autofocus: false,
        ..FlowOptions::default()
    }
}

/// The page's body: the trash banner and the text, or what stands in for them.
pub(crate) fn body(s: &AppState, app: &RefAny, look: &Look) -> Dom {
    if !s.loaded {
        return ShellEmptyState::create(label("aznotes-loading-notes"))
            .with_icon("hourglass_empty")
            .with_detail(s.root.display().to_string())
            .dom();
    }
    let Some(note) = s.open_note() else {
        // an empty library has nothing to open: the page to start is all there is
        let none = s.library.counts().all == 0;
        return ShellEmptyState::create(label(if none { "aznotes-no-notes" } else { "aznotes-no-note-open" }))
            .with_icon("description")
            .with_action_label(label("aznotes-new-page"))
            .with_on_action(action_ref(app, Action::NewPage), on_action as ButtonOnClickCallbackType)
            .dom();
    };
    let mut pane = Dom::create_div()
        .with_id(ids::EDITOR_PANE)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;");
    if note.is_trashed() {
        pane.add_child(trash_banner(app, look));
    }
    // The text, scrolling: a pan only scrolls it, a tap puts the caret where the finger lifted.
    let page = editor::editor_dom(s, app, note, look.flora);
    pane.add_child(flow::canvas(page, &options(note, ui_frame::phone_now(s))));
    pane
}

/// "This page is in the Trash", with the two ways out.
fn trash_banner(app: &RefAny, look: &Look) -> Dom {
    Dom::create_div()
        .with_id(ids::TRASH_BAR)
        .with_css(format!(
            "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 6px; padding: 6px 16px; \
             flex-shrink: 0; background: {};",
            look.code_bg
        ))
        .with_child(
            Dom::create_p_with_text(label("aznotes-note-trash")).with_css("margin: 0px; flex-grow: 1; font-size: 0.8125rem;"),
        )
        .with_child(
            Button::create(label("aznotes-restore"))
                .with_on_click(action_ref(app, Action::Restore), on_action as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::RESTORE_NOTE),
        )
        .with_child(
            Button::create(label("aznotes-delete-forever"))
                .with_button_type(ButtonType::Danger)
                .with_on_click(action_ref(app, Action::DeleteForever), on_action as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::DELETE_FOREVER),
        )
}

#[cfg(test)]
#[path = "ui_page_test.rs"]
mod ui_page_test;
