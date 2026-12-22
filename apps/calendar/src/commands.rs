//! The commands of AzCalendar's search and command bar: row 3 of the Home tab (azlin-appkit's `command_bar`).
//!
//! The bar searches the events: the title, the place, the notes and the people. Enter finds the next one; the view goes to its day and
//! the Preview shows it. A leading `/` lists the commands. A command runs the same code as the button of the ribbon. What only needs the
//! state runs at once. What needs the window's data again (the editor, Join meeting, Delete) is queued: the bar calls
//! [`BarHost::run`] while the state is borrowed, and a timer runs the queue a moment later.

use azul::{
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::command_bar::{Args, BarHost, BarState, Command, Reply, SearchStatus};
use chrono::{NaiveDate, NaiveTime};

use crate::{args::BackstagePage, nav::EventAction, views::ViewKind, CalState, Event};

use super::*;

/// The numbers of the commands: what [`BarHost::run`] is given.
pub(crate) mod action {
    pub const NEW_APPOINTMENT: usize = 0;
    pub const NEW_MEETING: usize = 1;
    pub const TODAY: usize = 2;
    pub const NEXT_SEVEN_DAYS: usize = 3;
    pub const DAY: usize = 4;
    pub const WORK_WEEK: usize = 5;
    pub const WEEK: usize = 6;
    pub const MONTH: usize = 7;
    pub const SCHEDULE: usize = 8;
    pub const GO: usize = 9;
    pub const PRINT: usize = 10;
    pub const CALENDARS: usize = 11;
    pub const OPTIONS: usize = 12;
    pub const ABOUT: usize = 13;
    pub const JOIN_MEETING: usize = 14;
    pub const COPY_LINK: usize = 15;
    pub const DELETE: usize = 16;
}

/// The commands, in the order the popup lists them.
pub(crate) static COMMANDS: [Command; 17] = [
    Command::new("new appointment", action::NEW_APPOINTMENT).icon("event").title("azcalendar-cmd-new-appointment"),
    Command::new("new meeting", action::NEW_MEETING).icon("video_call").title("azcalendar-cmd-new-meeting"),
    Command::new("today", action::TODAY).icon("today").title("azcalendar-cmd-today"),
    Command::new("next 7 days", action::NEXT_SEVEN_DAYS).icon("date_range").title("azcalendar-cmd-next-seven-days"),
    Command::new("day", action::DAY).icon("view_day").title("azcalendar-cmd-day"),
    Command::new("work week", action::WORK_WEEK).icon("view_week").title("azcalendar-cmd-work-week"),
    Command::new("week", action::WEEK).icon("view_week").title("azcalendar-cmd-week"),
    Command::new("month", action::MONTH).icon("calendar_month").title("azcalendar-cmd-month"),
    Command::new("schedule", action::SCHEDULE).icon("schedule").title("azcalendar-cmd-schedule"),
    Command::new("go", action::GO)
        .icon("event_available")
        .title("azcalendar-cmd-go")
        .aliases(&["goto"])
        .args(Args::Required("<date>")),
    Command::new("print", action::PRINT).icon("print").title("azcalendar-cmd-print"),
    Command::new("calendars", action::CALENDARS).icon("palette").title("azcalendar-cmd-calendars"),
    Command::new("options", action::OPTIONS).icon("settings").title("azcalendar-cmd-options"),
    Command::new("about", action::ABOUT).icon("info").title("azcalendar-cmd-about"),
    Command::new("join meeting", action::JOIN_MEETING).icon("videocam").title("azcalendar-cmd-join-meeting"),
    Command::new("copy link", action::COPY_LINK).icon("link").title("azcalendar-cmd-copy-link"),
    Command::new("delete", action::DELETE).icon("delete").title("azcalendar-cmd-delete"),
];

/// The ribbon's Home tab: the one that holds the bar.
pub(crate) const HOME_TAB: usize = 1;

/// What a command needs to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
    Nothing,
    /// A selected event.
    Event,
    /// A selected event that has a meeting link.
    Meeting,
}

