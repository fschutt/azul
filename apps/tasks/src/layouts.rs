//! The task list pane's other layouts (azul-apps/planning/core/todo.md 2.3 and 2.4), each the
//! same tasks the list shows, laid out another way:
//!
//! - Scheduled as the planned MONTH: six weeks of days (`azul_pim::dates::month_grid`, from the
//!   settings' week start), each day with its open tasks due then (`views::planned_month`); a
//!   task dragged onto another day is due then (`Tasks::reschedule`). Previous / Next / Today
//!   step the month.
//! - A list as its BOARD: To do, Doing, Done (`views::board`), a card per task; a card dragged
//!   onto another column is started, completed or opened again (`Tasks::move_to_column`).
//!
//! The ribbon's View tab picks the layout (List, Board, Month: `chrome::Command::Layout`). A click on a
//! task selects it as a row's click does (the reading pane shows it); it drags as
//! a row does (`list::on_row_drag_start`), onto the navigation pane too.
//!
//! On a phone (`Tasks::phone`) the same two layouts are drawn for a finger, not shrunk (the design of the coordinator,
//! 2026-12-02, in line with AzCalendar's month): the MONTH is a grid of day numbers with a dot per planned task
//! (`nav::dots_of`), a tap picks a day and its tasks stand as rows under the grid, a swipe steps the month; the BOARD
//! is ONE column per screen under a switch of the three columns (a swipe steps the column), the column's header
//! carries its count, and a card's long press opens the task's sheet (Start / Back to To do, Complete, Flag ...)
//! where a desktop drags the card to another column.
//!
//! On stdout: `AZTASKS_LAYOUT <view> <list|month|board>` (`chrome.rs`), `AZTASKS_MONTH <yyyy-mm>`, and the
//! drops' `AZTASKS_DUE <task> <day>` / `AZTASKS_COLUMN <task> <column>` (`state.rs`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, SegmentedOnChangeCallbackType},
    dom::{AttributeType, TabIndex},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{Card, Chip, ChipKind, Segmented, SegmentedState},
};
use chrono::{Datelike, NaiveDate, NaiveDateTime};

use azul_appkit::l10n::{label, t, t_args, Arg, DateStyle};

use crate::{
    ids, list,
    model::{self, Priority, Task},
    nav,
    state::Tasks,
    views::{self, Column, Smart, View},
};

// ==== Styles (system colors: they follow the mode) ====

const MONTH: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; \
                     padding: 0px 8px 8px 8px;";
const MONTH_BAR: &str = "display: flex; flex-direction: row; align-items: center; gap: 6px; \
                         padding: 4px 8px 8px 8px; flex-shrink: 0;";
const MONTH_TITLE: &str = "font-size: 0.9375rem; font-weight: bold; flex-grow: 1; min-width: 0px;";
const WEEK_ROW: &str = "display: flex; flex-direction: row; flex-grow: 1; flex-basis: 0px; \
                        min-height: 0px; border-bottom: 1px solid system:separator;";
const WEEKDAY_ROW: &str = "display: flex; flex-direction: row; flex-shrink: 0; border-bottom: \
                           1px solid system:separator;";
const WEEKDAY: &str = "flex-grow: 1; flex-basis: 0px; min-width: 0px; padding: 2px 4px; \
                       font-size: 0.6875rem; color: system:secondary-text;";
const DAY: &str = "display: flex; flex-direction: column; flex-grow: 1; flex-basis: 0px; \
                   min-width: 0px; min-height: 0px; overflow: hidden; padding: 2px 3px; gap: 2px; \
                   border-left: 1px solid system:separator; box-sizing: border-box;";
const DAY_NUMBER: &str = "font-size: 0.6875rem; flex-shrink: 0;";
const DAY_NUMBER_OTHER: &str = "font-size: 0.6875rem; flex-shrink: 0; color: system:tertiary-text;";
const DAY_NUMBER_TODAY: &str = "font-size: 0.6875rem; flex-shrink: 0; align-self: flex-start; padding: \
                                0px 5px; border-radius: 8px; background: system:accent; color: \
                                system:accent-text;";
