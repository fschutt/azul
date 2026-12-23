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
//! |    | (a footer only while a write fails)|     | (the same)               |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) is the smart lists, the lists in their groups and the tags with
//!   their counts; collapsed it is the 18 px rail with the navigation icons at the top, the
//!   quick-access buttons (New task last) at the bottom, the status slot (the save state's pie, the
//!   overdue badge) and the toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui_location`: the crumb over the name of the shown list, `...` for File's old items)
//!   over the bar's line, then Home and View (`ui_ribbon`: the views, the sorting, the sharing, the recurring
//!   rules).
//! - The body is the main view (`list`): the quick-add line and the tasks, each with its check box -
//!   or the list's board, or the planned month (`layouts`); on a desktop the To-Do bar may stand
//!   beside it; with File the selected tab, its pages (`backstage`: Settings, Keyboard shortcuts, About) are the body in
//!   place of the list. The PREVIEW (`ui_preview`) shows the task, docked at the right of the list, on a phone
//!   as a bottom pane that follows the task at the TOP EDGE of the list while it scrolls.
//! - The footer (`ui_status`) shows only while a write is failing. A phone's quick-action sheets (`ui_sheet`) lie over it
//!   all.
//!
//! The window is made for the right hand and AzTasks decides no side of its own: the sidebar's and the
//! Preview's edges are the widget family's (`sidebar_edge`, `preview_edge`, read from one `Handedness`).

use azul::prelude::*;
use azul_appkit::shell::Shell;
use chrono::NaiveDateTime;

use crate::{backstage, chrome, ids, list, state::Tasks, ui_preview, ui_ribbon, ui_sheet, ui_sidebar, ui_status};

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

/// The frame of the tasks window; `theme` and `dark` are the window's: the kit's shell (`azul_appkit::shell`) lays the sidebar, the tab
/// strip and the body out and keeps the frame clear of the system's bars and of the keyboard; the pieces are AzTasks'.
pub fn frame(s: &Tasks, app: &RefAny, info: &LayoutCallbackInfo, now: NaiveDateTime, theme: &str, dark: bool) -> Dom {
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let sidebar = azul_appkit::rail_budget::fit_last(ui_sidebar::sidebar(s, app, now, dark), s.phone, info);
    let sidebar = azul_appkit::frame::sidebar_in_window(sidebar, info);
    let shell = Shell::new(info, sidebar, s.phone);
    let header = ui_ribbon::ribbon(s, app, &shell.strip, now, theme, dark);
    // File's pages stand in place of the tasks, and the Preview of a task has no task to show beside them.
    let (main, preview) = match s.page {
        Some(page) => (backstage::backstage(s, app, page, theme, dark), None),
        None => (body(s, app, now), ui_preview::preview(s, app, now)),
    };
    shell.frame(
        header,
        main,
        ui_status::footer(s, now),
        preview,
        ui_sheet::sheet(s, app, now),
        ids::FRAME,
    )
}
