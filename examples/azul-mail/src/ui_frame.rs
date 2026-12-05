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
//! |    | status bar: items, unread, sync   |      | search of the folder     |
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
//! - The footer is the status bar on a desktop and the search of the folder on a phone (the
//!   wireframe's command line, `ui_main::phone_footer`). A phone's quick-action sheet
//!   (`ui_sheet`) lies over it all.
//! - File's old pages (Info, Print, Help, Options, Exit) are the backstage: `...` of the location
//!   opens it under the tab strip ([`backstage_frame`]).

use azul::{
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    widgets::{AppFrame, FormFactor, SidebarState},
};

use azul_appkit::{
    l10n::label,
    shell::{self, Shell, Strip},
};

use crate::{ids, ui_backstage, ui_main, ui_preview, ui_sheet, ui_sidebar, MailApp};

/// The environment variable that asks for the phone's layout (`phone`) or the desktop's
/// (`desktop`) whatever the window is: what the scenarios and the pictures of a desktop window
/// use for the phone preset.
pub(crate) const FORM_VAR: &str = "AZMAIL_FORM";

/// The width of a To-Do bar beside the list on a desktop, px.
pub(crate) const TODO_WIDTH: f32 = 252.0;

/// The narrowest window that has room for the To-Do bar beside the list and the Preview, px: a
/// phone held sideways (915 pt) has not, and the list is what it is for.
pub(crate) const TODO_MIN_WINDOW: f32 = 1_000.0;

/// Whether the To-Do bar stands beside the list: it is switched on (View > To-Do Bar), the mail is
/// shown, the window is no phone's and is wide enough for it.
#[must_use]
pub(crate) fn shows_todo(on: bool, module: usize, phone: bool, window_width: f32) -> bool {
    on && module == 0 && !phone && window_width >= TODO_MIN_WINDOW
}

/// The form `AZMAIL_FORM` asks for: `phone`, `desktop` (any case), else the window decides.
#[must_use]
pub(crate) fn form_of(value: Option<&str>) -> FormFactor {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("phone") => FormFactor::Phone,
        Some("desktop") => FormFactor::Desktop,
        _ => FormFactor::Auto,
    }
}

/// Whether this build runs on a touch platform.
#[must_use]
pub(crate) const fn touch_platform() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

/// Whether the window being built is a phone's: `Phone` and `Desktop` as `AZMAIL_FORM` asked, and
/// `Auto` by the engine's one rule (a touch platform or a window that simulates a phone, narrower
/// than 600 dp), the rule every widget of the frame follows. Asked while the DOM is built: a
/// resize across the line builds it again. An event handler asks [`phone_now`].
#[must_use]
pub(crate) fn phone_of(form: FormFactor) -> bool {
    form.resolved() == FormFactor::Phone
}

/// Whether the window is a phone's now (what an event handler asks: the answer of the last
/// layout).
#[must_use]
pub(crate) const fn phone_now(s: &MailApp) -> bool {
    s.phone
}

/// The sidebar's state at the start: a phone starts with the drawer shut (the rail), a desktop as
/// it was left (`nav_collapsed`: the rail), the widget's default being the rail for an app that
/// remembers nothing. A touch platform whose width is not known yet starts as a phone does.
#[must_use]
pub(crate) fn initial_sidebar(form: FormFactor, touch: bool, nav_collapsed: bool) -> SidebarState {
    match form {
        FormFactor::Phone => SidebarState::Rail,
        FormFactor::Desktop => {
            if nav_collapsed {
                SidebarState::Rail
            } else {
                SidebarState::Expanded
            }
        }
        FormFactor::Auto => {
            if touch || nav_collapsed {
                SidebarState::Rail
            } else {
                SidebarState::Expanded
            }
        }
    }
}

/// The sidebar's state after a choice on a phone: choosing a folder closes the drawer.
#[must_use]
pub(crate) const fn after_choice(state: SidebarState, phone: bool) -> SidebarState {
    match (state, phone) {
        (SidebarState::Expanded, true) => SidebarState::Rail,
        (other, _) => other,
    }
}