const PLANNED: &str = "font-size: 0.6875rem; flex-shrink: 0; padding: 1px 4px; border-radius: 3px; \
                       white-space: nowrap; overflow: hidden; text-overflow: ellipsis; \
                       background: system:control-background; cursor: pointer;";
const PLANNED_SELECTED: &str = "font-size: 0.6875rem; flex-shrink: 0; padding: 1px 4px; \
                                border-radius: 3px; white-space: nowrap; overflow: hidden; \
                                text-overflow: ellipsis; background: system:accent; color: \
                                system:accent-text; cursor: pointer;";
const MORE: &str = "font-size: 0.6875rem; flex-shrink: 0; color: system:secondary-text;";

/// How many tasks a day of the month shows before "+N more".
const MONTH_TASKS: usize = 2;

/// The pane's body in the layout the view shows, when it is not the list.
pub(crate) fn body(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Option<Dom> {
    match &s.view {
        View::Smart(Smart::Scheduled) if s.planned_month => {
            Some(if s.phone { phone_month(s, app, now) } else { month(s, app, now) })
        }
        View::List(id) if s.board => Some(if s.phone { phone_board(s, app, id, now) } else { board(s, app, id, now) }),
        _ => None,
    }
}

// ==== The planned month ====

/// What a day's callbacks carry.
struct DayRef {
    app: RefAny,
    day: NaiveDate,
}

/// The planned month of `s.month`: the bar (Previous, the month, Next, Today), the weekdays,
/// six weeks of days.
fn month(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    let today = now.date();
    let days = azul_pim::dates::month_grid(s.month, s.settings.week_start);
    let cells = views::planned_month(&s.tasks, &days);
    let bar = month_bar(s, app, false);
    let mut weekdays = Dom::create_div().with_css(WEEKDAY_ROW);
    for d in days.iter().take(7) {
        weekdays.add_child(
            Dom::create_span_with_text(t(azul_pim::dates::weekday_short_message_id(d.weekday())))
                .with_css(WEEKDAY),
        );
    }
    let mut grid = Dom::create_div()
        .with_id(ids::PLANNED_MONTH)
        .with_css(MONTH)
        .with_accessibility_name(label("aztasks-planned-month"))
        .with_child(bar)
        .with_child(weekdays);
    for (week, week_cells) in days.chunks(7).zip(cells.chunks(7)) {
        let mut row = Dom::create_div().with_css(WEEK_ROW);
        for (day, tasks) in week.iter().zip(week_cells) {
            row.add_child(day_cell(s, app, *day, tasks, today));
        }
        grid.add_child(row);
    }
    grid
}

/// The month's bar: Previous, the month, Next, Today; `iconic`: Today is its icon alone (a phone has no room for the word).
fn month_bar(s: &Tasks, app: &RefAny, iconic: bool) -> Dom {
    let button = |text: &str, icon: &str, id: AzString, name: &str, cb: ButtonOnClickCallbackType| {
        Button::create(label(text))
            .with_icon(icon)
            .with_on_click(app.clone(), cb)
            .dom()
            .with_id(id)
            .with_accessibility_name(label(name))
    };
    Dom::create_div()
        .with_css(MONTH_BAR)
        .with_child(button("", "chevron_left", ids::MONTH_PREV, "aztasks-month-previous", on_month_prev))
        .with_child(Dom::create_span_with_text(model::said(DateStyle::MonthYear, s.month)).with_css(MONTH_TITLE))
        .with_child(button("", "chevron_right", ids::MONTH_NEXT, "aztasks-month-next", on_month_next))
        .with_child(button(
            if iconic { "" } else { "kit-date-today" },
            "today",
            ids::MONTH_TODAY,
            "aztasks-month-this",
            on_month_today,
        ))
}

/// One day: its number (today's ringed, another month's dim), its first tasks, "+N more"; a
/// task dropped on it is due that day.
fn day_cell(s: &Tasks, app: &RefAny, day: NaiveDate, tasks: &[usize], today: NaiveDate) -> Dom {
    let number_css = if day == today {
        DAY_NUMBER_TODAY
    } else if day.month() == s.month.month() {
        DAY_NUMBER
    } else {
        DAY_NUMBER_OTHER
    };
    let target = || RefAny::new(DayRef { app: app.clone(), day });
    let mut cell = Dom::create_div()
        .with_id(ids::month_day(&model::format_date(day)))
        .with_css(DAY)
        .with_accessibility_name(model::said(DateStyle::WeekdayDayMonth, day))
        .with_child(Dom::create_span_with_text(day.day().to_string()).with_css(number_css));
    cell.add_callback(EventFilter::Hover(HoverEventFilter::DragOver), target(), on_day_drag_over);
    cell.add_callback(EventFilter::Hover(HoverEventFilter::Drop), target(), on_day_drop);
    for &i in tasks.iter().take(MONTH_TASKS) {
        cell.add_child(planned_task(s, app, &s.tasks[i]));
    }
    if tasks.len() > MONTH_TASKS {
        cell.add_child(
            Dom::create_span_with_text(t_args(
                "aztasks-more",
                &[("count", Arg::from(tasks.len() - MONTH_TASKS))],
            ))
            .with_css(MORE),
        );
    }
    cell
}

/// A task in a day: its time and title; a click selects it, it drags as a row does.
fn planned_task(s: &Tasks, app: &RefAny, t: &Task) -> Dom {
    let text = match t.due_time {
        Some(time) => format!("{} {}", model::format_time(time), t.title),
        None => t.title.clone(),
    };
    let css = if s.is_selected(&t.id) { PLANNED_SELECTED } else { PLANNED };
    let mut dom = Dom::create_div()
        .with_class(ids::PLANNED_TASK_CLASS)
        .with_css(css)
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_name(t.title.as_str())
        .with_attribute(AttributeType::draggable(true))
        .with_child(Dom::create_span_with_text(text));
    dom.add_callback(EventFilter::Hover(HoverEventFilter::MouseDown), list::row_ref(app, &t.id), list::on_row_down);
    dom.add_callback(EventFilter::Hover(HoverEventFilter::DragStart), list::row_ref(app, &t.id), list::on_row_drag_start);
    dom
}

/// Steps the month shown by `months` (0: this month).
fn step_month(data: &mut RefAny, info: &mut CallbackInfo, months: Option<i32>) -> Update {
    crate::with_tasks(data, info, |_info, _app, s| {
        s.month = match months {
            Some(n) => azul_pim::dates::add_months_clamped(s.month, n, 1),
            None => crate::state::now().date(),
        };
        println!("AZTASKS_MONTH {}", s.month.format("%Y-%m"));
    })
}

extern "C" fn on_month_prev(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_month(&mut data, &mut info, Some(-1))
}

extern "C" fn on_month_next(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_month(&mut data, &mut info, Some(1))
}

extern "C" fn on_month_today(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_month(&mut data, &mut info, None)
}

extern "C" fn on_day_drag_over(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

/// A drop on a day: the dropped tasks are due that day.
extern "C" fn on_day_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, day)) = data.downcast_ref::<DayRef>().map(|d| (d.app.clone(), d.day)) else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, &mut info, |_info, _app, s| {
        for id in s.take_dropped() {
            if let Some(i) = s.index_of(&id) {
                s.reschedule(i, day);
            }
        }
    })
}

