//! The window's frame: azul's `AppFrame` through the kit's window shell (`azul_appkit::shell`, the
//! one frame the document apps and AzERP share: the phone rule, the pads that keep the frame clear
//! of the cutout, the gesture bar and the keyboard, the tab strip's room, the family's `AppFrame`
//! around the app's pieces).
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| File | Home | Reports | View       |      | [File][Home][Rep][View]  |
//! |    +----------------------+------------+      +-+------------------------+
//! |the | the table of the     | Preview:   |      |r| the table              |
//! |side| page (azul's         | the record |      |a|                        |
//! |bar | DataTable, virtual-  | (?) banner |      |i+------------------------+
//! |    | ised)                |            |      |l| Preview (bottom pane)  |
//! |    +----------------------+------------+      +-+------------------------+
//! |    | status line: records, book value  |      | status line              |
//! +----+-----------------------------------+      +--------------------------+
//! ```
//!
//! - The LEFT sidebar (`ui/sidebar.rs`) lists the ERP's modules (a section each) and the pages of
//!   a module (its rows, with the count of records they list); collapsed it is the 18 px rail:
//!   navigation icons at the top, the quick access (CSV import, CSV export, New - New last,
//!   nearest the thumb) at the bottom, the status slot (what is saved, what is overdue) and the
//!   toggle.
//! - The tab strip is the title bar (there is no title row): File is the first tab and shows the
//!   LOCATION (`ui/location.rs`: the module and the page, the record's name big under it, `...` for
//!   File's old items: Options and About), then Home, Reports and View (`ui/ribbon.rs`).
//! - The body is the page the views route to: a record table (azul's DataTable) or a record's
//!   page, a form, the reports, the depreciation run, the CSV import. The Preview (`ui/preview.rs`)
//!   shows the selected record of a table and nothing else (its schedule, log, properties are
//!   behind (?) buttons); on a phone it is the bottom pane, and the selection and the Preview
//!   follow the row at the TOP EDGE of the table while it scrolls (`follow.rs`).
//! - The footer is the status line. A phone's quick-action sheet (`ui/sheet.rs`) lies over it all.
//! - The Options and the About are the kit's settings page under a title row: `...` of the
//!   location opens it, as the Help row of the sidebar opens it at the shortcuts.
//!
//! The window is made for the right hand and AzERP decides no side of its own: the sidebar's edge
//! and the Preview's dock are the widget family's, read from one `Handedness` there.
//!
//! What AzERP keeps of its own, beside the kit's shell: what a choice on a phone does to the
//! drawer ([`after_choice`]), and the form the widgets of the window are built for ([`form_for`]).

use azul::{
    callbacks::{CloseGuardDirtyCheckCallbackType, CloseGuardOnEventCallbackType},
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    widgets::{CloseGuard, FormFactor, SidebarState},
};
use azul_appkit::{l10n::t, shell, ui as kit};

use super::{
    delete_question, dirty_check, form, login, on_close_requested, on_guard, on_key, page, preview, ribbon, sheet,
    sidebar, status_bar, Erp,
};
use crate::{access::Gate, ids, metrics};

/// The form the widgets of the window are built for: the answer of the kit's one phone rule
/// ([`shell::is_phone`]) as the layout pass stored it.
#[must_use]
pub(crate) const fn form_for(phone: bool) -> FormFactor {
    if phone {
        FormFactor::Phone
    } else {
        FormFactor::Desktop
    }
}

/// Whether the window is a phone's now. The kit's rule is asked while a DOM is built (a resize
/// across the width builds it again); an event handler asks this: what the last layout pass said.
#[must_use]
pub(crate) fn phone_now(s: &Erp) -> bool {
    s.phone
}

/// The sidebar's state after a choice on a phone: choosing a page closes the drawer.
#[must_use]
pub(crate) const fn after_choice(state: SidebarState, phone: bool) -> SidebarState {
    match (state, phone) {
        (SidebarState::Expanded, true) => SidebarState::Rail,
        (other, _) => other,
    }
}

