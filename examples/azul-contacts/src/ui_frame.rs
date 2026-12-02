//! The window's frame: azul's `AppFrame`, the one every heavy app shares.
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| File | Home | Share | View        |      | [File][Home][Share][View]|
//! |    +----------------------+------------+      +-+------------------------+
//! |the | the people           | Preview:   |      |r| the people               |
//! |side| (search, order,      | the contact|      |a|                          |
//! |bar |  letters, rows)      | card  (?)  |      |i+--------------------------+
//! |    +----------------------+------------+      |l| Preview (bottom pane)    |
//! |    | status: contacts, duplicates      |      +-+--------------------------+
//! +----+-----------------------------------+      | status                    |
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) is the address books and the groups with their counts;
//!   collapsed it is the 18 px rail with the smart lists as navigation icons at the top, the
//!   quick-access buttons (New contact last, nearest the thumb) at the bottom, the status slot and
//!   the toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui_location`: "Contacts" over the name of what is shown, `...` for File's old
//!   items), then Home, Share and View (`ui_ribbon`).
//! - The body is the list of the people (`ui_list`) - or the screen that replaces it while it is open
//!   (the edit form, the import preview, the merge screen: `ui::reading_body`); the PREVIEW
//!   (`ui_preview`) shows the selected contact's card, docked at the right of the list, on a phone as
//!   a bottom pane that follows the contact at the TOP EDGE of the list while it scrolls.
//! - The footer is the status bar (`ui_status`). A phone's quick-action sheet (`ui_sheet`) lies over
//!   it all.
//!
//! The window is made for the right hand and AzContacts decides no side of its own: the sidebar's
//! edge and the preview's dock are the widget family's (`sidebar_edge`, `preview_edge`, read from
//! one `Handedness`).

use azul::{
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    widgets::AppFrame,
};
use azul_appkit::{form::Strip, insets::Insets, ui as kit};

use crate::{
    ids,
    ui::{self, ContactsApp, Facts},
    ui_preview, ui_ribbon, ui_sheet, ui_sidebar, ui_status,
};

/// The window's DOM below the body element: the frame, or the settings page where it is open.
pub(crate) fn window(s: &ContactsApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let content = if kit::settings_open(&s.kit) {
        ui::settings_page(s, app)
    } else {
        frame(s, app, info)
    };
    let column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(content);
    ShellThemeScope::create(column).with_accent(ShellThemeAccent::Blue).dom()
}

/// The frame of the window.
fn frame(s: &ContactsApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let width = info.get_window_width();
    let insets = kit::title_insets(info);
    let facts = Facts::of(s);
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(s, app, &facts), info);
    let strip = Strip {
        left: azul_appkit::frame::tab_row_left_pad(&sidebar),
        right: insets.right,
        width: (width - sidebar.column().in_frame(width)).max(1.0),
        phone: s.phone,
        content_inset: sidebar.phone_content_inset(),
    };
    let header = ui_ribbon::ribbon(s, app, &strip, &facts);
    let body = ui::reading_body(s, app, &facts);
    let mut frame = AppFrame::create(header, body)
        .with_sidebar(sidebar)
        .with_footer(ui_status::footer(s, app, &facts))
        .with_dom_id(ids::FRAME)
        .with_form(s.form);
    if let Some(preview) = ui_preview::preview(s, app) {
        frame = frame.with_preview(preview);
    }
    if let Some(sheet) = ui_sheet::sheet(s, app) {
        frame = frame.with_sheet(sheet);
    }
    // The soft keyboard overlays the window from its bottom edge and is no part of the root's inset:
    // the frame ends where the keyboard begins, so the form, the list and the status stay in sight.
    let lift = Insets::of(info).inside_root().lift();
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px; box-sizing: border-box; \
             padding-bottom: {lift}px;"
        ))
        .with_child(frame.dom())
}