/// What the command of `action` needs.
pub(crate) const fn needs(action: usize) -> Needs {
    match action {
        action::DELETE => Needs::Event,
        action::JOIN_MEETING | action::COPY_LINK => Needs::Meeting,
        _ => Needs::Nothing,
    }
}

/// Why a command cannot run, a key of the resources. `None` when it can.
pub(crate) fn unavailable_why(action: usize, has_event: bool, has_meeting: bool) -> Option<&'static str> {
    match needs(action) {
        Needs::Event if !has_event => Some("azcalendar-needs-an-event"),
        Needs::Meeting if !has_meeting => Some("azcalendar-needs-a-meeting"),
        _ => None,
    }
}

/// The events a typed text finds, as indexes into `events`, by first day and start: the text is in the title, the place, the notes or
/// an attendee, whatever the case.
pub(crate) fn matching(events: &[Event], needle: &str) -> Vec<usize> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let has = |text: &str| text.to_lowercase().contains(&needle);
    let mut found: Vec<usize> = (0..events.len())
        .filter(|&i| {
            let e = &events[i];
            has(&e.title) || has(&e.location) || has(&e.notes) || e.attendees.iter().any(|a| has(a))
        })
        .collect();
    found.sort_by(|&a, &b| (events[a].date, events[a].start).cmp(&(events[b].date, events[b].start)));
    found
}

/// The view a command that names one shows.
const fn view_of(action: usize) -> Option<ViewKind> {
    match action {
        action::DAY => Some(ViewKind::Day),
        action::WORK_WEEK => Some(ViewKind::WorkWeek),
        action::WEEK => Some(ViewKind::Week),
        action::MONTH => Some(ViewKind::Month),
        action::SCHEDULE => Some(ViewKind::Schedule),
        _ => None,
    }
}

/// A command waiting for the timer: its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Queued {
    pub action: usize,
}

/// Queues the command and arms the timer that runs it.
fn queue(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny, action: usize) {
    s.queued_commands.push(Queued { action });
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_queued, get_time)
            .with_delay(Duration::System(SystemTimeDiff::from_millis(1)))
            .with_interval(Duration::System(SystemTimeDiff::from_millis(1))),
    );
}

/// The timer: the state is free now. Runs what was queued, once.
extern "C" fn on_queued(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let queued = match data.downcast_mut::<CalState>() {
        Some(mut s) => std::mem::take(&mut s.queued_commands),
        None => Vec::new(),
    };
    let mut refresh = false;
    for command in queued {
        let mut callback_info = info.callback_info;
        let selected = data.downcast_ref::<CalState>().and_then(|s| s.selected.clone());
        let update = match command.action {
            action::NEW_APPOINTMENT => editor_ui::open_new(&mut data, &mut callback_info, false),
            action::NEW_MEETING => editor_ui::open_new(&mut data, &mut callback_info, true),
            action::JOIN_MEETING => match &selected {
                Some((id, day)) => ui_sheet::run_event_action(&mut data, &mut callback_info, EventAction::JoinMeeting, id, *day),
                None => Update::DoNothing,
            },
            action::COPY_LINK => match &selected {
                Some((id, day)) => ui_sheet::run_event_action(&mut data, &mut callback_info, EventAction::CopyLink, id, *day),
                None => Update::DoNothing,
            },
            action::DELETE => match &selected {
                // of a series the selected event is one date: that one goes, as the command says
                Some((id, day)) => {
                    let repeats = data.downcast_ref::<CalState>().is_some_and(|s| s.events.iter().any(|e| e.id == *id && e.repeat.is_some()));
                    let action = if repeats { EventAction::DeleteOccurrence } else { EventAction::Delete };
                    ui_sheet::run_event_action(&mut data, &mut callback_info, action, id, *day)
                }
                None => Update::DoNothing,
            },
            _ => Update::DoNothing,
        };
        refresh |= !matches!(update, Update::DoNothing);
    }
    if refresh {
        TimerCallbackReturn::terminate_and_refresh_dom()
    } else {
        TimerCallbackReturn::terminate_unchanged()
    }
}

