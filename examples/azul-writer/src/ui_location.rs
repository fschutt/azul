//! The band of the File tab, the same three rows as in the other document apps:
//!
//! - where the person is: "Page 1 of 2 · 220 words";
//! - the title of the document, big (a document's title is its first heading, so it is edited in the page);
//! - the search line, which also takes `/commands` (`ui_search`).
//!
//! At the side of the two rows stand four buttons of one size in a grid of two by two (bold, italic, bullets, undo), and the dots that open
//! File's other pages (Info, New, Open, Save, Export, Close), the backstage. The view switch is the top button of the rail.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    widgets::{RichBlockKind, RichFormat},
};
use azul_appkit::{
    edit_line::{band_button, button_grid, headline, home_band, where_line},
    flow::Quick,
    l10n::{t, t_args, Arg},
};

use crate::{
    app::{command, AppState, BackstagePage, Command, View},
    commands::on_command,
    ids, ui_search,
};

/// What the band names: the title of the shown document. With nothing open it is the app's own name.
#[must_use]
pub(crate) fn place(st: &AppState) -> String {
    st.doc().map_or_else(|| "AzWriter".to_string(), crate::model::DocumentModel::title)
}

/// Where the person is, as the first row says it: the page of the caret, how many there are, the words.
#[must_use]
pub(crate) fn where_text(st: &AppState) -> String {
    match st.doc() {
        Some(doc) => {
            let pages = doc.pages.starts_for(doc.doc().block_count()).len();
            let page = doc.pages.page_of(doc.editor.caret_block, doc.editor.caret_byte).min(pages.saturating_sub(1)) + 1;
            t_args(
                "azwriter-where",
                &[("page", Arg::from(page)), ("pages", Arg::from(pages)), ("words", Arg::from(doc.word_count()))],
            )
        }
        None => t("azwriter-status-no-document"),
    }
}

/// The view the other button of the band goes to.
#[must_use]
pub(crate) const fn other_view(view: View) -> View {
    match view {
        View::Flow => View::Pages,
        View::Pages => View::Flow,
    }
}

/// One button of the band: it runs `cmd`, a screen reader hears `name`. A `toggled` one is lit.
fn band_icon(app: &RefAny, icon: &str, name: &str, cmd: Command, toggled: bool, phone: bool) -> Dom {
    band_button(icon, name, command(app, cmd), on_command as ButtonOnClickCallbackType, toggled, None, phone)
}

/// The band of the File tab.
#[must_use]
pub(crate) fn band(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    // The four buttons of the grid are the formatting a writer reaches for first, as the rail's; the dots open File's other pages.
    let editor = st.doc().map(|d| &d.editor);
    let lit = |quick: Quick| {
        editor.is_some_and(|e| match quick {
            Quick::Bold => e.is_current_format(RichFormat::Bold),
            Quick::Italic => e.is_current_format(RichFormat::Italic),
            Quick::Bullets => e.is_current_kind(RichBlockKind::Bullet(0)),
            _ => false,
        })
    };
    let quick = |quick: Quick| band_icon(app, quick.icon(), quick.key(), Command::Quick(quick), lit(quick), phone);
    let grid = button_grid(vec![quick(Quick::Bold), quick(Quick::Italic), quick(Quick::Bullets), quick(Quick::Undo)], phone);
    let side = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-grow: 0; flex-shrink: 0;")
        .with_child(grid)
        .with_child(band_icon(app, "more_horiz", "azwriter-page-info", Command::OpenBackstage(BackstagePage::Info), false, phone));
    home_band(
        ids::BAND.as_str(),
        vec![where_line(&where_text(st), phone), headline(&place(st), phone)],
        side,
        ui_search::search(app, st),
    )
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;
