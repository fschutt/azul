//! The window of the workspace: azul's `AppFrame` with two sidebars as the navigation (the areas, and the pages of the open
//! one), a band that says where the window is, the page of the open view as the body, the foot
//! (`ws_foot`: what is open and what runs), and the sheet that lies over it (a bottom sheet on a phone, a dialog on a desktop).
//!
//! ```text
//! desktop                                       phone
//! +-----------+-------------------------+      +------------------------+
//! | WORKSPACE |  Mail                   |      | Mail                   |
//! | Overview  |  Health                 |      |  Health                |
//! | Servers   |-------------------------|      +------------------------+
//! | Mail    * | the page of the open    |      | the page of the view   |
//! |-----------| view                    |      |                        |
//! | MAIL      |                         |      +------------------------+
//! | Mailboxes |-------------------------|      | web-1: 2 updates [Show]|
//! | Health  * | web-1: 2 updates [Show] |      +------------------------+
//! | 4f2a 91c0 |                         |      | Menu  Overview  Mail ..|
//! +-----------+-------------------------+      +------------------------+
//! ```
//!
//! There are no tabs: AzWorkspace is a management app with two sidebars, one above the other. The upper one has the areas, the lower one
//! the pages of the area that is open; each folds at its heading, and what is closed is kept at the account. A phone has the areas in its
//! bar and both lists in the drawer, which stays open from the area to the page. The sidebar is the shared one (`azul_appkit::sidebar`): this file says what is in it (`ws_nav`'s tree, the account at
//! the foot with its settings and Sign out) and runs what it reports. The lines to
//! look at are `ws_lines`'s, the pages are the section files'. There is one function per page and no second layout
//! for the phone: a page asks `Ws::phone` where it differs.

use azul::{
    callbacks::{BottomSheetOnEventCallbackType, ModalOnCloseCallbackType, SidebarOnEventCallbackType},
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    widgets::{
        BottomSheet, BottomSheetEvent, BottomSheetEventKind, FormFactor, LocationBar, LocationCrumb, Modal, ModalState, SheetDetent,
        Sidebar, SidebarEvent, SidebarEventKind, SidebarSectionLayout, SidebarState, SidebarSurface,
    },
};
use azul_appkit::{
    frame::sidebar_in_window,
    insets::Insets,
    l10n::{label, t},
    pieces,
    shell::{clear_of_bars, window_draws_under_the_bars, Shell, Strip},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{self as plan, Plan, User},
    ui::title_insets,
};
use azworkspace_core::{
    checks::Level,
    sidebars::{Bar, Fold},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_access::{AccessAct, LastSave},
    ws_actions::{self, Act},
    ws_lines::{self, Line},
    ws_login::LoginAct,
    ws_nav,
    ws_nav::{Area, Section, View},
    ws_sheet, Manager,
};

/// The id of the frame.
const FRAME: &str = "workspace-frame";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The form the frame is built for.
fn form(ws: &Ws) -> FormFactor {
    if ws.phone {
        FormFactor::Phone
    } else {
        FormFactor::Desktop
    }
}