// ==== The planned month on a phone ====

// The month scrolls as a whole (a short window, a large text size): the grid keeps its height, the day's rows follow it.
const PHONE_MONTH: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;";
const PHONE_GRID: &str = "display: flex; flex-direction: column; flex-shrink: 0; padding: 0px 8px 4px 8px;";
const PHONE_WEEKDAYS: &str = "display: flex; flex-direction: row; flex-shrink: 0;";
const PHONE_WEEKDAY: &str = "flex-grow: 1; flex-basis: 0px; min-width: 0px; padding: 2px 0px; text-align: center; \
                             font-size: 0.6875rem; color: system:secondary-text;";
const PHONE_WEEK: &str = "display: flex; flex-direction: row; flex-shrink: 0;";
// A day is a finger's box (a 360 dp window gives each of the seven columns 49 dp): its number over its dots.
const PHONE_DAY: &str = "display: flex; flex-direction: column; align-items: center; justify-content: center; \
                         flex-grow: 1; flex-basis: 0px; min-width: 0px; min-height: 44px; gap: 2px; \
                         border-radius: 8px; box-sizing: border-box; cursor: pointer;";
const PHONE_DAY_PICKED: &str = "display: flex; flex-direction: column; align-items: center; justify-content: center; \
                                flex-grow: 1; flex-basis: 0px; min-width: 0px; min-height: 44px; gap: 2px; \
                                border-radius: 8px; box-sizing: border-box; cursor: pointer; background: system:selection-background;";