/// Settles the sidebar for the layout being built: decided anew at the first layout and whenever the
/// window crosses between a phone's layout and a desktop's, so a drawer left open on a desktop does
/// not push a phone's list off its screen, and a window that was widened has its sidebar as it was
/// left (`rail_by_choice`: the person collapsed it, or the device is a touch one, whose wide window
/// is a landscape phone or a tablet: the rail until it is opened). Inside one form the person's own
/// choice stays. Returns whether it decided anew. `seen` is the form it last decided for, `None`
/// before the first layout.
pub(crate) fn follow_form(
    seen: &mut Option<bool>,
    sidebar: &mut SidebarState,
    phone: bool,
    rail_by_choice: bool,
) -> bool {
    if *seen == Some(phone) {
        return false;
    }
    *seen = Some(phone);
    *sidebar = if phone || rail_by_choice {
        SidebarState::Rail
    } else {
        SidebarState::Expanded
    };
    true
}

/// The tab the window shows when it is decided for a form: a phone starts on File, which is the
/// location (the band with the mailbox and the folder, as the wireframe has it and AzDrive
/// starts), a desktop on Home, where the ribbon's commands are.
#[must_use]
pub(crate) const fn start_tab(phone: bool) -> usize {
    if phone {
        0
    } else {
        1
    }
}

/// The main window's DOM below the body element: the frame of the mail view, or File's backstage
/// under the tab strip; the About box over either.
pub(crate) fn window(s: &MailApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let frame = match s.backstage {
        Some(page) => backstage_frame(s, app, info, page),
        None => frame(s, app, info),
    };
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(frame);
    if s.about_open {
        column.add_child(ui_main::about_dialog(app));
    }
    ShellThemeScope::create(column)
        .with_accent(ShellThemeAccent::Blue)
        .dom()
}

/// The frame of the mail view: the kit's `Shell` lays out the sidebar, the strip the ribbon stands
/// in (on a phone that draws under its bars: the status bar's band, round the camera) and what the
/// window keeps clear of (the cutout, the gesture bar, the keyboard), and puts the pieces into the
/// family's `AppFrame`.
fn frame(s: &MailApp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let phone = s.phone;
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(s, app), info);
    let shell = Shell::new(info, sidebar, phone);
    let header = ui_main::ribbon(s, app, false, &shell.strip);

    // the body: the message list (the ban banner over it), and on a desktop the To-Do bar beside it
    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
                // the list's landmark: its name for a screen reader (the shell gave it before)
                .with_accessibility_name(label("azmail-message-list"))
                .with_child(ui_main::message_list(s, app)),
        );
    if shows_todo(s.show_todo, s.module, phone, info.get_window_width()) {
        list.add_child(
            Dom::create_div()
                .with_css(format!(
                    "display: flex; flex-direction: column; flex-shrink: 0; width: {TODO_WIDTH}px; min-height: 0px; \
                     border-left: 1px solid system:separator;"
                ))
                .with_child(ui_main::todo_bar(s, app)),
        );
    }
    let mut body = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;");
    if let Some(bar) = ui_main::ban_bar(s) {
        body.add_child(bar);
    }
    body.add_child(list);

    shell.frame(
        header,
        body,
        ui_main::status_bar(s, app, phone),
        ui_preview::preview(s, app),
        ui_sheet::sheet(s, app, phone),
        ids::FRAME,
    )
}

/// File's backstage: the tab strip stays on top (File lit, its band hidden), the page under it
/// fills the window. No sidebar: the strip is what the window is moved by. On a phone that draws
/// under its bars the whole page keeps clear of them.
fn backstage_frame(s: &MailApp, app: &RefAny, info: &LayoutCallbackInfo, page: usize) -> Dom {
    let width = info.get_window_width();
    let insets = azul_appkit::ui::title_insets(info);
    let strip = Strip {
        left: insets.left,
        right: insets.right,
        width: width.max(1.0),
        phone: s.phone,
        content_inset: 0.0,
        band: None,
    };
    let header = ui_main::ribbon(s, app, true, &strip);
    // the container the office shell gave the backstage: the page fills what the strip leaves
    let body = Dom::create_div()
        .with_id(ids::BACKSTAGE)
        .with_class("__azul-native-office-shell-backstage")
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;")
        .with_child(ui_backstage::backstage(s, app, page));
    shell::clear_of_bars(AppFrame::create(header, body).with_form(s.form).dom(), info)
}

#[cfg(test)]
#[path = "ui_frame_test.rs"]
mod ui_frame_test;