/// The window's DOM below the body element.
pub(crate) fn window(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let ws = &m.ws;
    let content = if ws.onboarding_open {
        clear_of_bars(crate::ws_onboard_ui::screen(m, app, info), info)
    } else {
        frame(m, app, info)
    };
    let mut column = Dom::create_div()
        .with_css("position: relative; display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(content);
    for line in below_setup(ws) {
        column.add_child(line);
    }
    if !ws.phone {
        if let Some(modal) = ws_sheet::desktop(ws, app) {
            column.add_child(modal);
        }
    }
    // the About box (F1) is the window's, as it is on the other screens
    for modal in crate::modals(m, app) {
        column.add_child(modal);
    }
    // the commands of the thing whose "..." was pressed on a phone
    if let Some(commands) = azul_appkit::commands::sheet::<Manager>(m, app) {
        column.add_child(commands);
    }
    held(m, app, column)
}

/// What stands below the first setup: work that could not be saved, and what another program sent, which opens after the setup.
fn below_setup(ws: &Ws) -> Vec<Dom> {
    if !ws.onboarding_open {
        return vec![];
    }
    let waits = crate::ws_waiting::line(ws).map(|line| pieces::block("padding: 8px 16px; flex-shrink: 0;", line));
    not_saved(ws, None).into_iter().chain(waits).collect()
}

/// The body of the window. On a desktop the question before it closes stands around it, also while the sign-in is shown: work that was
/// started before goes on behind it.
fn held(m: &Manager, app: &RefAny, column: Dom) -> Dom {
    if m.ws.phone {
        return ShellThemeScope::create(column).with_accent(ShellThemeAccent::Blue).body();
    }
    let guarded = Dom::create_div().with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;").with_child(crate::ws_close::guarded(m, app, column));
    ShellThemeScope::create(guarded).with_accent(ShellThemeAccent::Blue).body()
}

/// The window while the login is shown: the login screen and the modals of the window (the About box), nothing of
/// the workspace or of the other screens. The layout of the window picks this before any screen (`crate::shows`).
pub(crate) fn login_window(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let mut column = Dom::create_div()
        .with_css("position: relative; display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(clear_of_bars(crate::ws_login_ui::screen(&m.ws, app), info));
    if let Some(line) = not_saved(&m.ws, None) {
        column.add_child(line);
    }
    // Where the buttons of the window are at the right (not on a Mac) they lie over the picture: they get the window's ground.
    let insets = azul_appkit::ui::title_insets(info);
    if !m.ws.phone && insets.right > insets.left {
        let (width, height) = (insets.right, insets.height);
        column.add_child(Dom::create_div().with_css(format!(
            "position: absolute; top: 0px; right: 0px; width: {width}px; height: {height}px; background: system:window-background; border-bottom-left-radius: 6px;"
        )));
    }
    // the question before an app is removed waits behind the page, like everything else that asks for a yes
    column.add_child(crate::about(m, app));
    held(m, app, column)
}

/// The frame: sidebar, band, page, foot, and a phone's sheet.
fn frame(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let ws = &m.ws;
    let lines = ws.lines();
    // The sidebar first: the band starts where it leaves off and clears what it leaves of the window's controls.
    let sidebar = sidebar_in_window(sidebar(ws, app, &lines), info);
    let shell = Shell::new(info, sidebar, ws.phone);
    let header = header(ws, &shell.strip, info);
    let body = body(m, app, &lines);
    let sheet = if ws.phone { ws_sheet::phone(ws, app, info) } else { None };
    let footer = crate::ws_foot::foot(ws, app, &lines);
    shell.frame(header, body, footer, None, sheet, s(FRAME))
}

// ---- the sidebar ----

/// The account at the foot of the sidebar: the short id of the key that signed in, the settings, Sign out. A run
/// without a login (a sample) has no account and no user area.
pub(crate) fn user(ws: &Ws) -> User {
    let login = &ws.login;
    match login.signed_in_id().filter(|_| login.required) {
        Some(id) => User {
            label: crate::ws_accounts::title(&login.accounts, id),
            settings: t("azworkspace-section-settings"),
            sign_out: t("azworkspace-account-sign-out"),
        },
        None => User::default(),
    }
}

/// What the two sidebars hold: the areas, then the pages of the open one (`ws_shown`), and the account at the foot. A closed one marks at
/// its heading what is wrong in it; which row is open behind it says the widget. What runs is said in one place, the foot of the window
/// (`ws_foot`), and not here again.
pub(crate) fn sidebar_plan(ws: &Ws, lines: &[Line]) -> Plan {
    let levels = ws_lines::section_levels(lines);
    let rows = crate::ws_shown::tree(ws, lines, &levels);
    let area = ws.area();
    let worst = levels.iter().copied().max().unwrap_or(Level::Ok);
    let bar = |bar: Bar, title: String, rows: Vec<plan::Row>, level: Level| {
        let fold = ws.workspace.closed_bars.fold(bar);
        let (is_open, glyph) = match fold {
            Fold::Open => (true, None),
            Fold::Closed => (false, crate::ws_shown::glyph(level)),
        };
        plan::Section { dom_id: format!("workspace-bar-{}", bar.name()), glyph, ..plan::Section::folding(title, rows, is_open) }
    };
    let mut sections = vec![bar(Bar::Areas, t("azworkspace-title"), crate::ws_shown::area_rows(ws, &rows, &levels), worst)];
    let pages = crate::ws_shown::page_rows(ws, &rows, area);
    if !pages.is_empty() {
        sections.push(bar(Bar::Pages, t(area.name()), pages, crate::ws_shown::level_of(&levels, area)));
    }
    Plan {
        label: "azworkspace-sections".to_string(),
        dom_id: "workspace-sidebar".to_string(),
        sections,
        tools: Vec::new(),
        statuses: Vec::new(),
        help: String::new(),
        user: user(ws),
    }
}

/// The sidebar of the window now.
fn sidebar(ws: &Ws, app: &RefAny, lines: &[Line]) -> Sidebar {
    let place = Place { state: ws.sidebar, form: form(ws), surface: SidebarSurface::Theme };
    kit_sidebar::build(&sidebar_plan(ws, lines), &place, app, on_sidebar as SidebarOnEventCallbackType).with_section_layout(SidebarSectionLayout::Stacked)
}

/// What the sidebar reports: an area or a page chosen, one of the two sidebars opened or closed, the settings or Sign out of the user area,
/// the whole folded or opened. The choice of a page closes a phone's drawer; the one of an area with pages leaves it open for the second step.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::RowClicked && event.tag == ws_nav::ALL_TAG {
        // no page is chosen: a phone's drawer stays open
        return match data.downcast_mut::<Manager>() {
            Some(mut m) => {
                m.ws.listed = m.ws.listed.other();
                Update::RefreshDom
            }
            None => Update::DoNothing,
        };
    }
    let area = if event.kind == SidebarEventKind::RowClicked { Area::of_tag(event.tag) } else { None };
    let act = match event.kind {
        SidebarEventKind::RowClicked => match (area, ws_nav::of_tag(event.tag)) {
            (Some(area), _) => match data.downcast_ref::<Manager>() {
                Some(m) => Some(crate::ws_shown::way_into(&m.ws, area)),
                None => return Update::DoNothing,
            },
            (None, Some((section, Some(view)))) => Some(Act::OpenView(section, view)),
            (None, Some((section, None))) => Some(Act::Open(section)),
            (None, None) => return Update::DoNothing,
        },
        SidebarEventKind::SectionToggled => match Bar::ALL.get(event.index) {
            Some(bar) => Some(Act::FoldBar(*bar, if event.expand { Fold::Open } else { Fold::Closed })),
            None => return Update::DoNothing,
        },
        SidebarEventKind::UserSettingsClicked => Some(Act::Open(Section::Settings)),
        SidebarEventKind::UserSignOutClicked => Some(Act::Login(LoginAct::SignOut)),
        SidebarEventKind::StateChanged => None,
        _ => return Update::DoNothing,
    };
    let update = match act {
        Some(act) => ws_actions::run(&mut data, &mut info, act),
        None => Update::RefreshDom,
    };
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        let goes_on = area.is_some_and(|area| {
            let lines = m.ws.lines();
            let rows = crate::ws_shown::tree(&m.ws, &lines, &ws_lines::section_levels(&lines));
            !crate::ws_shown::page_rows(&m.ws, &rows, area).is_empty()
        });
        if !goes_on {
            m.ws.sidebar = kit_sidebar::after_report(m.ws.sidebar, &event, m.ws.phone);
        }
    }
    update
}