const PHONE_NUMBER: &str = "font-size: 0.875rem; flex-shrink: 0;";
const PHONE_NUMBER_OTHER: &str = "font-size: 0.875rem; flex-shrink: 0; color: system:tertiary-text;";
const PHONE_NUMBER_TODAY: &str = "font-size: 0.875rem; flex-shrink: 0; padding: 0px 7px; border-radius: 11px; \
                                  background: system:accent; color: system:accent-text;";
const DOTS: &str = "display: flex; flex-direction: row; align-items: center; justify-content: center; gap: 3px; \
                    height: 8px; flex-shrink: 0;";
const DOT: &str = "width: 6px; height: 6px; border-radius: 3px; background: system:accent; flex-shrink: 0;";
const DOTS_MORE: &str = "font-size: 0.625rem; line-height: 8px; color: system:secondary-text;";
const DAY_HEAD: &str = "display: flex; flex-direction: row; align-items: center; gap: 8px; flex-shrink: 0; \
                        padding: 8px 16px 4px 16px; border-top: 1px solid system:separator;";
const DAY_TITLE: &str = "font-size: 0.9375rem; font-weight: bold; flex-grow: 1; min-width: 0px;";
const DAY_LIST: &str = "display: flex; flex-direction: column; flex-shrink: 0;";
const DAY_NOTHING: &str = "font-size: 0.8125rem; color: system:tertiary-text; padding: 8px 16px;";

/// The planned month for a finger: the bar, the weekdays, the weeks with a day's number over a dot per planned
/// task, and under them the tasks of the picked day as the list's own rows. Only the weeks that hold a day of the
/// month are drawn (a month of five weeks leaves the room of the sixth to the day's list); a swipe steps the month.
fn phone_month(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    let today = now.date();
    let days = azul_pim::dates::month_grid(s.month, s.settings.week_start);
    let cells = views::planned_month(&s.tasks, &days);
    let listed = views::day_listed(s.month, s.month_day, today);
    let mut weekdays = Dom::create_div().with_css(PHONE_WEEKDAYS);
    for d in days.iter().take(7) {
        weekdays.add_child(
            Dom::create_span_with_text(t(azul_pim::dates::weekday_short_message_id(d.weekday())))
                .with_css(PHONE_WEEKDAY),
        );
    }
    let mut grid = Dom::create_div().with_css(PHONE_GRID).with_child(weekdays);
    for (week, week_cells) in days.chunks(7).zip(cells.chunks(7)) {
        if !week.iter().any(|d| d.month() == s.month.month() && d.year() == s.month.year()) {
            continue;
        }
        let mut row = Dom::create_div().with_css(PHONE_WEEK);
        for (day, tasks) in week.iter().zip(week_cells) {
            row.add_child(phone_day(s, app, *day, tasks.len(), today, listed));
        }
        grid.add_child(row);
    }
    let mut out = Dom::create_div()
        .with_id(ids::PLANNED_MONTH)
        .with_css(PHONE_MONTH)
        .with_accessibility_name(label("aztasks-planned-month"))
        .with_child(month_bar(s, app, true))
        .with_child(grid)
        .with_child(day_list(s, app, listed, now));
    out.add_callback(EventFilter::Hover(HoverEventFilter::SwipeLeft), app.clone(), on_month_swipe_left);
    out.add_callback(EventFilter::Hover(HoverEventFilter::SwipeRight), app.clone(), on_month_swipe_right);
    out
}

