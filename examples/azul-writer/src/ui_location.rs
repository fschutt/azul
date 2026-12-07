//! The two blocks of the ribbon's first tabs.
//!
//! The File tab shows the location (azul's `LocationBar`): "Documents" as the parent line, the shown document's title big and bold under
//! it. The crumb opens the list of documents and the `...` beside the title opens File's other pages (Info, New, Open, Save, Export,
//! Close), the backstage. There is no pen: a document's title is its first heading, so it is edited in the page.
//!
//! The Home tab shows the band, the same three rows as in the other document apps:
//!
//! - where the person is: "Page 1 of 2 . 220 words";
//! - the title of the document, big;
//! - the search bar, which also takes `/commands` (`ui_search`).
//!
//! At the side of the two rows stand four buttons of one size in a grid of two by two: bold, italic, bullets and undo. On a desktop the
//! groups of the Home tab follow the band. The view switch is the first button of the rail's quick group.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, LocationOnEventCallbackType, RefAny, Update},
    dom::Dom,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind, RichBlockKind, RichFormat},
};
use azul_appkit::{
    edit_line::band_button,
    flow::Quick,
    command_bar::command_bar,
    home_band::{HomeBand, Row, LEAD_PX},
    l10n::{t, t_args, Arg},
};

use crate::{
    app::{command, AppState, BackstagePage, Command},
    commands::on_command,
    ids,
};

/// The tag of the "Documents" crumb.
const DOCUMENTS: usize = 1;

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

/// The location block of the File tab.
#[must_use]
pub(crate) fn location(app: &RefAny, st: &AppState) -> Dom {
    LocationBar::create(place(st))
        .with_parent(LocationCrumb::create(t("azwriter-location-documents"), DOCUMENTS))
        .with_editable(false)
        .with_more(true)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType)
        .dom()
}

/// The block's reports: the crumb opens the list of documents, `...` File's other pages.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    let cmd = match event.kind {
        LocationEventKind::CrumbClicked if event.tag == DOCUMENTS => Command::OpenBackstage(BackstagePage::Open),
        LocationEventKind::MoreClicked => Command::OpenBackstage(BackstagePage::Info),
        // no pen: nothing is edited here
        _ => return Update::DoNothing,
    };
    crate::commands::run(&mut data, cmd, &mut info)
}

/// One button of the band: it runs `cmd`, a screen reader hears `name`. A `toggled` one is lit.
fn band_icon(app: &RefAny, icon: &str, name: &str, cmd: Command, toggled: bool, phone: bool) -> Dom {
    band_button(icon, name, command(app, cmd), on_command as ButtonOnClickCallbackType, toggled, None, phone)
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub(crate) fn band(app: &RefAny, st: &AppState, phone: bool, window_width: f32) -> Dom {
    // The four buttons of the grid are the formatting a writer reaches for first, as the rail's.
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
    let band = HomeBand::create(
        ids::BAND.as_str(),
        Row::Text(where_text(st)),
        Row::Text(place(st)),
        command_bar::<AppState>(app, st, window_width),
    )
    .with_buttons(vec![quick(Quick::Bold), quick(Quick::Italic), quick(Quick::Bullets), quick(Quick::Undo)])
    .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;
