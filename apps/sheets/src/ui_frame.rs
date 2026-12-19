//! The workbook's window: azul's `AppFrame`, the one every heavy app shares, laid out by azlin-appkit's `shell`.
//!
//! ```text
//! desktop                                          phone (the rail; the drawer pushes it all aside)
//! +----+------------------------------------+      +---------------------------+
//! | ●●●| ^ File | Home | Insert | Formulas ..|      | [^][H][I][F][D][V]        |  <- in the status bar's
//! |    | Range  B3:D9    fx v x S ...       |      |  B3:D9   fx v x S ...     |     band, round the camera
//! |the | =SUM(B1:B2)                        |      |  =SUM(B1:B2)              |
//! |side+------------------------------------+      +-+-------------------------+
//! |bar | the grid: dots, no lines, no numbers|      |r| the grid                |
//! |    |                                    |      |a|                         |
//! |    |                                    |      +-+-------------------------+
//! +----+------------------------------------+      |  a message, while there is one
//!      the pane (functions, names, find, chart) opens at the right (a phone: at the bottom) on demand and is closed by default
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) lists the open workbooks (save dot on the icon, collaboration icon), the sheets of the shown one
//!   (each with a pen that opens its quick actions, `ui_worksheet`, and a row with a plus that adds one) and its names; collapsed it is
//!   the rail of the workbooks' and the sheets' icons, without tools.
//! - The tab strip is the title bar. File (tab 0) holds the selected range and the formula (`band` in `lib.rs`), then Home, Insert,
//!   Formulas, Data, View. On a phone the strip stands IN the status bar's band, round the camera cutout.
//! - The body is the grid, and above it the name of a sheet while one is renamed. No standing Preview: the pane (`ui_pane`) is opened
//!   by a quick action or by Insert > Chart, Formulas > Insert Function and the like.
//! - There is no status line and no sheet tab strip on any platform. The footer is a thin message bar that exists only while the app
//!   has something to say (a search without a hit, an error, a workbook that is loading, a job that runs with its Cancel). A
//!   phone's quick-action sheet (`ui_sheet`, `ui_worksheet`) lies over it all.

use azul::{
    callbacks::{LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_appkit::shell::Shell;

use crate::{ids, ui_pane, ui_sheet, ui_sidebar, AppState};

/// The workbook's frame: the sidebar, the ribbon, the grid, the message bar while there is one and the pane when it is open.
#[must_use]
pub(crate) fn workbook_frame(s: &AppState, app: &RefAny, info: &LayoutCallbackInfo, phone: bool) -> Dom {
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let shell = Shell::new(info, ui_sidebar::sidebar(s, app, info), phone);
    let header = crate::ribbon(s, app, &shell.strip);
    // no keyboard room of its own: the frame itself stands on the keyboard (the shell's pads)
    // FILE shows its pages in place of the grid, under the same strip and tab pills
    let body = if crate::backstage_shown(s) { crate::backstage(s, app, phone) } else { crate::workbook_body(s, app) };
    // No status line: the sheets are in the sidebar and the zoom is in the View tab. What the app has to say (a search without
    // a hit, an error, a workbook that is loading) is said in a bar that exists only while there is something to say.
    let footer = if crate::has_to_say(s) {
        crate::message_bar(s, app)
    } else {
        Dom::create_div()
    };
    let frame = shell.frame(
        header,
        body,
        footer,
        ui_pane::pane(s, app),
        ui_sheet::sheet(s, app, phone).or_else(|| ui_sheet::more_sheet(s, app, phone)),
        ids::FRAME,
    );
    // Ctrl or Cmd and F take the keyboard to the search bar of the Home tab: the one shortcut of the bar
    azul_appkit::command_bar::attach_shortcut::<AppState>(frame, app)
}
