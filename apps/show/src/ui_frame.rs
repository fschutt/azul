//! The editor's window: azul's `AppFrame`, the one every heavy app shares, laid out by azlin-appkit's
//! `shell` (the phone rule, the pads, the tab strip's room).
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| ^ File | Home | Insert | Design...|      | [^][F][H][I][D][P]       |  <- in the status bar's
//! |    +-----------------------------------+      +-+------------------------+     band, round the camera
//! |the | thumbs | the slide     | notes    |      |r| the slide                |
//! |side| column | on its desk   | pane (on |      |a|                          |
//! |bar |        |               | demand)  |      |i| thumbnails (on demand)   |
//! |    +-----------------------------------+      +-+------------------------+
//! |    | status bar: slide n of m, views   |      | status bar               |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) lists the open decks (sync pie, collaboration icon) and the
//!   slides of the shown one; collapsed it is the 18 px rail with the quick access at the bottom,
//!   where the thumb is.
//! - The tab strip is the title bar (there is no title row): File shows the location of the deck
//!   (`ui_location`), then Home, Insert, Design, Present (`ribbon`). On a phone the strip stands IN
//!   the status bar's band, round the camera cutout: the shell pads the frame by the insets, and
//!   by the keyboard, so a text box in edit never ends up under it.
//! - The body is the shown deck's view (`views`): the slide on its desk with the thumbnails beside
//!   it (a phone: under it, on demand), the slide sorter, the outline or the notes page. The
//!   notes pane (`ui_notes`) is no standing pane: it comes on demand beside the slide, or as the
//!   bottom pane of a phone.
//! - FILE selected: the body is the File pages (`backstage`), under the same strip and tab pills; no notes pane stands beside them.
//! - The footer is the status bar. A phone's action sheet (`ui_sheet` for a deck, `ui_insert` for a list of actions) lies over it all.

use azul::{
    callbacks::{ButtonOnClickCallbackType, LayoutCallbackInfo, RefAny},
    dom::Dom,
    shells::ShellEmptyState,
    widgets::ThumbnailStripLayout,
};
use azul_appkit::shell::Shell;

use crate::{
    app::{command, AppState, BackstagePage, Command, OpenDeck, PresenterMonitor, View},
    commands::on_command,
    ids, pane, ribbon, s, ui_insert, ui_notes, ui_section, ui_sheet, ui_sidebar, views,
};

/// The width beside the slide in the main view, px: the column of thumbnails or the outline at its
/// left and the pane at its right. A phone's slide has the whole width (its thumbnails stand under
/// it, its pane is the bottom pane).
#[must_use]
pub(crate) fn beside(st: &AppState, main_width: f32, phone: bool) -> f32 {
    if phone {
        return 0.0;
    }
    let left = match st.view {
        View::Normal | View::NotesPage if st.thumbs => pane::THUMBS_WIDTH,
        View::Outline => pane::OUTLINE_WIDTH,
        _ => 0.0,
    };
    let right = if st.pane_shown() { pane::pane_width(st.notes_size, main_width) } else { 0.0 };
    left + right
}

/// Children one under the other, filling the main view.
fn column(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; min-height: 0px;")
        .with_children(children)
}

/// Children side by side, filling the main view.
fn row(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-width: 0px; min-height: 0px;")
        .with_children(children)
}

/// The thumbnails as a column beside the slide (a desktop's).
fn thumbs_column(app: &RefAny, d: &OpenDeck) -> Dom {
    Dom::create_div()
        .with_id(ids::THUMBS)
        .with_css(format!(
            "display: flex; flex-direction: column; width: {}px; flex-shrink: 0; min-height: 0px; \
             border-right: 1px solid system:separator;",
            pane::THUMBS_WIDTH
        ))
        .with_child(views::strip(app, d, ThumbnailStripLayout::Column, pane::THUMB_WIDTH).with_css("flex-grow: 1;"))
}

/// The thumbnails as a grid under the slide on a phone. They take the room the slide leaves, three to a row.
fn thumbs_grid(app: &RefAny, d: &OpenDeck) -> Dom {
    Dom::create_div()
        .with_id(ids::THUMBS)
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; \
             border-top: 1px solid system:separator;",
        )
        .with_child(views::strip(app, d, ThumbnailStripLayout::Grid, pane::PHONE_THUMB_WIDTH).with_css("flex-grow: 1;"))
}

/// The outline as a column beside the slide (a desktop's).
fn outline_column(app: &RefAny, d: &OpenDeck) -> Dom {
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; width: {}px; flex-shrink: 0; min-height: 0px; \
             border-right: 1px solid system:separator;",
            pane::OUTLINE_WIDTH
        ))
        .with_child(views::outline(app, &d.editor, false))
}