/// One day of a phone's month: its number (today's on the accent, another month's dim), a dot per planned task
/// up to three and a "+" for more; a tap picks it. A screen reader hears the date and how many tasks it holds.
fn phone_day(s: &Tasks, app: &RefAny, day: NaiveDate, count: usize, today: NaiveDate, picked: NaiveDate) -> Dom {
    let number_css = if day == today {
        PHONE_NUMBER_TODAY
    } else if day.month() == s.month.month() {
        PHONE_NUMBER
    } else {
        PHONE_NUMBER_OTHER
    };
    let (dots, more) = nav::dots_of(count);
    let mut marks = Dom::create_div().with_css(DOTS);
    for _ in 0..dots {
        marks.add_child(Dom::create_div().with_css(DOT));
    }
    if more {
        marks.add_child(Dom::create_span_with_text("+").with_css(DOTS_MORE));
    }
    let mut cell = Dom::create_div()
        .with_id(ids::month_day(&model::format_date(day)))
        .with_css(if day == picked { PHONE_DAY_PICKED } else { PHONE_DAY })
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_name(day_said(day, count))
        .with_child(Dom::create_span_with_text(day.day().to_string()).with_css(number_css))
        .with_child(marks);
    if count > 0 {
        cell.add_class(ids::MONTH_BUSY_CLASS);
    }
    if day == today {
        cell.add_class(ids::MONTH_TODAY_CLASS);
    }
    cell.add_callback(
        EventFilter::Hover(HoverEventFilter::MouseDown),
        RefAny::new(DayRef { app: app.clone(), day }),
        on_day_pick,
    );
    cell
}

/// A day and how many tasks it holds, as a screen reader says it: "Thursday 1 October, 2 tasks".
fn day_said(day: NaiveDate, count: usize) -> String {
    let said = model::said(DateStyle::WeekdayDayMonth, day);
    if count == 0 {
        t_args("aztasks-month-day-none", &[("day", Arg::from(said))])
    } else {
        t_args("aztasks-month-day-count", &[("day", Arg::from(said)), ("count", Arg::from(count))])
    }
}

/// The picked day under the grid: its date and count, then its tasks as the list's own rows (a tap selects, a
/// long press opens the sheet), or what an empty day says.
fn day_list(s: &Tasks, app: &RefAny, day: NaiveDate, now: NaiveDateTime) -> Dom {
    let tasks = views::planned_day(&s.tasks, day);
    let count = if tasks.is_empty() {
        String::new()
    } else {
        t_args("aztasks-count-tasks", &[("count", Arg::from(tasks.len()))])
    };
    let head = Dom::create_div()
        .with_css(DAY_HEAD)
        .with_child(Dom::create_span_with_text(model::said(DateStyle::WeekdayDayMonth, day)).with_css(DAY_TITLE))
        .with_child(Dom::create_span_with_text(count).with_css(COLUMN_COUNT));
    let mut rows = Dom::create_div()
        .with_id(ids::MONTH_DAY_LIST)
        .with_css(DAY_LIST)
        .with_accessibility_name(label("aztasks-month-day-list"));
    if tasks.is_empty() {
        rows.add_child(Dom::create_span_with_text(label("aztasks-month-nothing-planned")).with_css(DAY_NOTHING));
    }
    for i in tasks {
        rows.add_child(list::row(s, app, &s.tasks[i], now, true));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-shrink: 0;")
        .with_child(head)
        .with_child(rows)
}

/// A tap on a day of a phone's month: its tasks are listed under the grid (a day of the weeks before or after the
/// month is that month's: the grid follows it).
extern "C" fn on_day_pick(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, day)) = data.downcast_ref::<DayRef>().map(|d| (d.app.clone(), d.day)) else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, &mut info, |_info, _app, s| {
        s.month_day = Some(day);
        if day.year() != s.month.year() || day.month() != s.month.month() {
            s.month = day;
        }
        println!("AZTASKS_DAY {}", model::format_date(day));
    })
}

