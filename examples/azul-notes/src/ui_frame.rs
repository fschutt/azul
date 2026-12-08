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
//! - The LEFT sidebar (`ui_sidebar`) is the whole tree: the library, the notebooks
//!   with their sections, the pages of the shown section, the tags; collapsed it is the 18 px rail with
//!   the navigation icons at the top, the quick-access buttons (New page last, nearest the thumb) at
//!   the bottom, the save state's pie and the toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui_location`: the notebooks over the page's title, a (?) for the page's info, tags
//!   and links, `...` for File's old items), then Home, Insert and View (`ui_ribbon`). Home starts
//!   with the band: where the page is, its title, four buttons and the bar (`ui_location::band`).
//! - The body is the PAGE and nothing else (`ui_page`): no list, no Preview, so the text gets all the
//!   room; the footer is the status line (`ui_status`). A phone's quick-action sheets (`ui_sheet`) lie
//!   over it all.
//!
//! The window is made for the right hand and AzNotes decides no side of its own: the sidebar's edge
//! is the widget family's (`sidebar_edge`, read from one `Handedness`).

use azul::prelude::*;
use azul_appkit::shell::Shell;

use crate::{ids, look::Look, ui_page, ui_ribbon, ui_sheet, ui_sidebar, ui_status, AppState};

/// Whether the window is a phone's now: what the last layout was (an event handler asks it; the
/// layout itself decided it by the engine's rule, `azul_appkit::form::phone_of`).
#[must_use]
pub(crate) fn phone_now(s: &AppState) -> bool {
    s.phone
}

/// The frame of the notes window: the kit's shell (`azul_appkit::shell`) lays the sidebar, the tab strip and the
/// page out and keeps the frame clear of the system's bars and of the keyboard; the pieces are AzNotes'.
pub(crate) fn frame(s: &AppState, app: &RefAny, info: &LayoutCallbackInfo, look: &Look) -> Dom {
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(s, app), info);
    let shell = Shell::new(info, sidebar, s.phone);
    let header = ui_ribbon::ribbon(s, app, &shell.strip);
    let body = ui_page::body(s, app, look);
    let root = shell.frame(header, body, ui_status::footer(s), None, ui_sheet::sheet(s, app, s.phone), ids::FRAME);
    // Ctrl or Cmd with F takes the keyboard to the bar from anywhere in the window
    azul_appkit::command_bar::attach_shortcut::<AppState>(root, app)
}