// ---- the band ----

/// The big name of the band: the open section's name, what the open view is about, or the flow that is shown.
fn place(ws: &Ws) -> String {
    if let Some(flow) = ws.flows.shown() {
        return t(flow.title());
    }
    match (ws.section, ws.view()) {
        (Section::Overview, View::Overview) => t("azworkspace-section-overview"),
        (Section::Domains, View::Names) => ws_actions::current_domain(ws).unwrap_or_else(|| t(ws.view().name())),
        (Section::Servers, View::Servers) => ws
            .server_open
            .as_deref()
            .and_then(|id| ws.workspace.server(id))
            .map_or_else(|| t(ws.section.def().name), |server| server.name.clone()),
        (_, View::Keys) => crate::ws_keys_ui::open_name(ws).unwrap_or_else(|| t(ws.view().name())),
        (section, View::Mail | View::Servers | View::Domains | View::Updates) => t(section.def().name),
        (_, view) => t(view.name()),
    }
}

/// The band over the page: where the window is (the section, then the open page). The window has no title bar, so
/// the band is what moves it, and it keeps clear of the window's controls and of a phone's status bar.
fn header(ws: &Ws, strip: &Strip, info: &LayoutCallbackInfo) -> Dom {
    let place = place(ws);
    // a page that is its section (Overview, Servers) stands under the app's name, any other under its section's, which in an area of its
    // own has the name of the area
    let area = ws.area();
    let above = if area.main() == ws.section { area.name() } else { ws.section.def().name };
    let crumb = if place == t(ws.section.def().name) { "azworkspace-title" } else { above };
    let location = LocationBar::create(place.as_str())
        .with_parent(LocationCrumb::create(label(crumb), 0))
        .with_editable(false)
        .with_form(form(ws))
        .dom();
    let top = if window_draws_under_the_bars(info) { Insets::of(info).top } else { 0.0 };
    let height = if ws.phone { 0.0 } else { title_insets(info).height };
    pieces::flex_row(
        &format!(
            "flex-shrink: 0; box-sizing: border-box; min-height: {min}px; padding: {top}px {right}px 0px {left}px; \
             border-bottom: 1px solid system:separator; -azul-app-region: drag;",
            min = height + top,
            right = strip.right.max(0.0),
            left = strip.left.max(0.0),
        ),
        vec![pieces::block("flex-grow: 1; min-width: 0px;", location)],
    )
    .with_id(s("workspace-header"))
}

