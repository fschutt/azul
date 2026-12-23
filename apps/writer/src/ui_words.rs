//! The word count pane: what the `220W` behind line 1 of the band opens. It is azul's `Preview`, a split at the right of the text on a
//! desktop and a pane at the bottom on a phone (the widget decides by the frame's form): the words, the characters, the paragraphs and
//! the pages of the shown document, then the button of the spelling. The app owns whether it is open (`AppState::words_open`) and where the
//! person left its size (`AppState::words_size`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, PreviewOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Button, Preview, PreviewEvent, PreviewEventKind},
};
use azul_appkit::l10n::{label, t};

use crate::{
    app::{command, AppState, Command},
    commands::on_command,
    ids,
    model::DocumentModel,
};

/// What the pane counts in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub words: usize,
    pub characters: usize,
    pub paragraphs: usize,
    pub pages: usize,
}

/// The counts of `doc`: a paragraph is a block with text in it.
#[must_use]
pub(crate) fn counts(doc: &DocumentModel) -> Counts {
    let blocks = doc.doc().blocks.as_slice();
    Counts {
        words: doc.word_count(),
        characters: blocks.iter().map(|b| b.get_text().as_str().chars().count()).sum(),
        paragraphs: blocks.iter().filter(|b| !b.get_text().as_str().trim().is_empty()).count(),
        pages: doc.pages.starts_for(doc.doc().block_count()).len().max(1),
    }
}

/// The pane while it is open and a document is shown; `None` otherwise.
#[must_use]
pub(crate) fn pane(st: &AppState, app: &RefAny) -> Option<Preview> {
    if !st.words_open {
        return None;
    }
    let c = counts(st.doc()?);
    // the pane never closes itself: the cross is the app's, the kit's bare cross of every drawer
    let close = azul_appkit::drawer::close_button("azwriter-close", app.clone(), on_close as ButtonOnClickCallbackType, st.phone)
        .with_id(ids::WORDS_CLOSE);
    let mut content = Dom::create_div().with_css("display: flex; flex-direction: column; padding: 8px 16px 16px 16px;");
    for (key, value) in [
        ("azwriter-words-words", c.words),
        ("azwriter-words-characters", c.characters),
        ("azwriter-words-paragraphs", c.paragraphs),
        ("azwriter-words-pages", c.pages),
    ] {
        content.add_child(row(&t(key), &value.to_string()));
    }
    content.add_child(
        Button::create(label("spell-title"))
            .with_icon(AzString::from("spellcheck"))
            .with_on_click(command(app, Command::Spelling), on_command as ButtonOnClickCallbackType)
            .dom()
            .with_css("margin-top: 16px; align-self: flex-start;"),
    );
    Some(
        Preview::create(Dom::create_div(), content)
            .with_title(label("azwriter-word-count-button"))
            .with_header_end(close)
            .with_dom_id(ids::WORDS_PANE)
            .with_size(st.words_size)
            .with_open(true)
            .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType),
    )
}

/// One count: its name at the left, the number at the right.
fn row(name: &str, value: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: space-between; padding: 6px 0px; border-bottom: 1px solid system:separator;")
        .with_child(Dom::create_p_with_text(AzString::from(name)).with_css("margin: 0px; color: system:secondary-text;"))
        .with_child(Dom::create_p_with_text(AzString::from(value)).with_css("margin: 0px; color: system:text; font-variant-numeric: lining-nums tabular-nums;"))
}

extern "C" fn on_close(mut data: RefAny, _info: CallbackInfo) -> Update {
    match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            st.words_open = false;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

/// The pane was dragged or let go: its size is kept (the pane owns nothing).
extern "C" fn on_preview(mut data: RefAny, _info: CallbackInfo, event: PreviewEvent) -> Update {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    // the foot row "Collapse" closes the pane as its cross does
    if event.kind == PreviewEventKind::Collapsed {
        st.words_open = false;
        return Update::RefreshDom;
    }
    st.words_size = event.size;
    Update::DoNothing
}

#[cfg(test)]
#[path = "ui_words_test.rs"]
mod ui_words_test;