/// The bar for the Home tab, built from the window's state; an empty DOM when the state cannot be read.
pub(crate) fn bar_dom(app: &RefAny, width: f32) -> Dom {
    let mut app_ref = app.clone();
    let dom = match app_ref.downcast_ref::<CalState>() {
        Some(state) => azul_appkit::command_bar::command_bar::<CalState>(app, &state, width),
        None => Dom::create_div(),
    };
    dom
}

impl CalState {
    /// Goes to the match `at` of the last search: the view moves to its day and the event is selected. A view of hours scrolls to
    /// the event when it is out of sight.
    fn show_hit(&mut self, info: &mut CallbackInfo, at: usize) {
        let Some(&index) = self.search_hits.get(at) else {
            return;
        };
        let Some(event) = self.events.get(index) else {
            return;
        };
        let (id, date, start): (String, NaiveDate, NaiveTime) = (event.id.clone(), event.date, event.start);
        self.search_at = at;
        self.selected = Some((id, date));
        self.set_anchor(date);
        crate::timegrid::reveal(self, info, date, start);
    }

    /// What the bar's counter says.
    fn search_status(&self) -> SearchStatus {
        SearchStatus { total: self.search_hits.len(), current: if self.search_hits.is_empty() { 0 } else { self.search_at + 1 } }
    }
}

impl BarHost for CalState {
    fn bar(&self) -> &BarState {
        &self.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }

    fn commands(&self) -> &'static [Command] {
        &COMMANDS
    }

    fn scope(&self) -> &'static str {
        "azcalendar-bar-scope"
    }

    fn phone(&self) -> bool {
        ui_frame::phone_now(self)
    }

    fn search(&mut self, info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        self.search_hits = matching(&self.events, needle);
        self.search_at = 0;
        // the first match at or after the day the view shows, else the first
        let shown = self.anchor;
        let first = self.search_hits.iter().position(|&i| self.events[i].date >= shown).unwrap_or(0);
        if !self.search_hits.is_empty() {
            self.show_hit(info, first);
        }
        self.search_status()
    }

    fn step(&mut self, info: &mut CallbackInfo, _app: &RefAny, forward: bool) -> SearchStatus {
        let count = self.search_hits.len();
        if count > 0 {
            let next = if forward { (self.search_at + 1) % count } else { (self.search_at + count - 1) % count };
            self.show_hit(info, next);
        }
        self.search_status()
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Command, args: &str) -> Reply {
        match command.action {
            action::TODAY => {
                self.today = chrono::Local::now().date_naive();
                self.backstage = None;
                let today = self.today;
                self.set_anchor(today);
            }
            action::NEXT_SEVEN_DAYS => {
                let today = self.today;
                self.set_view(ViewKind::Agenda);
                self.set_anchor(today);
            }
            action::GO => match nav::parse_goto(args, self.today, self.anchor) {
                Some(day) => self.set_anchor(day),
                None => return Reply::BadArgument(String::from("azcalendar-goto-not-a-date")),
            },
            action::PRINT => chrome::open_backstage(self, BackstagePage::Print),
            action::CALENDARS => chrome::open_backstage(self, BackstagePage::Calendars),
            action::OPTIONS => chrome::open_backstage(self, BackstagePage::Options),
            action::ABOUT => chrome::open_backstage(self, BackstagePage::About),
            action::NEW_APPOINTMENT | action::NEW_MEETING | action::JOIN_MEETING | action::COPY_LINK | action::DELETE => {
                queue(self, info, app, command.action);
            }
            other => {
                if let Some(view) = view_of(other) {
                    self.set_view(view);
                }
            }
        }
        Reply::Done
    }

    fn reveal(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        // Ctrl / Cmd + F: the Home tab holds the bar
        let changed = self.ribbon_tab != HOME_TAB;
        self.ribbon_tab = HOME_TAB;
        changed
    }

    fn unavailable(&self, command: &Command) -> Option<String> {
        let event = self.selected.as_ref().and_then(|(id, _)| self.events.iter().find(|e| &e.id == id));
        unavailable_why(command.action, event.is_some(), event.is_some_and(|e| e.meeting.is_some())).map(String::from)
    }
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod commands_test;
