//! The notes window's frame: azul's `AppFrame`, the one every heavy app shares.
//!
//! ```text
//! desktop                                        phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+     +--------------------------+
//! | ●●●| File | Home | Insert | View       |     | [File][Home][Insert][View]|
//! |    +-----------------------------------+     +-+------------------------+
//! |the | the PAGE: its text, flowing       |     |r| the PAGE: its text,     |
//! |side| like a mobile Markdown editor     |     |a| flowing, all the room  |
//! |bar |                                   |     |i|                        |
//! |    +-----------------------------------+     +-+------------------------+
//! |    | status: pages, words, saved       |     | status                   |
//! +----+-----------------------------------+     +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) is the whole tree: a search field, the library, the notebooks
//!   with their sections, the pages of the shown section, the tags; collapsed it is the 18 px rail with
//!   the navigation icons at the top, the quick-access buttons (New page last, nearest the thumb) at
//!   the bottom, the save state's pie and the toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui_location`: the notebooks over the page's title, a (?) for the page's info, tags
//!   and links, `...` for File's old items), then Home, Insert and View (`ui_ribbon`).
//! - The body is the PAGE and nothing else (`ui_page`): no list, no Preview, so the text gets all the
//!   room; the footer is the status line (`ui_status`). A phone's quick-action sheets (`ui_sheet`) lie
//!   over it all.
//!
//! The window is made for the right hand and AzNotes decides no side of its own: the sidebar's edge
//! is the widget family's (`sidebar_edge`, read from one `Handedness`).

use azul::{prelude::*, widgets::AppFrame};
use azul_appkit::{
    form::{is_phone, touch_platform, Strip},
    insets::Insets,
};

use crate::{ids, look::Look, ui_page, ui_ribbon, ui_sheet, ui_sidebar, ui_status, AppState};

/// Whether the window is a phone's now (what an event handler asks: the width is the last layout's).
#[must_use]
pub(crate) fn phone_now(s: &AppState) -> bool {
    is_phone(s.form, s.window_width, touch_platform())
}

/// The frame of the notes window.
pub(crate) fn frame(s: &AppState, app: &RefAny, info: &LayoutCallbackInfo, look: &Look) -> Dom {
    let width = info.get_window_width();
    let insets = azul_appkit::ui::title_insets(info);
    let phone = is_phone(s.form, width, touch_platform());
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(s, app), info);
    let strip = Strip {
        left: azul_appkit::frame::tab_row_left_pad(&sidebar),
        right: insets.right,
        width: (width - sidebar.column().in_frame(width)).max(1.0),
        phone,
        content_inset: sidebar.phone_content_inset(),
    };
    let header = ui_ribbon::ribbon(s, app, &strip);
    let body = ui_page::body(s, app, look);
    let mut frame = AppFrame::create(header, body)
        .with_sidebar(sidebar)
        .with_footer(ui_status::footer(s))
        .with_dom_id(ids::FRAME)
        .with_form(s.form);
    if let Some(sheet) = ui_sheet::sheet(s, app, phone) {
        frame = frame.with_sheet(sheet);
    }
    // The soft keyboard overlays the window from its bottom edge and is no part of the root's inset:
    // the frame ends where the keyboard begins, so the page and its status stay in sight.
    let lift = Insets::of(info).inside_root().lift();
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px; box-sizing: border-box; \
             padding-bottom: {lift}px;"
        ))
        .with_child(frame.dom())
}