/// A swipe to the left shows the next month, to the right the one before.
extern "C" fn on_month_swipe_left(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_month(&mut data, &mut info, Some(1))
}

extern "C" fn on_month_swipe_right(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_month(&mut data, &mut info, Some(-1))
}

// ==== The board ====

const BOARD: &str = "display: flex; flex-direction: row; align-items: stretch; flex-grow: 1; \
                     min-height: 0px; gap: 10px; padding: 4px 16px 12px 16px; overflow-x: auto;";
// Under flora (`@theme(flora)` after the flat values): a column is a leaf at flora's 5px, a
// selected card lies on the theme's selection at 3px, a priority is the clay stone.
const COLUMN: &str = "display: flex; flex-direction: column; flex-grow: 1; flex-basis: 0px; \
                      min-width: 160px; min-height: 0px; gap: 6px; padding: 8px; border-radius: \
                      8px; background: system:control-background; overflow-x: hidden; \
                      overflow-y: auto; @theme(flora) { border-radius: 5px; }";
const COLUMN_HEAD: &str = "display: flex; flex-direction: row; align-items: center; gap: 6px; \
                           flex-shrink: 0; padding: 0px 2px 4px 2px;";
const COLUMN_TITLE: &str = "font-size: 0.75rem; font-weight: bold; letter-spacing: 0.5px;";
const COLUMN_COUNT: &str = "font-size: 0.75rem; color: system:secondary-text;";
const COLUMN_EMPTY: &str = "font-size: 0.75rem; color: system:tertiary-text; padding: 8px 2px;";
const CARD_BODY: &str = "display: flex; flex-direction: column; gap: 4px; min-width: 0px;";
/// The selected task's whole card has the selection's ground: a `Card` keeps its own colour, so what it holds goes out to its
/// edges (its padding is 12px, 14px in Flora).
const CARD_BODY_SELECTED: &str = "display: flex; flex-direction: column; gap: 4px; min-width: 0px; margin: -12px; padding: 12px; \
                                  border-radius: 7px; background: var(--az-accent-soft, #e1e6e1); @media \
                                  (prefers-color-scheme: dark) { background: var(--az-accent-soft, #2f4c39); } @theme(flora) { \
                                  margin: -14px; padding: 14px; border-radius: 4px; background: system:selection-background; }";
const CARD_TITLE: &str = "font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere;";
const CARD_TITLE_DONE: &str = "font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere; color: system:secondary-text; text-decoration: \
                               line-through;";
const CARD_META: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: \
                         center; gap: 6px; font-size: 0.6875rem; color: system:secondary-text;";
const CARD_PRIORITY: &str = "font-weight: bold; color: system:warning;";

/// What a column's callbacks carry.
struct ColumnRef {
    app: RefAny,
    column: Column,
}

/// The board of list `list`: a column per [`Column`], a card per task.
fn board(s: &Tasks, app: &RefAny, list: &str, now: NaiveDateTime) -> Dom {
    let columns = views::board(&s.tasks, list);
    let mut out = Dom::create_div()
        .with_id(ids::BOARD)
        .with_css(BOARD)
        .with_accessibility_name(t_args("aztasks-board-of", &[("list", Arg::from(s.list_name(list)))]));
    for (column, tasks) in Column::ALL.into_iter().zip(columns.iter()) {
        out.add_child(column_dom(s, app, column, tasks, now));
    }
    out
}

