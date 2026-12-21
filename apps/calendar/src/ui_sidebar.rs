//! The main window's sidebar (azul's `Sidebar`): the calendars as coloured check rows - a box in
//! the calendar's colour, its name, "Add a calendar" at the end - and under them the open tasks of
//! the shared task store, also as check rows. What the sidebar shows and what its tags mean is
//! `nav.rs`; this file turns it into widgets and runs what the sidebar reports.
//!
//! Expanded on a desktop, its header is the date navigator (the month, today ringed, the days the view shows
//! lit); collapsed it is the 18 px rail: Today and, nearest the thumb, New Appointment at the
//! bottom, then the status slot (a pie for the meeting links the meeting server has registered)
//! and the toggle. On a phone the drawer pushes the window aside; adding a calendar closes it.

use azul::{
    callbacks::SidebarOnEventCallbackType,
    prelude::*,
    widgets::{
        DatePicker, DatePickerState, DatePickerWeekStart, Sidebar, SidebarEvent, SidebarEventKind, SidebarState,
        SidebarSurface,
    },
};
use azul_appkit::{
    l10n::{label, t},
    sidebar::{self as kit_sidebar, Place},
    sidebar_rules::{Plan, Row, Section, Status, Tone, Tool, User},
};
use chrono::Datelike;

use crate::{
    args::BackstagePage,
    calendars::Colour,
    chrome, editor_ui, ids,
    nav::{self, LinkTone, NavRow, NavTarget, Quick},
    ui_frame, views, CalState,
};

/// The sidebar of the window now. `dark`: the window is in the dark mode, so a calendar's box
/// takes the dark twin of its colour. `phone`: a phone's drawer has no date navigator (its days are
/// 28 dp squares, far under a finger; the location's pen goes to a date and the month's cells are a
/// tap away).
pub(crate) fn sidebar(s: &CalState, app: &RefAny, dark: bool, phone: bool) -> Sidebar {
    let calendars: Vec<(String, Colour, bool)> = s
        .calendars
        .iter()
        .map(|c| (crate::calendar_name(c), c.colour, !s.hidden.contains(&c.id)))
        .collect();
    let left_out = nav::calendars_left_out(calendars.len());
    if left_out > 0 {
        eprintln!(
            "[azcalendar] the sidebar lists {} calendars: {left_out} more are left out",
            nav::MAX_CALENDAR_ROWS
        );
    }
    let titles: Vec<String> = chrome::open_tasks(s)
        .into_iter()
        .map(|i| s.tasks[i].title.clone())
        .collect();
    let sections: Vec<Section> = nav::plan(&nav::NavInput {
        calendars: &calendars,
        tasks: &titles,
        calendars_title: t("azcalendar-my-calendars"),
        tasks_title: t("azcalendar-tasks-section"),
        add_calendar: t("azcalendar-add-a-calendar"),
    })
    .iter()
    .map(|section| Section::fixed(section.title.as_str(), section.rows.iter().map(|nav_row| row(nav_row, dark)).collect()))
    .collect();
    // the app's plan, built by the one builder of the Azlin apps (`apps/SIDEBAR.md`)
    let plan = Plan {
        label: "azcalendar-navigation-pane-label".to_string(),
        dom_id: ids::SIDEBAR.as_str().to_string(),
        sections,
        tools: tools(),
        statuses: statuses(s),
        help: "azcalendar-file-about".to_string(),
        user: User::default(),
    };
    let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
    let mut sidebar = kit_sidebar::build(&plan, &place, app, on_sidebar as SidebarOnEventCallbackType)
        // the date navigator needs its seven columns
        .with_expanded_width(EXPANDED_WIDTH);
    if !phone {
        sidebar = sidebar.with_header(date_navigator(s, app));
    }
    sidebar
}

/// The expanded sidebar's width on a desktop, px: wide enough for the month of the navigator.
const EXPANDED_WIDTH: f32 = 268.0;

/// A row of the app's plan as a row of the sidebar's. None is a button of the rail: the calendars are
/// ticked in the drawer, the rail is for what is quick.
fn row(row: &NavRow, dark: bool) -> Row {
    Row {
        tag: row.tag,
        label: row.label.clone(),
        icon: row.icon,
        mark: row.checked,
        tint: row.colour.map(|colour| nav::rgb_of(colour, dark)),
        in_rail: false,
        ..Row::default()
    }
}

// ---- the date navigator ----

