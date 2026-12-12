//! The workbook's window: azul's `AppFrame`, the one every heavy app shares, laid out by azlin-appkit's `shell`.
//!
//! ```text
//! desktop                                          phone (the rail; the drawer pushes it all aside)
//! +----+------------------------------------+      +---------------------------+
//! | ●●●| ^ File | Home | Insert | Formulas ..|      | [^][H][I][F][D][V]        |  <- in the status bar's
//! |    | Range  B3 - D9   fx v x Σ ...      |      |  B3 - D9   fx v x Σ ...   |     band, round the camera
//! |the | =SUM(B1:B2)                        |      |  =SUM(B1:B2)              |
//! |side+------------------------------------+      +-+-------------------------+
//! |bar | the grid: dots, no lines           |      |r| the grid                |
//! |    |                                    |      |a|                         |
//! |    +------------------------------------+      +-+-------------------------+
//! |    | sheet tabs     status bar     zoom |      | sheet tabs, status bar    |
//! +----+------------------------------------+      +---------------------------+
//!      the pane (functions, names, find, chart) opens at the right (a phone: at the bottom) on demand and is closed by default
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) lists the open workbooks (sync pie, collaboration icon), the sheets of the shown one and its
//!   names; collapsed it is the 18 px rail with the quick access (fill, sum, percent, undo, chart) at the bottom, where the thumb is.
//! - The tab strip is the title bar. File (tab 0) holds the selected range and the formula (`band` in `lib.rs`), then Home, Insert,
//!   Formulas, Data, View. On a phone the strip stands IN the status bar's band, round the camera cutout.
//! - The body is the grid and the sheet tabs. No standing Preview: the pane (`ui_pane`) is opened by a quick action or by Insert >
//!   Chart, Formulas > Insert Function and the like.
//! - The footer is the status bar. A phone's quick-action sheet (`ui_sheet`) lies over it all.

use azul::{
    callbacks::{LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_appkit::shell::Shell;

use crate::{ids, ui_pane, ui_sheet, ui_sidebar, AppState};

/// The workbook's frame: the sidebar, the ribbon, the grid, the status bar and the pane when it is open.
#[must_use]
pub(crate) fn workbook_frame(s: &AppState, app: &RefAny, info: &LayoutCallbackInfo, phone: bool) -> Dom {
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let shell = Shell::new(info, ui_sidebar::sidebar(s, app, info), phone);
    let header = crate::ribbon(s, app, &shell.strip);
    // no keyboard room of its own: the frame itself stands on the keyboard (the shell's pads)
    let body = crate::workbook_body(s, app);
    // A phone has no status bar to keep up: the sheets are in its sidebar and the sums are in the drawer. What the app has to say
    // (a search that found nothing, an error, a workbook that is loading) is still said, in a bar that exists only while there is something to say.
    let footer = if !phone {
        crate::status_bar(s, app)
    } else if !crate::has_to_say(s) {
        Dom::create_div()
    } else {
        crate::message_bar(s, app)
    };
    let frame = shell.frame(
        header,
        body,
        footer,
        ui_pane::pane(s, app),
        ui_sheet::sheet(s, app, phone),
        ids::FRAME,
    );
    // Ctrl or Cmd and F take the keyboard to the search bar of the Home tab: the one shortcut of the bar
    azul_appkit::command_bar::attach_shortcut::<AppState>(frame, app)
}