/// The window's DOM below the body element: the frame of the page, or the settings page under its
/// title row; the delete question and a modal form over either; the close guard of an open form.
pub(crate) fn window(s: &mut Erp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    // Nobody is signed in: the set-up, the login or the wait for the database, and nothing else.
    if s.access.gate != Gate::Open {
        return ShellThemeScope::create(login::screen(s, app, info))
            .with_accent(ShellThemeAccent::Slate)
            .body();
    }
    let inner = if kit::settings_open(&s.kit) {
        settings_window(s, info)
    } else {
        frame(s, app, info)
    };
    let mut column = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;",
        )
        .with_child(inner);
    if let Some(modal) = form::modal(s, app) {
        column.add_child(modal);
    }
    if let Some(question) = delete_question(s, app) {
        column.add_child(question);
    }
    // A form with edits is not lost to the close button: the guard asks.
    let content = if s.state.form.is_some() {
        CloseGuard::create(column, "")
            .with_question(t("azerp-close-question"), t("azerp-close-text"))
            .with_labels(
                t("azerp-save"),
                t("azerp-close-discard"),
                t("kit-button-cancel"),
            )
            .with_dirty_check(app.clone(), dirty_check as CloseGuardDirtyCheckCallbackType)
            .with_asking(s.asking)
            .with_on_event(app.clone(), on_guard as CloseGuardOnEventCallbackType)
            .dom()
    } else {
        column
    };
    ShellThemeScope::create(content)
        .with_accent(ShellThemeAccent::Slate)
        .body()
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app.clone(),
            on_close_requested,
        )
}

/// The Options and the About: the kit's settings page under a title row (the window is moved by
/// the row; there is no ribbon to move it by), kept clear of the system bars on a phone.
fn settings_window(s: &Erp, info: &LayoutCallbackInfo) -> Dom {
    shell::clear_of_bars(
        Dom::create_div()
            .with_css(
                "display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;",
            )
            .with_child(kit::title_row(crate::SPEC.name))
            .with_child(
                Dom::create_div()
                    .with_id(ids::SETTINGS)
                    .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
                    .with_child(kit::settings_page(&s.kit, Vec::new())),
            ),
        info,
    )
}

/// The frame of the page.
fn frame(s: &mut Erp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    // the user's text size: reading it makes a change of it build the window again
    s.text_scale = metrics::text_scale_of(
        info.get_accessibility_preferences()
            .text_scale
            .into_option(),
    );
    // the kit's one phone rule, asked while the DOM is built; the handlers read the answer
    let phone = shell::is_phone();
    // where the window starts in this form (a phone with the drawer shut, a desktop with the modules
    // showing): at the first layout and wherever a resize crosses between the two
    shell::follow_form_factor(&mut s.form_seen, &mut s.sidebar, phone);
    s.phone = phone;

    // The sidebar first: the shell lays the tab strip out around it and keeps the frame clear of
    // the window's controls and the system's bars.
    let sidebar = azul_appkit::frame::sidebar_in_window(sidebar::sidebar(s, app), info);
    let layout = shell::Shell::new(info, sidebar, phone);
    let header = ribbon::ribbon(s, app, &layout.strip);

    // The page's pane is as wide as the shell leaves it less the rail beside it and the Preview:
    // what a phone's columns and the charts fill. Its HEIGHT is the layout's: the table sits in a
    // flex child of the column that holds the chrome and renders its rows into the box it gets.
    let preview_shown = preview::shown(s);
    let docked = metrics::preview_width(preview::clamped_size(s.preview_size), preview_shown, phone);
    s.pane_width = metrics::pane_width(layout.main_width, layout.strip.content_inset, docked);
    let body = page(s, app, phone);
    let preview = preview_shown.then(|| preview::preview(s, app));
    let sheet = sheet::sheet(s, app, phone);
    layout.frame(header, body, status_bar(s), preview, sheet, ids::FRAME)
}

#[cfg(test)]
#[path = "frame_test.rs"]
mod frame_test;