/// One column: its title and count, its cards (or what a drop does); a card dropped on it
/// moves there.
fn column_dom(s: &Tasks, app: &RefAny, column: Column, tasks: &[usize], now: NaiveDateTime) -> Dom {
    let target = || RefAny::new(ColumnRef { app: app.clone(), column });
    let mut out = Dom::create_div()
        .with_id(ids::board_column(column.key()))
        .with_css(COLUMN)
        .with_accessibility_name(column.label())
        .with_child(
            Dom::create_div()
                .with_css(COLUMN_HEAD)
                .with_child(Dom::create_span_with_text(column.label().to_uppercase()).with_css(COLUMN_TITLE))
                .with_child(Dom::create_span_with_text(tasks.len().to_string()).with_css(COLUMN_COUNT)),
        );
    out.add_callback(EventFilter::Hover(HoverEventFilter::DragOver), target(), on_column_drag_over);
    out.add_callback(EventFilter::Hover(HoverEventFilter::Drop), target(), on_column_drop);
    if tasks.is_empty() {
        let hint = match column {
            Column::ToDo => "aztasks-board-empty-to-do",
            Column::Doing => "aztasks-board-empty-doing",
            Column::Done => "aztasks-board-empty-done",
        };
        out.add_child(Dom::create_span_with_text(label(hint)).with_css(COLUMN_EMPTY));
    }
    for &i in tasks {
        out.add_child(card(s, app, &s.tasks[i], now));
    }
    out
}

/// A task's card: its priority, title and flag; its due chip, steps and tags. A click selects
/// it, it drags as a row does.
fn card(s: &Tasks, app: &RefAny, t: &Task, now: NaiveDateTime) -> Dom {
    let today = now.date();
    let mut title = Dom::create_div().with_css(CARD_META);
    if t.priority != Priority::None {
        title.add_child(Dom::create_span_with_text(t.priority.mark()).with_css(CARD_PRIORITY));
    }
    title.add_child(
        Dom::create_span_with_text(t.title.as_str())
            .with_css(if t.is_done() { CARD_TITLE_DONE } else { CARD_TITLE }),
    );
    if t.flagged {
        title.add_child(Dom::create_icon("flag").with_accessibility_name(label("aztasks-smart-flagged")));
    }
    let mut meta = Dom::create_div().with_css(CARD_META);
    let mut any_meta = false;
    if let Some(done) = t.completed {
        meta.add_child(Dom::create_span_with_text(t_args(
            "aztasks-completed-on",
            &[("day", Arg::from(model::day_label(done.date(), today)))],
        )));
        any_meta = true;
    } else if let Some(label) = views::due_label(t, today) {
        let kind = if views::is_overdue(t, now) {
            ChipKind::Danger
        } else if t.due == Some(today) {
            ChipKind::Primary
        } else {
            ChipKind::Default
        };
        meta.add_child(Chip::with_kind(label, kind).dom());
        any_meta = true;
    }
    if let Some((done, total)) = t.subtask_progress() {
        meta.add_child(Dom::create_span_with_text(format!("\u{2611} {done}/{total}")));
        any_meta = true;
    }
    for tag in &t.tags {
        meta.add_child(Dom::create_span_with_text(format!("#{tag}")));
        any_meta = true;
    }
    let body_css = if s.is_selected(&t.id) { CARD_BODY_SELECTED } else { CARD_BODY };
    let mut body = Dom::create_div().with_css(body_css).with_child(title);
    if any_meta {
        body.add_child(meta);
    }
    let mut dom = Card::create(body)
        .dom()
        .with_id(ids::board_card(&t.id))
        .with_class(ids::BOARD_CARD_CLASS)
        .with_css("flex-shrink: 0; cursor: pointer;")
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_name(t.title.as_str())
        .with_attribute(AttributeType::draggable(true));
    dom.add_callback(EventFilter::Hover(HoverEventFilter::MouseDown), list::row_ref(app, &t.id), list::on_row_down);
    dom.add_callback(EventFilter::Hover(HoverEventFilter::LongPress), list::row_ref(app, &t.id), list::on_row_long_press);
    dom.add_callback(EventFilter::Hover(HoverEventFilter::DragStart), list::row_ref(app, &t.id), list::on_row_drag_start);
    dom
}

extern "C" fn on_column_drag_over(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

/// A drop on a column: the dropped tasks of this list move there.
extern "C" fn on_column_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, column)) = data.downcast_ref::<ColumnRef>().map(|c| (c.app.clone(), c.column)) else {
        return Update::DoNothing;
    };
    let now = crate::state::now();
    crate::with_tasks(&mut app, &mut info, |_info, _app, s| {
        for id in s.take_dropped() {
            if let Some(i) = s.index_of(&id) {
                s.move_to_column(i, column, now);
            }
        }
    })
}

