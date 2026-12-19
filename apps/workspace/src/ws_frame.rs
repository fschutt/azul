//! The window of the workspace: azul's `AppFrame` with the sections in the sidebar, the views of
//! the open section as the tabs on top, the page of the open view as the body, a status line as the
//! foot, and the sheet that lies over it (a bottom sheet on a phone, a dialog on a desktop).
//!
//! ```text
//! desktop                                       phone
//! +---+---------------------------------+      +------------------------+
//! |   | Servers | Versions | Keys | ..     |      | [dns][upd][key][hist]  |
//! |Az |  Azlin Workspace                |      +-+----------------------+
//! |   |  Servers                        |      |r| the page of the view |
//! |Ov |---------------------------------|      |a|                      |
//! |Se | the page of the open view       |      |i|                      |
//! |Do |                                 |      |l+----------------------+
//! |.. |---------------------------------|      | 2 things to look at    |
//! |   | 2 things to look at             |      +------------------------+
//! +---+---------------------------------+
//! ```
//!
//! The sections and the tabs are `ws_nav`'s, the lines to look at are `ws_lines`'s, the pages are
//! the section files'. There is one function per page and no second layout for the phone: a page
//! asks `Ws::phone` where it differs.

use azul::{
    callbacks::{BottomSheetOnEventCallbackType, ModalOnCloseCallbackType, RibbonOnTabClickCallbackType, SidebarOnEventCallbackType},
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    widgets::{
        BottomSheet, BottomSheetEvent, BottomSheetEventKind, FormFactor, LocationBar, LocationCrumb, Modal, ModalState, PieTone, Ribbon,
        RibbonTab, SheetDetent, Sidebar, SidebarEvent, SidebarEventKind, SidebarRow, SidebarSection, SidebarStatus, SidebarSurface,
        TabStyle,
    },
};
use azul_appkit::{
    frame::sidebar_in_window,
    insets::Insets,
    l10n::{label, t, t_args, Arg},
    pieces,
    shell::{clear_of_bars, dress_ribbon, window_draws_under_the_bars, Shell, Strip},
};
use azworkspace_core::checks::Level;

use crate::{
    ws::Ws,
    ws_actions::{self, Act},
    ws_lines::{self, Line},
    ws_nav,
    ws_nav::{Section, View},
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
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(content);
    if !ws.phone {
        if let Some(modal) = ws_sheet::desktop(ws, app) {
            column.add_child(modal);
        }
    }
    // the About box (F1) is the window's, as it is on the other screens
    for modal in crate::modals(m, app) {
        column.add_child(modal);
    }
    ShellThemeScope::create(column).with_accent(ShellThemeAccent::Blue).body()
}

/// The window while the login is shown: the login screen and the modals of the window (the About box), nothing of
/// the workspace or of the other screens. The layout of the window picks this before any screen (`crate::shows`).
pub(crate) fn login_window(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(clear_of_bars(crate::ws_login_ui::screen(&m.ws, app), info));
    for modal in crate::modals(m, app) {
        column.add_child(modal);
    }
    ShellThemeScope::create(column).with_accent(ShellThemeAccent::Blue).body()
}

/// The frame: sidebar, tabs, page, foot, and a phone's sheet.
fn frame(m: &Manager, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let ws = &m.ws;
    let lines = ws.lines();
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the window's controls.
    let sidebar = sidebar_in_window(sidebar(ws, app, &lines), info);
    let shell = Shell::new(info, sidebar, ws.phone);
    let header = ribbon(ws, app, &shell.strip);
    let body = body(m, app, &lines);
    let sheet = if ws.phone { ws_sheet::phone(ws, app, info) } else { None };
    let footer = footer(ws, &lines);
    shell.frame(header, body, footer, None, sheet, s(FRAME))
}

// ---- the sidebar ----

