//! The main window's frame: azul's `AppFrame`, the one every heavy app shares.
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| File | Home | Send/Receive | ...   |      | [File][Home][S/R][...]   |
//! |    +----------------------+------------+      +-+------------------------+
//! |the | message list         | Preview:   |      |r| message list           |
//! |side| (search, arrange by, | the message|      |a|                        |
//! |bar | date groups)         | itself     |      |i+------------------------+
//! |    |                      | (?) banner |      |l| Preview (bottom pane)  |
//! |    +----------------------+------------+      +-+------------------------+
//! |    | footer: only with something to say|      | (no footer)              |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) is the accounts' folder trees, Local Folders and the module
//!   buttons; collapsed it is the 18 px rail with navigation icons at the top, the quick-access
//!   buttons (Compose last) at the bottom, the status slot (Send / Receive, unread) and the toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui_location`: the account, the folder, `...` for File's old items), then Home,
//!   Send / Receive, Folder, View (`ui_main::ribbon`).
//! - The body is the message list; the PREVIEW (`ui_preview`) shows the message and nothing else
//!   (headers, attachments and the people are behind (?) buttons, held-back pictures are the
//!   banner), docked at the right of the list, on a phone as a bottom pane that follows the
//!   message at the TOP EDGE of the list while it scrolls.
//! - The search is row 3 of the Home band (`ui_home`), on a phone and on a desktop.
//! - The columns of a desktop, from the left: the sidebar, the message list, the reading pane, the To-Do bar (when the list keeps
//!   [`LIST_MIN`] and the reading pane [`READING_MIN`] beside it).
//! - The footer is the notice strip on a desktop: it stands only while there is something to say (a notice, a Send / Receive that
//!   runs, failed or waits); a phone has none (the sync and the unread mail are the rail's status slot). A phone's quick-action
//!   sheet (`ui_sheet`) lies over it all.
//! - File's pages (Info, Print, Help, Options, Exit) are the body of the frame while FILE is the selected tab (the tab, or `...` of
//!   the location, shows them): the sidebar, the strip, the pills and the gold line stay, the band holds the location and the search
//!   line of the pages, and no Preview or To-Do bar stands beside them ([`pages_body`]).

use azul::{
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    widgets::SidebarState,
};

use azul_appkit::{
    command_bar,
    l10n::label,
    shell::{self, Shell},
};

use crate::{ids, ui_backstage, ui_home, ui_main, ui_preview, ui_sheet, ui_sidebar, MailApp};

/// The environment variable that asks for the phone's layout (`phone`) or the desktop's
/// (`desktop`) whatever the window is (`azul_appkit::form::form_from_env`): what the scenarios and
/// the pictures of a desktop window use for the phone preset.
pub(crate) const FORM_VAR: &str = "AZMAIL_FORM";

/// The width of a To-Do bar beside the list on a desktop, px.
pub(crate) const TODO_WIDTH: f32 = 252.0;

/// The narrowest list beside a To-Do bar, px.
pub(crate) const LIST_MIN: f32 = 360.0;

/// The narrowest reading pane beside a To-Do bar, px: an HTML mail is laid out for about this width.
pub(crate) const READING_MIN: f32 = 480.0;

/// Whether the To-Do bar stands beside the list: it is switched on (View > To-Do Bar), the mail module is shown, the window is a
/// desktop's, and with the bar the list keeps [`LIST_MIN`] and the reading pane (when there is one, `reading_width` > 0) has
/// [`READING_MIN`]. `main_width` is the width of the window beside the sidebar.
#[must_use]
pub(crate) fn shows_todo(on: bool, module: usize, phone: bool, main_width: f32, reading_width: f32) -> bool {
    let list = main_width - reading_width - TODO_WIDTH;
    let pane_fits = reading_width <= 0.0 || reading_width >= READING_MIN;
    on && module == 0 && !phone && list >= LIST_MIN && pane_fits
}

/// Whether the window is a phone's now, for an event handler.
///
/// It is the answer of the last layout, which `layout_main` records in the app's state.
/// `azul_appkit::form::phone_of` asks the engine while a layout is built.
#[must_use]
pub(crate) const fn phone_now(s: &MailApp) -> bool {
    s.phone
}

/// Decides the sidebar for the layout being built.
///
/// The kit's `shell::follow_form_factor` decides it at the first layout and whenever the form
/// changes, so a drawer left open on a desktop does not push a phone's list aside. A widened window
/// gets the rail when the person had collapsed the sidebar or the device is a touch one: a wide
/// window there is a landscape phone or a tablet. Inside one form the person's own choice stays.
/// Returns whether it decided anew.
pub(crate) fn follow_form(
    seen: &mut Option<bool>,
    sidebar: &mut SidebarState,
    phone: bool,
    rail_by_choice: bool,
) -> bool {
    let decided = shell::follow_form_factor(seen, sidebar, phone);
    if decided && !phone && rail_by_choice {
        *sidebar = SidebarState::Rail;
    }
    decided
}

