//! The band of the File tab, the same three rows as in the other document apps:
//!
//! - where the person is: "Page 1 of 2 · 220 words";
//! - the title of the document, big (a document's title is its first heading, so it is edited in the page);
//! - the search line, which also takes `/commands` (`ui_search`).
//!
//! At the side of the two rows stand two buttons of one size: the page layout (or the flow, whichever the other view is) and the dots that
//! open File's other pages (Info, New, Open, Save, Export, Close), the backstage.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    str::String as AzString,
    widgets::Button,
};
use azul_appkit::{
    edit_line::{headline, home_band, where_line},
    l10n::{label, t, t_args, Arg},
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

/// The width and the height of one button of the band, px: both are the same size.
const fn button_px(phone: bool) -> (u32, u32) {
    if phone {
        (44, 38)
    } else {
        (36, 30)
    }
}

/// One icon button of the band: it runs `cmd`, a screen reader hears `name`.
fn band_icon(app: &RefAny, icon: &str, name: &str, cmd: Command, phone: bool) -> Dom {
    let (w, h) = button_px(phone);
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 0; flex-shrink: 0; \
             width: {w}px; height: {h}px;"
        ))
        .with_child(
            Button::create(AzString::from(""))
                .with_icon(AzString::from(icon))
                .with_on_click(command(app, cmd), on_command as ButtonOnClickCallbackType)
                .dom()
                .with_accessibility_name(label(name))
                .with_css("margin: 0px;"),
        )
}

/// The band of the File tab.
#[must_use]
pub(crate) fn band(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let to = other_view(st.view);
    let (view_name, view_icon) = match to {
        View::Pages => ("azwriter-page-layout", to.icon()),
        View::Flow => ("azwriter-flow-layout", to.icon()),
    };
    let side = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 0; flex-shrink: 0; margin-left: 6px;")
        .with_child(band_icon(app, view_icon, view_name, Command::View(to), phone))
        .with_child(band_icon(app, "more_horiz", "azwriter-page-info", Command::OpenBackstage(BackstagePage::Info), phone));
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