/// The sidebar: the sections, each with a mark when something in it needs a look; the foot counts
/// what there is to look at.
fn sidebar(ws: &Ws, app: &RefAny, lines: &[Line]) -> Sidebar {
    let levels = ws_lines::section_levels(lines);
    let rows: Vec<SidebarRow> = ws_nav::rows(ws.section, &levels)
        .iter()
        .map(|row| {
            let mut built = SidebarRow::create(label(row.name))
                .with_icon(row.icon)
                .with_tag(row.tag)
                .with_selected(row.selected)
                .with_in_rail(true)
                .with_dom_id(s(row.id));
            if let Some((icon, words)) = row.state {
                built = built.with_status(s(icon), s(&t(words)));
            }
            built
        })
        .collect();
    let mut sidebar = Sidebar::create()
        .with_sections(vec![SidebarSection::create(label("azworkspace-title")).with_rows(rows)])
        .with_label(label("azworkspace-sections"))
        .with_state(ws.sidebar)
        .with_surface(SidebarSurface::Theme)
        .with_form(form(ws))
        .with_dom_id(s("workspace-sidebar"))
        .with_on_event(app.clone(), on_sidebar as SidebarOnEventCallbackType);
    let count = ws_lines::to_look_at(lines);
    if count > 0 {
        let tone = if ws_lines::overall(lines) == Level::Fail { PieTone::Danger } else { PieTone::Warning };
        sidebar = sidebar.with_status(
            SidebarStatus::badge(t("azworkspace-status-label"), count.to_string(), tone)
                .with_detail(t_args("azworkspace-status-look", &[("count", Arg::from(count))])),
        );
    }
    sidebar
}