/// The date navigator: the month it shows, inline, today ringed, the days the view shows lit
/// (`DatePicker::with_range`), the view's day selected when it is in that month.
fn date_navigator(s: &CalState, app: &RefAny) -> Dom {
    let (year, month) = s.nav_month;
    let day = if (s.anchor.year(), s.anchor.month()) == (year, month) {
        s.anchor.day()
    } else {
        0
    };
    let state = |d: chrono::NaiveDate| DatePickerState {
        year: d.year().max(1) as u32,
        month: d.month(),
        day: d.day(),
    };
    let (first, last) = views::visible_range(s.view, s.anchor);
    DatePicker::create(year.max(1) as u32, month, day)
        .with_inline(true)
        // The calendar's weeks run Monday to Sunday: so do the navigator's rows.
        .with_week_start(DatePickerWeekStart::Monday)
        .with_today(s.today.year().max(1) as u32, s.today.month(), s.today.day())
        .with_range(state(first), state(last))
        .with_accessibility_name(label("azcalendar-date-navigator"))
        .with_on_change(app.clone(), on_nav_date)
        .dom()
        .with_id(ids::DATE_NAVIGATOR)
}

/// The date navigator: a day picked moves the view there; the arrows turn the navigator's month
/// and leave the view where it is.
extern "C" fn on_nav_date(mut data: RefAny, _info: CallbackInfo, state: DatePickerState) -> Update {
    let Some(date) = crate::picked(state) else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let month = (date.year(), date.month());
    if month == s.nav_month {
        s.set_anchor(date);
        // on a phone the day chosen is what the drawer was opened for
        let phone = ui_frame::phone_now(&s);
        s.sidebar = ui_frame::after_choice(s.sidebar, phone);
    } else {
        s.nav_month = month;
    }
    Update::RefreshDom
}

// ---- the status slot ----

/// The pie's tone for what the links' state means.
#[must_use]
pub(crate) const fn pie_tone(tone: LinkTone) -> Tone {
    match tone {
        LinkTone::Good => Tone::Good,
        LinkTone::Busy => Tone::Busy,
        LinkTone::Warning => Tone::Warning,
        LinkTone::Danger => Tone::Danger,
    }
}

/// What the status slot holds: the pie of the meeting links. The slot is the app's data: with no
/// event that has a link there is nothing to say and the slot is empty.
fn statuses(s: &CalState) -> Vec<Status> {
    let total = s.events.iter().filter(|e| e.meeting.is_some()).count();
    let failed = !s.sync_error.is_empty();
    match nav::link_status(total, s.pending_links(), s.syncing.len(), failed) {
        Some(status) => vec![
            Status::pie(t("azcalendar-status-links-label"), status.fraction, pie_tone(status.tone))
                .with_text(format!("{} %", status.percent))
                .with_detail(chrome::sync_status(s)),
        ],
        None => Vec::new(),
    }
}

// ---- the quick-access buttons ----

/// The rail's quick-access buttons: Today, then New Appointment nearest the thumb.
fn tools() -> Vec<Tool> {
    nav::QUICK
        .iter()
        .enumerate()
        .map(|(i, (name, icon, _))| Tool::plain(i, *name, *icon))
        .collect()
}

// ---- what the sidebar reports ----

/// Every report of the sidebar: a row chosen, the toggle, Help, a quick-access button.
extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    if event.kind == SidebarEventKind::QuickAction {
        return match nav::quick_of(event.tag) {
            Some(Quick::Today) => chrome::on_today(data, info),
            Some(Quick::NewEvent) => editor_ui::open_new(&mut data, &mut info, false),
            None => Update::DoNothing,
        };
    }
    let Some(mut s) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let phone = ui_frame::phone_now(&s);
    match event.kind {
        SidebarEventKind::RowClicked => match nav::target_of(event.tag) {
            Some(NavTarget::Calendar(index)) => {
                if !chrome::toggle_calendar(&mut s, index) {
                    return Update::DoNothing;
                }
            }
            Some(NavTarget::AddCalendar) => {
                chrome::open_backstage(&mut s, BackstagePage::Calendars);
                s.sidebar = ui_frame::after_choice(s.sidebar, phone);
            }
            Some(NavTarget::Task(index)) => {
                if !chrome::toggle_open_task(&mut s, index) {
                    return Update::DoNothing;
                }
            }
            None => return Update::DoNothing,
        },
        // a calendar pressed and held: its page (rename, recolour, remove)
        SidebarEventKind::RowLongPressed => {
            if !matches!(nav::target_of(event.tag), Some(NavTarget::Calendar(_))) {
                return Update::DoNothing;
            }
            chrome::open_backstage(&mut s, BackstagePage::Calendars);
        }
        // the toggle, the 16 px handle, a swipe from the rail, a tap on the pushed-aside view
        SidebarEventKind::StateChanged => {
            s.sidebar = event.state;
            // a desktop remembers the sidebar collapsed or open; a phone's drawer is for now
            if !phone {
                let folded = event.state != SidebarState::Expanded;
                chrome::set_navigation(&mut s, !folded);
            }
        }
        SidebarEventKind::HelpClicked => {
            chrome::open_backstage(&mut s, BackstagePage::About);
            s.sidebar = ui_frame::after_choice(s.sidebar, phone);
        }
        _ => return Update::DoNothing,
    }
    Update::RefreshDom
}
