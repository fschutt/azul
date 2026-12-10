//! The window's frame: azul's `AppFrame`, the one every heavy app shares.
//!
//! ```text
//! desktop                                          phone (the rail; the drawer pushes it all aside)
//! +----+------------------------------------+     +--------------------------+
//! | ●●●| File | Home | View                 |     | [File][Home][View]       |
//! |    +-----------------------+------------+     +-+------------------------+
//! |the | #general              | Thread     |     |r| #general                 |
//! |side| messages              | the answers|     |a| messages                 |
//! |bar | [ composer         ]  | (when open)|     |i| [ composer ]             |
//! |    +-----------------------+------------+     +-+--------------------------+
//! |    | status: unread, backup, notice     |     | Thread (bottom pane)      |
//! +----+------------------------------------+     +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) lists the conversations in three sections: requests (strangers' first words), channels, direct
//!   messages and groups. Collapsed it is the rail: the conversations with something unread and the open one, the quick buttons
//!   (join by link, new conversation nearest the thumb), the status slot (the backup) and the toggle.
//! - The tab strip is the title bar: File shows the LOCATION (`ui_band`), then Home (the band, the groups) and View (`ui_ribbon`).
//! - The body is the open conversation with its composer (`ui_messages`, `ui_composer`), or the screen that replaces it while it is
//!   open (`ui_screens`). The thread is the PREVIEW (`ui_thread`): docked at the right on a desktop, the bottom pane on a phone.
//! - The footer is the status bar (`ui_status`).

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
    ui::{self, ChatApp, Facts},
    ui_ribbon, ui_screens, ui_sidebar, ui_status, ui_thread,
};

/// The window's DOM below the body element: the frame, or the settings page where it is open.
pub(crate) fn window(s: &ChatApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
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

/// The frame of the window: the kit's shell lays the sidebar, the tab strip and the body out and keeps the frame clear of the
/// system's bars and of the keyboard; the pieces are AzChat's.
fn frame(s: &ChatApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let facts = Facts::of(s);
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(s, app, &facts), info);
    let shell = Shell::new(info, sidebar, s.phone);
    let header = ui_ribbon::ribbon(s, app, &shell.strip, &facts);
    let body = ui_screens::body(s, app, &facts);
    shell.frame(header, body, ui_status::footer(s, app, &facts), ui_thread::preview(s, app), None, ids::FRAME)
}