// ==== The board on a phone ====

const PHONE_BOARD: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; gap: 8px; \
                           padding: 4px 12px 8px 12px;";
const PHONE_COLUMN: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; gap: 6px; \
                            padding: 8px; border-radius: 8px; background: system:control-background; \
                            overflow-x: hidden; overflow-y: auto; @theme(flora) { border-radius: 5px; }";

/// The board of list `list` for a finger: the three columns as a switch, ONE column under it with its title and
/// count and a card per task (a long press opens the task's sheet: Start, Complete, Flag ...); a swipe steps the column.
fn phone_board(s: &Tasks, app: &RefAny, list: &str, now: NaiveDateTime) -> Dom {
    let columns = views::board(&s.tasks, list);
    let shown = s.board_column.min(Column::ALL.len() - 1);
    let column = Column::ALL[shown];
    let names: Vec<AzString> = Column::ALL.iter().map(|c| AzString::from(c.label().as_str())).collect();
    let switch = Segmented::create(StringVec::from_vec(names))
        .with_selected_index(shown)
        .with_on_change(app.clone(), on_column_pick as SegmentedOnChangeCallbackType)
        .dom()
        .with_id(ids::BOARD_SWITCH)
        .with_accessibility_name(label("aztasks-board-columns"));
    let tasks = &columns[shown];
    let mut body = Dom::create_div()
        .with_id(ids::board_column(column.key()))
        .with_css(PHONE_COLUMN)
        .with_accessibility_name(column.label())
        .with_child(
            Dom::create_div()
                .with_css(COLUMN_HEAD)
                .with_child(Dom::create_span_with_text(column.label().to_uppercase()).with_css(COLUMN_TITLE))
                .with_child(Dom::create_span_with_text(tasks.len().to_string()).with_css(COLUMN_COUNT)),
        );
    if tasks.is_empty() {
        let hint = match column {
            Column::ToDo => "aztasks-board-empty-to-do",
            Column::Doing => "aztasks-board-empty-doing-phone",
            Column::Done => "aztasks-board-empty-done-phone",
        };
        body.add_child(Dom::create_span_with_text(label(hint)).with_css(COLUMN_EMPTY));
    }
    for &i in tasks {
        body.add_child(card(s, app, &s.tasks[i], now));
    }
    let mut out = Dom::create_div()
        .with_id(ids::BOARD)
        .with_css(PHONE_BOARD)
        .with_accessibility_name(t_args("aztasks-board-of", &[("list", Arg::from(s.list_name(list)))]))
        .with_child(switch)
        .with_child(body);
    out.add_callback(EventFilter::Hover(HoverEventFilter::SwipeLeft), app.clone(), on_board_swipe_left);
    out.add_callback(EventFilter::Hover(HoverEventFilter::SwipeRight), app.clone(), on_board_swipe_right);
    out
}

/// The switch chose a column.
extern "C" fn on_column_pick(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.board_column = nav::column_step(state.selected_index, 0, Column::ALL.len());
        println!("AZTASKS_COLUMN_SHOWN {}", Column::ALL[s.board_column].key());
    })
}

/// Steps the column shown by `step` (the first and the last stop a swipe).
fn step_column(data: &mut RefAny, info: &mut CallbackInfo, step: i32) -> Update {
    crate::with_tasks(data, info, |_info, _app, s| {
        s.board_column = nav::column_step(s.board_column, step, Column::ALL.len());
        println!("AZTASKS_COLUMN_SHOWN {}", Column::ALL[s.board_column].key());
    })
}

/// A swipe to the left shows the column on the right, a swipe to the right the one on the left.
extern "C" fn on_board_swipe_left(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_column(&mut data, &mut info, 1)
}

extern "C" fn on_board_swipe_right(mut data: RefAny, mut info: CallbackInfo) -> Update {
    step_column(&mut data, &mut info, -1)
}
