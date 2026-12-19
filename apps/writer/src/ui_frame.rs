//! The editor's window: azul's `AppFrame`, the one every heavy app shares, laid out by azlin-appkit's
//! `shell` (the phone rule, the pads, the tab strip's room).
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| ^ File | Home | Insert | Layout...|      | [^][F][H][I][L][R][V]    |  <- in the status bar's
//! |    +-----------------------------------+      +-+------------------------+     band, round the camera
//! |the | the text flows here, a column     |      |r| the text flows here    |
//! |side| of a comfortable measure, no      |      |a|                        |
//! |bar | Preview, no list inside           |      |i|                        |
//! |    +-----------------------------------+      +-+------------------------+
//! |    | status bar: page, words, views    |      | status bar               |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) lists the open documents (marked only for news), the
//!   outline and the pages; collapsed it is the 18 px rail with the quick access the Home band's
//!   quadrant has not at the bottom, where the thumb is.
//! - The tab strip is the title bar (there is no title row): File shows the location of the
//!   document (`ui_location`), then Home, Insert, Layout, Review, View (`ribbon`). On a phone the
//!   strip stands IN the status bar's band, round the camera cutout: AzWriter draws under the
//!   system bars on purpose ('I do not need the battery level when writing a document'), so the
//!   shell pads the frame by the insets.
//! - The body is the document (`pages`): the text FLOWS, the page layout is a View option. There is
//!   no Preview, no list in the main view: the text gets all the room.
//! - The footer is the status bar. A phone's quick-action sheet (`ui_sheet`) lies over it all.

use azul::{
    callbacks::{LayoutCallbackInfo, RefAny},
    dom::Dom,
};
use azul_appkit::shell::Shell;

use crate::{
    app::AppState,
    ids,
    pages::{self, Area},
    ribbon, ui_sheet, ui_sidebar, ui_words,
};

/// The editor's frame: the sidebar, the ribbon, the document, the status bar.
#[must_use]
pub(crate) fn editor_frame(st: &AppState, app: &RefAny, info: &LayoutCallbackInfo, phone: bool) -> Dom {
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let shell = Shell::new(info, ui_sidebar::sidebar(st, app, info), phone);
    let header = ribbon::ribbon(app, st, &shell.strip);
    // no keyboard room of its own: the frame itself stands on the keyboard (the shell's pads)
    // FILE selected: the File and settings pages are the body, under the strip, the pills and the gold line
    let body = if crate::backstage::shown(st) {
        crate::backstage::backstage(app, st, phone)
    } else {
        pages::document_area(
            app,
            st,
            Area {
                width: shell.main_width,
                phone,
                lift: 0.0,
            },
        )
    };
    // no standing Preview: the text gets all the room, the word count pane opens on demand
    let frame = shell.frame(
        header,
        body,
        pages::status_bar(app, st, phone),
        ui_words::pane(st, app)
            .or_else(|| crate::ui_styles::pane(st, app))
            .or_else(|| crate::ui_typography::pane(st, app)),
        ui_sheet::sheet(st, app, phone).or_else(|| ui_sheet::format_sheet(st, app, phone)),
        ids::FRAME,
    );
    // Ctrl or Cmd and F take the keyboard to the search bar of the Home tab: the one shortcut of the bar
    azul_appkit::command_bar::attach_shortcut::<AppState>(frame, app)
}
