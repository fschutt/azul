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
};
use azul_appkit::{
    shell::{clear_of_bars, Shell},
    ui as kit,
};

use crate::{
    ids,
    ui::{self, ContactsApp, Facts},
    ui_preview, ui_ribbon, ui_sheet, ui_sidebar, ui_status,
};

/// The window's DOM below the body element: the frame, or the settings page where it is open.
pub(crate) fn window(s: &ContactsApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let content = if kit::settings_open(&s.kit) {
        // a page that is no frame keeps clear of the system's bars itself (a phone draws under them)
        clear_of_bars(ui::settings_page(s, app), info)
    } else {
        frame(s, app, info)
    };
    let column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(content);
    ShellThemeScope::create(column).with_accent(ShellThemeAccent::Blue).dom()
}

/// The frame of the window: the kit's shell (`azul_appkit::shell`) lays the sidebar, the tab strip and the body out and keeps the
/// frame clear of the system's bars and of the keyboard; the pieces are AzContacts'.
fn frame(s: &ContactsApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let facts = Facts::of(s);
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let sidebar = azul_appkit::rail_budget::fit_last(ui_sidebar::sidebar(s, app, &facts), s.phone, info);
    let sidebar = azul_appkit::frame::sidebar_in_window(sidebar, info);
    let shell = Shell::new(info, sidebar, s.phone);
    let header = ui_ribbon::ribbon(s, app, &shell.strip, &facts);
    let body = ui::reading_body(s, app, &facts);
    let root = shell.frame(
        header,
        body,
        ui_status::footer(s, app, &facts),
        ui_preview::preview(s, app),
        ui_sheet::sheet(s, app),
        ids::FRAME,
    );
    // Ctrl or Cmd with F takes the keyboard to the bar from anywhere in the window
    azul_appkit::command_bar::attach_shortcut::<ContactsApp>(root, app)
}