// ---- the page ----

/// The body: the page of the open view, or the flow in its place.
fn body(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    // the saved workspace is of a newer version: it is not shown as an empty one, and nothing is changed or saved
    if let Some(words) = &m.ws.unreadable {
        return crate::ws_look::frame_page("workspace-page-unreadable", vec![crate::ws_look::card("workspace-unreadable", vec![crate::ws_look::plain(&crate::ws_look::say(words))])]);
    }
    let ws = &m.ws;
    let page = crate::ws_flow::on_show(m, app).unwrap_or_else(|| page(m, app, lines));
    let mut column = vec![];
    column.extend(not_saved(ws, Some(crate::ws_look::button(app, "azworkspace-access-again", "workspace-save-again", Act::Access(AccessAct::Tick)))));
    if let Some(words) = ws.notice.as_ref().filter(|_| !ws_sheet::is_open(ws) && !crate::has_id(&page, crate::ws_group_sheets::SAID)) {
        column.push(notice(app, words));
    }
    column.extend(crate::ws_half::strip(ws, app));
    if ws.waits_for_keys() && ws.flows.shown().is_none() {
        column.push(keys_waiting(app));
    }
    if let Some(line) = crate::ws_waiting::line(ws).filter(|_| !ws_sheet::is_open(ws)) {
        column.push(pieces::block("padding: 8px 16px; flex-shrink: 0;", line));
    }
    column.push(page);
    pieces::column("flex-grow: 1; min-height: 0px; min-width: 0px;", column).with_id(s("workspace-body"))
}

/// The page of the open view.
fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    match ws.view() {
        View::Overview => crate::ws_overview::page(m, app, lines),
        View::Servers => crate::ws_servers::page(ws, app),
        View::Keys => crate::ws_keys_ui::page(ws, app),
        View::Domains | View::Names => crate::ws_domains::page(m, app, lines),
        View::Mail | View::Mailboxes | View::Health => crate::ws_mail::page(m, app, lines),
        View::Sync => crate::ws_sync::page(m, app),
        View::Sending => crate::ws_mail_sending::page(m, app),
        View::Reputation => crate::ws_mail_reputation::page(m, app),
        View::People | View::Groups | View::Permissions => crate::ws_people::page(m, app),
        View::Runners | View::Secrets | View::Agents => crate::ws_host_runners::page(m, app),
        View::Runs => crate::ws_runs_ui::page(m, app),
        View::Stores => crate::ws_secrets_ui::page(m, app),
        View::Times => crate::ws_host_times::page(m, app),
        View::CiJobs => crate::ws_ci_ui::page(m, app),
        View::Pages | View::Links => crate::ws_host_pages::page(m, app),
        View::SiteVisitors | View::SiteLoad | View::SiteMonitor | View::SiteVersions | View::SiteHealth | View::SiteChanges | View::SiteKeys => crate::ws_host_site::page(m, app),
        View::Requests => crate::ws_host_requests::page(&m.ws, app),
        View::Databases => crate::ws_host_databases::page(m, app),
        View::Fleet => crate::ws_host_fleet::page(m, app),
        View::Updates => crate::ws_area::updates(m, app, lines),
        View::Apps => crate::ws_updates::apps_page(m, app),
        View::General | View::Account | View::Notices | View::Channel | View::Storage | View::Advanced => crate::ws_settings::page(m, app),
        View::Graphs => crate::ws_graphs::page(m, app, lines),
        View::Alerts => crate::ws_alerts::page(m, app, lines),
        View::Networks => crate::ws_host_networks::page(m, app),
    }
}