/// The tab that is selected: FILE while its pages are the body of the frame; back in the mail a FILE left selected is Home.
#[must_use]
pub(crate) const fn active_tab(pages_shown: bool, ribbon_tab: usize) -> usize {
    if pages_shown {
        0
    } else if ribbon_tab == 0 {
        crate::ui_bar::HOME_TAB
    } else {
        ribbon_tab
    }
}

/// The main window's DOM below the body element: the frame, whose body is the mail view or File's pages; the About box over it.
pub(crate) fn window(s: &MailApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(frame(s, app, info));
    if s.about_open {
        column.add_child(ui_main::about_dialog(app));
    }
    if let Some(question) = crate::ui_ask::dialog(s, app) {
        column.add_child(question);
    }
    ShellThemeScope::create(column)
        .with_accent(ShellThemeAccent::Blue)
        .dom()
}

/// The frame: the kit's `Shell` lays out the sidebar, the strip the ribbon stands
/// in (on a phone that draws under its bars: the status bar's band, round the camera) and what the
/// window keeps clear of (the cutout, the gesture bar, the keyboard), and puts the pieces into the
/// family's `AppFrame`.
fn frame(s: &MailApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let phone = s.phone;
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let sidebar = azul_appkit::rail_budget::fit_last(ui_sidebar::sidebar(s, app), phone, info);
    let sidebar = azul_appkit::frame::sidebar_in_window(sidebar, info);
    let shell = Shell::new(info, sidebar, phone);
    let header = ui_main::ribbon(s, app, &shell.strip);
    // FILE selected: the File pages are the body, under the strip, the pills and the gold line
    if let Some(page) = s.backstage {
        let body = pages_body(s, app, page, phone);
        let framed = shell.frame(header, body, ui_main::status_bar(s, app, phone), None, ui_sheet::sheet(s, app, phone), ids::FRAME);
        return command_bar::attach_shortcut::<MailApp>(framed, app);
    }

    // the body: the message list (the ban banner over it), and on a desktop the To-Do bar beside it
    let mut messages = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
        // the list's landmark: its name for a screen reader (the shell gave it before)
        .with_accessibility_name(label("azmail-message-list"));
    // the category chips stand over the Inbox's list (File > Options > Mail, beta)
    if let Some(chips) = crate::ui_chips::row(s, app) {
        messages.add_child(chips);
    }
    messages.add_child(ui_main::message_list(s, app));
    let list = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(messages);
    let mut body = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;");
    if let Some(bar) = ui_main::ban_bar(s) {
        body.add_child(bar);
    }
    // a phone has no status bar: what the last command had to say is one quiet line over the list
    if let Some(line) = phone.then(|| ui_home::notice(s)).flatten() {
        body.add_child(line);
    }
    body.add_child(list);

    // The columns of a desktop, from the left: the message list, the reading pane, the To-Do bar. The frame's own Preview slot
    // is a pane at the right edge of the body, so while the To-Do bar stands the reading pane is docked inside the body, beside
    // the list, and the To-Do bar is the last column of the row.
    let reading_shows = ui_preview::is_shown(s);
    let reading = ui_preview::reading_size(s.preview_size, phone);
    let reading_width = if reading_shows { reading } else { 0.0 };
    let (body, preview) = if shows_todo(s.show_todo, s.module, phone, shell.main_width, reading_width) {
        let main = if reading_shows { ui_preview::docked(s, app, body, reading) } else { body };
        (todo_row(s, app, main), None)
    } else {
        let size = if phone { reading } else { ui_preview::fitted_width(reading, shell.main_width) };
        (body, ui_preview::preview(s, app, size))
    };

    let framed = shell.frame(
        header,
        body,
        ui_main::status_bar(s, app, phone),
        preview,
        ui_sheet::sheet(s, app, phone),
        ids::FRAME,
    );
    // Ctrl/Cmd+F brings the bar of the Home band forward
    command_bar::attach_shortcut::<MailApp>(framed, app)
}

/// The row of a desktop's body while the To-Do bar stands: `main` (the list, and the reading pane docked beside it) takes the room, the
/// To-Do bar is the column at the right edge, [`TODO_WIDTH`] wide, with a line at its left.
fn todo_row(s: &MailApp, app: &RefAny, main: Dom) -> Dom {
    let main = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-height: 0px; \
             min-width: 0px; overflow: hidden; position: relative;",
        )
        .with_child(main);
    let todo = Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; flex-shrink: 0; width: {TODO_WIDTH}px; min-height: 0px; \
             border-left: 1px solid system:separator;"
        ))
        .with_child(ui_main::todo_bar(s, app));
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(main)
        .with_child(todo)
}

/// File's pages as the body of the frame. A phone has no footer: what the last command said is the quiet line over the pages, as over
/// the list.
fn pages_body(s: &MailApp, app: &RefAny, page: usize, phone: bool) -> Dom {
    let pages = ui_backstage::backstage(s, app, page, phone);
    match phone.then(|| ui_home::notice(s)).flatten() {
        Some(line) => Dom::create_div()
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
            .with_child(line)
            .with_child(pages),
        None => pages,
    }
}

#[cfg(test)]
#[path = "ui_frame_test.rs"]
mod ui_frame_test;
