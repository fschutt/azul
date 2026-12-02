//! The tasks window's frame: azul's `AppFrame`, the one every heavy app shares.
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| File | Home | View                |      | [File][Home][View]       |
//! |    +----------------------+------------+      +-+------------------------+
//! |the | quick add, the tasks | Preview:   |      |r| quick add, the tasks   |
//! |side| (check boxes, in     | the task   |      |a|  (check boxes)         |
//! |bar | sections)            | (?) (?) .. |      |i+------------------------+
//! |    |                      |            |      |l| Preview (bottom pane)  |
//! |    +----------------------+------------+      +-+------------------------+
//! |    | status: due today, overdue, open  |      | status                   |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) is the smart lists, the lists in their groups and the tags with
//!   their counts; collapsed it is the 18 px rail with the navigation icons at the top, the
//!   quick-access buttons (New task last) at the bottom, the status slot (the save state's pie, the
//!   overdue badge) and the toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui_location`: the crumb over the name of the shown list, `...` for File's old items),
//!   then Home and View (`ui_ribbon`: the views, the sorting, the sharing, the recurring rules).
//! - The body is the main view (`list`): the quick-add line and the tasks, each with its check box -
//!   or the list's board, or the planned month (`layouts`); on a desktop the To-Do bar may stand
//!   beside it. The PREVIEW (`ui_preview`) shows the task, docked at the right of the list, on a phone
//!   as a bottom pane that follows the task at the TOP EDGE of the list while it scrolls.
//! - The footer is the status line (`ui_status`). A phone's quick-action sheets (`ui_sheet`) lie over it
//!   all.
//!
//! The window is made for the right hand and AzTasks decides no side of its own: the sidebar's and the
//! Preview's edges are the widget family's (`sidebar_edge`, `preview_edge`, read from one `Handedness`).

use azul::{prelude::*, widgets::AppFrame};
use azul_appkit::{form::Strip, insets::Insets};
use chrono::NaiveDateTime;

use crate::{chrome, ids, list, state::Tasks, ui_preview, ui_ribbon, ui_sheet, ui_sidebar, ui_status};

/// The width of a To-Do bar beside the list on a desktop, px.
pub const TODO_WIDTH: f32 = 252.0;

/// The body: the main view, and on a desktop with the To-Do bar switched on the bar beside it.
fn body(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    let main = list::view(s, app, now);
    if !s.show_todo_bar || s.phone {
        return main;
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
                .with_child(main),
        )
        .with_child(
            Dom::create_div()
                .with_id(ids::TODO_BAR)
                .with_css(format!(
                    "display: flex; flex-direction: column; flex-shrink: 0; width: {TODO_WIDTH}px; min-height: 0px; \
                     border-left: 1px solid system:separator;"
                ))
                .with_child(chrome::todo_bar(s, app, now)),
        )
}

/// The frame of the tasks window; `theme` and `dark` are the window's.
pub fn frame(s: &Tasks, app: &RefAny, info: &LayoutCallbackInfo, now: NaiveDateTime, theme: &str, dark: bool) -> Dom {
    let width = info.get_window_width();
    let insets = azul_appkit::ui::title_insets(info);
    let phone = s.phone;
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(s, app, now, dark), info);
    let strip = Strip {
        left: azul_appkit::frame::tab_row_left_pad(&sidebar),
        right: insets.right,
        width: (width - sidebar.column().in_frame(width)).max(1.0),
        phone,
        content_inset: sidebar.phone_content_inset(),
    };
    let header = ui_ribbon::ribbon(s, app, &strip, now, theme, dark);
    let mut frame = AppFrame::create(header, body(s, app, now))
        .with_sidebar(sidebar)
        .with_footer(ui_status::footer(s, now))
        .with_dom_id(ids::FRAME)
        .with_form(s.form);
    if let Some(preview) = ui_preview::preview(s, app, now) {
        frame = frame.with_preview(preview);
    }
    if let Some(sheet) = ui_sheet::sheet(s, app, now) {
        frame = frame.with_sheet(sheet);
    }
    // The soft keyboard overlays the window from its bottom edge and is no part of the root's inset:
    // the frame ends where the keyboard begins, so the quick-add line and the status stay in sight.
    let lift = Insets::of(info).inside_root().lift();
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px; box-sizing: border-box; \
             padding-bottom: {lift}px;"
        ))
        .with_child(frame.dom())
}