/// The main view of the shown deck: what the view and the form of the window ask for.
fn main_view(app: &RefAny, st: &AppState, d: &OpenDeck, scale: f32, room: pane::Room, phone: bool) -> Dom {
    match (st.view, phone) {
        (View::Normal, false) => {
            let mut kids = Vec::new();
            if st.thumbs {
                kids.push(thumbs_column(app, d));
            }
            kids.push(views::canvas(app, st, d, scale, false));
            row(kids)
        }
        (View::Normal, true) => {
            let canvas = views::canvas(app, st, d, scale, true);
            if st.thumbs {
                // The slide keeps its own height at the top. The thumbnails under it take the rest.
                let top = Dom::create_div()
                    .with_css("display: flex; flex-direction: column; flex-shrink: 0; min-width: 0px;")
                    .with_child(canvas);
                column(vec![top, thumbs_grid(app, d)])
            } else {
                column(vec![canvas])
            }
        }
        (View::Sorter, _) => views::sorter(app, st, d, room.width),
        (View::Outline, false) => row(vec![outline_column(app, d), views::canvas(app, st, d, scale, false)]),
        // a phone's outline is the whole view: a slide is one tap on its number away
        (View::Outline, true) => column(vec![views::outline(app, &d.editor, true)]),
        (View::NotesPage, false) => {
            let mut kids = Vec::new();
            if st.thumbs {
                kids.push(thumbs_column(app, d));
            }
            kids.push(views::notes_page(app, d, room.width));
            row(kids)
        }
        (View::NotesPage, true) => column(vec![views::notes_page(app, d, room.width)]),
    }
}

/// What the window says while no deck is open: a way to start one.
fn empty_state(app: &RefAny) -> Dom {
    ShellEmptyState::create(s("azshow-empty-title"))
        .with_icon(s("slideshow"))
        .with_detail(s("azshow-empty-detail"))
        .with_action_label(s("azshow-new-presentation"))
        .with_on_action(
            command(app, Command::OpenBackstage(BackstagePage::New)),
            on_command as ButtonOnClickCallbackType,
        )
        .dom()
}

/// The editor's frame: the sidebar, the ribbon, the main view with its notes pane, the footer strip.
#[must_use]
pub(crate) fn editor_frame(st: &AppState, app: &RefAny, info: &LayoutCallbackInfo, phone: bool) -> Dom {
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let shell = Shell::new(info, ui_sidebar::sidebar(st, app, info), phone);
    let monitors = PresenterMonitor::choices(&info.get_monitors());
    let header = ribbon::ribbon(app, st, &shell.strip, &monitors);
    let room = pane::canvas_room(
        shell.main_width,
        info.get_window_height(),
        beside(st, shell.main_width, phone),
        phone,
    );
    let scale = st.canvas_scale(room, phone);
    // the zoom buttons step from the zoom that fits now
    st.fit_percent.set(pane::percent_of(st.fit_scale(room, phone)));
    let footer = views::status_bar(app, st);
    // no keyboard room of its own: the frame itself stands on the keyboard (the shell's pads)
    // FILE selected: the File pages are the body, under the strip, the pills and the gold line
    let pages = crate::backstage::shown(st);
    let body = if pages {
        crate::backstage::backstage(app, st, phone)
    } else {
        match st.deck() {
            Some(d) => main_view(app, st, d, scale, room, phone),
            None => empty_state(app),
        }
    };
    // the title of a section is typed in a row over the view (the pen of a section header asks for it)
    let body = match ui_section::rename_row(app, st, phone).filter(|_| !pages) {
        Some(row) => Dom::create_div()
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; min-height: 0px;")
            .with_child(row)
            .with_child(body),
        None => body,
    };
    // the notes pane is the frame's: beside the body, or under it on a phone (it stands beside the deck, not beside the pages)
    let sheet = ui_sheet::sheet(st, app, phone).or_else(|| ui_insert::sheet(st, app, phone));
    let notes = if pages { None } else { ui_notes::pane(app, st) };
    let frame = shell.frame(header, body, footer, notes, sheet, ids::FRAME);
    // Ctrl or Cmd and F take the keyboard to the search bar of the Home tab: the one shortcut of the bar
    azul_appkit::command_bar::attach_shortcut::<AppState>(frame, app)
}

#[cfg(test)]
#[path = "ui_frame_test.rs"]
mod ui_frame_test;