/// A row of the sidebar was chosen, or the sidebar was folded or opened.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    match event.kind {
        SidebarEventKind::RowClicked => match Section::from_tag(event.tag) {
            Some(section) => {
                let update = ws_actions::run(&mut data, &mut info, Act::Open(section));
                // a phone's drawer gives way to what was chosen in it
                if let Some(mut m) = data.downcast_mut::<Manager>() {
                    if m.ws.phone {
                        m.ws.sidebar = azul_appkit::shell::initial_sidebar(true);
                    }
                }
                update
            }
            None => Update::DoNothing,
        },
        SidebarEventKind::StateChanged => {
            if let Some(mut m) = data.downcast_mut::<Manager>() {
                m.ws.sidebar = event.state;
            }
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

// ---- the tabs ----

/// The big name of the band: the open section's name, or what the open view is about.
fn place(ws: &Ws) -> String {
    match (ws.section, ws.view()) {
        (Section::Overview, _) => t("azworkspace-section-overview"),
        (Section::Domains, View::Names) => ws_actions::current_domain(ws).unwrap_or_else(|| t(ws.view().name())),
        (Section::Servers, View::Servers) => ws
            .server_open
            .as_deref()
            .and_then(|id| ws.workspace.server(id))
            .map_or_else(|| t(ws.section.def().name), |server| server.name.clone()),
        (section, View::Mailboxes | View::Servers | View::Domains | View::Apps | View::Storage) => t(section.def().name),
        (_, view) => t(view.name()),
    }
}

/// The ribbon: one tab per view of the open section; each tab's band is the location.
fn ribbon(ws: &Ws, app: &RefAny, strip: &Strip) -> Dom {
    let crumb = if ws.section == Section::Overview { "azworkspace-title" } else { ws.section.def().name };
    let location = || {
        LocationBar::create(place(ws).as_str())
            .with_parent(LocationCrumb::create(label(crumb), 0))
            .with_editable(false)
            .with_form(form(ws))
            .dom()
    };
    let tabs: Vec<RibbonTab> = ws
        .views()
        .iter()
        .map(|view| RibbonTab::create(label(view.name())).with_icon(view.icon()).with_location(location()))
        .collect();
    // the tab of networks goes when the second network does: the open tab is the last one then
    let active = ws.tab.min(tabs.len().saturating_sub(1));
    let ribbon = Ribbon::create(tabs)
        .with_active_tab(active)
        .with_on_tab_click(app.clone(), on_tab as RibbonOnTabClickCallbackType)
        .with_tab_style(if strip.phone { TabStyle::TouchPills } else { TabStyle::Pills });
    dress_ribbon(ribbon, strip).dom_desktop().with_id(s("workspace-tabs"))
}

/// A tab was clicked: its view is shown.
extern "C" fn on_tab(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let last = m.ws.views().len() - 1;
    m.ws.tab = index.min(last);
    if m.ws.view() == View::Versions {
        // the tab looks again when it is opened
        m.ws.versions_at = 0;
    }
    if m.ws.view() == View::Sync {
        m.ws.sync.at = 0;
    }
    if m.ws.view() == View::Order {
        crate::ws_vm_picker::opened(&mut m.ws);
    }
    println!("AZWORKSPACE_TAB {} {}", m.ws.section.name(), m.ws.tab);
    Update::RefreshDom
}

// ---- the page ----

/// The page of the open view.
fn body(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let page = match ws.view() {
        View::Overview => crate::ws_overview::page(m, app, lines),
        View::Servers | View::Keys | View::Activity => crate::ws_servers::page(m, app, lines),
        View::Versions => crate::ws_versions::page(m, app),
        View::Domains | View::Names => crate::ws_domains::page(m, app, lines),
        View::Mailboxes | View::Setup | View::Health => crate::ws_mail::page(m, app, lines),
        View::Sync => crate::ws_sync::page(m, app),
        View::Sending => crate::ws_mail_sending::page(m, app),
        View::Order => crate::ws_vm_page::page(m, app),
        View::Reputation => crate::ws_mail_reputation::page(m, app),
        View::People | View::Groups | View::Permissions => crate::ws_people::page(m, app),
        View::Runners | View::Secrets | View::Agents | View::Compute => crate::ws_host_runners::page(m, app),
        View::Stores => crate::ws_secrets_ui::page(m, app),
        View::Pages | View::PagesVms | View::Links => crate::ws_host_pages::page(m, app),
        View::Apps | View::Channel => crate::ws_updates::page(m, app),
        View::Storage | View::Services | View::Language => crate::ws_settings::page(m, app),
        View::Graphs => crate::ws_graphs::page(m, app, lines),
        View::Alerts => crate::ws_alerts::page(m, app, lines),
        View::Networks => crate::ws_host_networks::page(m, app),
    };
    let mut column = vec![];
    if let Some(words) = &ws.notice {
        column.push(notice(app, &crate::ws_look::say(words)));
    }
    if ws.waits_for_keys() {
        column.push(keys_waiting(app));
    }
    column.push(page);
    pieces::column("flex-grow: 1; min-height: 0px; min-width: 0px;", column).with_id(s("workspace-body"))
}

/// The last thing to tell: a line over the page with a way to dismiss it. It is no error style:
/// most of what it says is an answer ("Saved in ...").
fn notice(app: &RefAny, text: &str) -> Dom {
    pieces::flex_row(
        "gap: 10px; padding: 8px 16px; background: rgba(127, 127, 127, 0.12); flex-shrink: 0;",
        vec![
            pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(text)),
            crate::ws_look::button(app, "azworkspace-dismiss", "workspace-dismiss", Act::Dismiss),
        ],
    )
    .with_id(s("workspace-notice"))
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

// ---- the foot ----

/// The foot: what needs a look and what is running. A workspace in which all is fine and no job runs has no foot.
fn footer(ws: &Ws, lines: &[Line]) -> Dom {
    let level = ws_lines::overall(lines);
    let count = ws_lines::to_look_at(lines);
    if count == 0 && ws.busy.is_none() {
        return Dom::create_div();
    }
    let said = if count == 0 { t("azworkspace-status-fine") } else { t_args("azworkspace-status-look", &[("count", Arg::from(count))]) };
    let mut row = vec![crate::ws_look::dot(level), pieces::text(said)];
    if let Some(busy) = &ws.busy {
        row.push(pieces::block("flex-grow: 1; text-align: right; opacity: 0.75;", pieces::text(crate::ws_look::say(&busy.words))));
    }
    pieces::flex_row(
        "gap: 8px; padding: 4px 14px; font-size: 13px; border-top: 1px solid system:separator; flex-shrink: 0;",
        row,
    )
    .with_id(s("workspace-footer"))
}

// ---- the sheet on a phone ----

/// The phone's sheet over the frame, drawn up by its grip.
pub(crate) fn bottom_sheet(content: Dom, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let insets = Insets::of(info);
    let under = window_draws_under_the_bars(info);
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
            m.ws.close_sheet();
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
    m.ws.close_sheet();
    Update::RefreshDom
}