/// The last thing to tell: a line over the page with a way to dismiss it. It is no error style:
/// most of what it says is an answer ("Saved in ...").
fn notice(app: &RefAny, words: &Words) -> Dom {
    let mut row = vec![pieces::block("flex-grow: 1; font-size: 13px; user-select: text;", pieces::text(crate::ws_look::say(words)))];
    if words.key == crate::ws_lock::TOLD {
        row.push(crate::ws_look::button(app, "azworkspace-section-settings", "workspace-notice-settings", Act::Open(Section::Settings)));
    }
    row.push(crate::ws_look::button(app, "azworkspace-dismiss", "workspace-dismiss", Act::Dismiss));
    pieces::flex_row("gap: 10px; padding: 8px 16px; background: rgba(127, 127, 127, 0.12); flex-shrink: 0;", row).with_id(s("workspace-notice"))
}

/// The workspace is not on the disk: the line stays until it is, whatever is pressed. `again` is the button, where somebody may press it.
fn not_saved(ws: &Ws, again: Option<Dom>) -> Option<Dom> {
    let why = match &ws.access_ui.last_save {
        LastSave::Failed { why, .. } => why,
        LastSave::Kept => return None,
    };
    let mut row = vec![pieces::block("flex-grow: 1; font-size: 13px; user-select: text;", pieces::text(crate::ws_look::say(why).as_str()))];
    row.extend(again);
    Some(pieces::flex_row("gap: 10px; padding: 8px 16px; background: rgba(127, 127, 127, 0.12); flex-shrink: 0;", row).with_id(s("workspace-not-saved")))
}

/// The line over a page whose first look needs the saved keys: nothing was read at the start, and the
/// button reads them (the system may ask to unlock its keyring then).
fn keys_waiting(app: &RefAny) -> Dom {
    pieces::flex_row(
        "gap: 10px; padding: 8px 16px; background: rgba(127, 127, 127, 0.12); flex-shrink: 0;",
        vec![
            pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(t("azworkspace-keys-waiting").as_str())),
            crate::ws_look::primary(app, "azworkspace-keys-read", "workspace-keys-read", Act::ReadKeys),
        ],
    )
    .with_id(s("workspace-keys-waiting"))
}

// ---- the sheet on a phone ----

/// The phone's sheet over the frame, drawn up by its grip.
pub(crate) fn bottom_sheet(content: Dom, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let insets = Insets::of(info);
    let under = window_draws_under_the_bars(info);
    // the words of a sheet keep away from the edges of the screen
    let content = Dom::create_div().with_css("display: flex; flex-direction: column; padding: 0px 12px; box-sizing: border-box; width: 100%; min-width: 0px;").with_child(content);
    BottomSheet::create(content)
        .with_label(label("azworkspace-sheet"))
        .with_grip_label(label("azworkspace-sheet-grip"))
        .with_detent(SheetDetent::Half)
        .with_lowest(SheetDetent::Collapsed)
        .with_highest(SheetDetent::Full)
        .with_container_height(info.get_window_height())
        .with_collapsed_height(0.0)
        .with_top_margin(48.0)
        .with_bottom_inset(if under { insets.lift() } else { 0.0 })
        .with_safe_bottom(if under { insets.bottom_clear() } else { 0.0 })
        .with_grab_height(40.0)
        .with_on_event(app.clone(), on_sheet as BottomSheetOnEventCallbackType)
        .dom()
        .with_id(s("workspace-sheet"))
}

/// The sheet was let go: let down to its lowest it closes.
extern "C" fn on_sheet(mut data: RefAny, _info: CallbackInfo, event: BottomSheetEvent) -> Update {
    if event.kind == BottomSheetEventKind::Settled && matches!(event.detent, SheetDetent::Collapsed) {
        if let Some(mut m) = data.downcast_mut::<Manager>() {
            m.ws.close_top();
        }
        return Update::RefreshDom;
    }
    Update::DoNothing
}

/// A desktop's sheet: a dialog over the window.
pub(crate) fn dialog(title: &str, content: Dom, app: &RefAny) -> Dom {
    Modal::create(content)
        .with_title(s(title))
        .with_open(true)
        .with_on_close(app.clone(), on_modal_close as ModalOnCloseCallbackType)
        .dom()
        .with_id(s("workspace-dialog"))
}

extern "C" fn on_modal_close(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.ws.close_top();
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_frame_test.rs"]
mod ws_frame_test;
