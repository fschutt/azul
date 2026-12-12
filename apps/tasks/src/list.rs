//! The main view: the reminder banner and the notices, the quick-add line with the chips of what it
//! recognized, and the tasks of the shown list as sections of rows - each row (the plan's `TaskRow`)
//! the check box, the title with its priority mark and flag, and a line of the due chip (red when
//! overdue), the repeat, the list (in a smart list), the steps "2/4", the tags, a clip for
//! attachments and the first line of the notes.
//!
//! The sections' title rows and the task rows are the DIRECT children of the one scroll box (the
//! order `nav::rows_of` says), so that `azul_appkit::list::rows_in_view` can tell which task is at
//! the list's top edge: while the list scrolls the SELECTION and the Preview follow it, a tap or a key
//! holds them until the next scroll (`Tasks::scrolled`). A click selects (Ctrl / Cmd adds, Shift
//! extends), a long press on a phone opens the task's sheet; rows drag onto rows to reorder (or to
//! move to another list in All / Flagged); the check box completes. All text is in `rem`, so the
//! system's text size reaches it; a row has a `min-height`, so it grows with its text. Element ids for
//! scripts: `#quick-add`, `#quick-add-button`, `#task-list`, `#task-<id>`, `#check-<id>`,
//! `#section-<key>`, `#reminder-banner`, `#undo`.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, ChipOnClickCallbackType,
        TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dom::{AttributeType, TabIndex, VirtualKeyCode},
    prelude::*,
    shells::ShellEmptyState,
    widgets::{
        AlertKind, ButtonType, CheckBoxState, Chip, ChipKind, ChipState, InfoBar, OnTextInputReturn,
        TextInputState, TextInputValid,
    },
};
use chrono::NaiveDateTime;

use azul_appkit::l10n::{label, t, t_args, t_said, Arg};

use crate::{
    ids,
    model::{self, Priority, Reminder, Task},
    parse::PartKind,
    reminders,
    state::{self, Sheet, Tasks},
    views::{self, Section, SectionKind, Smart, View},
};

/// The drag's data type.
const DRAG_MIME: &str = "application/x-aztasks-task";

// ==== Styles (system colors: they follow the mode; the accent from the theme scope) ====

const PANE: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; \
                    min-width: 0px;";
const QUICK_ROW: &str = "display: flex; flex-direction: row; align-items: center; padding: 6px \
                         16px; gap: 8px; flex-shrink: 0;";
const CHIPS_ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: \
                         center; padding: 0px 16px 6px 16px; gap: 6px; flex-shrink: 0;";
const HINT: &str = "font-size: 0.6875rem; color: system:secondary-text;";
const SCROLL: &str = "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; \
                      overflow-y: auto; padding: 0px 8px 12px 8px;";
const SECTION_TITLE: &str = "font-size: 0.6875rem; font-weight: bold; letter-spacing: 0.5px; \
                             color: system:secondary-text; padding: 12px 8px 4px 8px; margin: 0px; \
                             flex-shrink: 0;";
// An overdue section is the theme's danger ink, a priority and a flag its warning ink. Under
// flora the rows take its 3px corner and a selected row lies on the theme's selection - the
// one every widget's list shows - not the scope's accent wash.
const SECTION_OVERDUE: &str = "font-size: 0.6875rem; font-weight: bold; letter-spacing: 0.5px; \
                               padding: 12px 8px 4px 8px; margin: 0px; flex-shrink: 0; \
                               color: system:danger;";
// A row's declarations, its minimum height, then the blocks (the theme's corner, the selection's
// ink): the blocks stand last, as the old rows had them.
const ROW_DECLS: &str = "display: flex; flex-direction: row; align-items: flex-start; padding: 6px \
                         8px; gap: 8px; border-radius: 6px; border-bottom: 1px solid \
                         system:separator; cursor: default; flex-shrink: 0;";
const ROW_BLOCKS: &str = "@theme(flora) { border-radius: 3px; }";
const ROW_SELECTED_DECLS: &str = "display: flex; flex-direction: row; align-items: flex-start; \
                                  padding: 6px 8px; gap: 8px; border-radius: 6px; border-bottom: 1px \
                                  solid transparent; flex-shrink: 0; background: var(--az-accent-soft, #e1e6e1);";
const ROW_SELECTED_BLOCKS: &str = "@media (prefers-color-scheme: dark) { background: \
                                   var(--az-accent-soft, #2f4c39); } @theme(flora) { border-radius: \
                                   3px; background: system:selection-background; }";
/// A row is at least this tall: a finger's target on a phone, a pointer's row on a desktop; in
/// `rem`, so it grows with the system's text size.
const ROW_MIN_PHONE: &str = "min-height: 3rem;";
const ROW_MIN_DESKTOP: &str = "min-height: 2.25rem;";
const ROW_TEXT: &str = "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; \
                        gap: 2px;";
const TITLE_LINE: &str = "display: flex; flex-direction: row; align-items: center; gap: 6px;";
const TITLE: &str = "font-size: 0.875rem;";
const TITLE_DONE: &str = "font-size: 0.875rem; color: system:secondary-text; text-decoration: \
                          line-through;";
const META_LINE: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: \
                         center; gap: 6px; font-size: 0.75rem; color: system:secondary-text;";
const PRIORITY: &str = "font-size: 0.8125rem; font-weight: bold; color: system:warning;";
const FLAG: &str = "color: system:warning;";
const NOTES: &str = "font-size: 0.75rem; color: system:secondary-text; overflow: hidden; \
                     white-space: nowrap; text-overflow: ellipsis; min-width: 0px;";
const BAR_ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; \
                       gap: 8px; padding: 6px 16px 0px 16px; flex-shrink: 0;";

// ==== Row data ====

/// What a row's callbacks carry: the app and the task's id.
struct RowRef {
    app: RefAny,
    id: String,
}

pub(crate) fn row_ref(app: &RefAny, id: &str) -> RefAny {
    RefAny::new(RowRef {
        app: app.clone(),
        id: id.to_string(),
    })
}

/// Runs `f` on the state with the row's task id; pumps the write queue and rebuilds.
fn with_row(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut CallbackInfo, &RefAny, &mut Tasks, &str),
) -> Update {
    let Some((mut app, id)) = data
        .downcast_ref::<RowRef>()
        .map(|r| (r.app.clone(), r.id.clone()))
    else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, info, |info, app, s| f(info, app, s, &id))
}

// ==== The view ====

/// The main view at `now`: the bars over the list (a reminder, a problem, a question, a notice), the
/// quick-add line with its chips, and the tasks in the layout the view shows.
pub fn view(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    let mut pane = Dom::create_div().with_id(ids::TASK_PANE).with_css(PANE);
    if let Some(banner) = reminder_banner(s, app, now) {
        pane.add_child(banner);
    }
    for problem in [&s.load_error, &s.files.last_error] {
        if !problem.is_empty() {
            pane.add_child(
                Dom::create_div().with_css(BAR_ROW).with_child(
                    InfoBar::create(problem.as_str())
                        .with_kind(AlertKind::Danger)
                        .with_icon("error")
                        .dom()
                        .with_css("flex-grow: 1; min-width: 0px; max-width: 100%;"),
                ),
            );
        }
    }
    if let Some(bar) = crate::chrome::confirm_bar(s, app, now) {
        pane.add_child(bar);
    }
    if let Some(line) = undo_line(s, app) {
        pane.add_child(line);
    }
    pane.add_child(quick_add(s, app));
    if let Some(chips) = quick_chips(s, app, now) {
        pane.add_child(chips);
    }
    pane.add_child(body(s, app, now));
    pane
}

/// The banner of the reminders going off: "Reminder: Pay rent" with Show, Snooze, Dismiss.
fn reminder_banner(s: &Tasks, app: &RefAny, _now: NaiveDateTime) -> Option<Dom> {
    let titles: Vec<&str> = s
        .banners
        .iter()
        .filter_map(|id| s.index_of(id))
        .map(|i| s.tasks[i].title.as_str())
        .collect();
    if titles.is_empty() {
        return None;
    }
    Some(
        Dom::create_div()
            .with_id(ids::REMINDER_BANNER)
            .with_css(BAR_ROW)
            .with_child(
                InfoBar::create(reminders::banner_text(&titles))
                    .with_icon("alarm")
                    .with_kind(AlertKind::Info)
                    .with_action(label("aztasks-group-show"))
                    .with_on_action(app.clone(), on_banner_show as ButtonOnClickCallbackType)
                    .dom()
                    .with_css("flex-grow: 1; min-width: 0px; max-width: 100%;"),
            )
            .with_child(
                Button::create(label("aztasks-snooze"))
                    .with_on_click(app.clone(), on_banner_snooze as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::SNOOZE),
            )
            .with_child(
                Button::create(label("aztasks-dismiss"))
                    .with_on_click(app.clone(), on_banner_dismiss as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::DISMISS_REMINDER),
            ),
    )
}

/// "Deleted "x". [Undo]" after a delete; the notice otherwise.
fn undo_line(s: &Tasks, app: &RefAny) -> Option<Dom> {
    if s.notice.is_empty() {
        return None;
    }
    let mut row = Dom::create_div()
        .with_id(ids::NOTICE)
        .with_css(BAR_ROW)
        .with_child(Dom::create_span_with_text(s.notice.as_str()).with_css("font-size: 0.8125rem; min-width: 0px; overflow-wrap: anywhere;"));
    if s.undo.is_some() {
        row.add_child(
            Button::with_type(label("aztasks-undo"), ButtonType::Link)
                .with_on_click(app.clone(), on_undo as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::UNDO),
        );
    }
    row.add_child(
        Button::create("")
            .with_icon("close")
            .with_on_click(app.clone(), on_notice_close as ButtonOnClickCallbackType)
            .dom()
            .with_accessibility_name(label("aztasks-close-notice")),
    );
    Some(row)
}

/// What the quick-add field says while it is empty. A desktop gives an example of what the line understands. A phone's field is
/// too narrow for it, and a placeholder is not shortened by an ellipsis, so a phone says only where the task goes.
#[must_use]
pub fn quick_add_placeholder(s: &Tasks) -> String {
    match (&s.view, s.phone) {
        (View::List(id), true) => t_args("aztasks-quick-add-to-phone", &[("list", Arg::from(s.list_name(id)))]),
        (View::List(id), false) => t_args("aztasks-quick-add-to", &[("list", Arg::from(s.list_name(id)))]),
        (_, true) => t("aztasks-add-task"),
        (_, false) => t("aztasks-quick-add"),
    }
}

/// The quick-add line: the field and "Add".
fn quick_add(s: &Tasks, app: &RefAny) -> Dom {
    let placeholder = quick_add_placeholder(s);
    Dom::create_div()
        .with_css(QUICK_ROW)
        .with_child(
            TextInput::create()
                .with_text(s.quick.text.as_str())
                .with_placeholder(placeholder)
                .with_accessibility_name(label("aztasks-add-task"))
                .with_on_text_input(app.clone(), on_quick_text as TextInputOnTextInputCallbackType)
                .with_on_virtual_key_down(app.clone(), on_quick_key as TextInputOnVirtualKeyDownCallbackType)
                .dom()
                .with_id(ids::QUICK_ADD)
                .with_css("flex-grow: 1; min-width: 0px;"),
        )
        .with_child(
            Button::with_type(label("aztasks-add"), ButtonType::Primary)
                .with_icon("add")
                .with_on_click(app.clone(), on_quick_add_click as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::QUICK_ADD_BUTTON),
        )
}

/// What the quick-add line recognized, as chips (a click takes a part literally).
fn quick_chips(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Option<Dom> {
    if s.quick.text.trim().is_empty() {
        return None;
    }
    let parsed = s.parse_quick(&s.quick.text, now);
    if parsed.parts.is_empty() {
        return None;
    }
    let mut row = Dom::create_div().with_id(ids::QUICK_CHIPS).with_css(CHIPS_ROW).with_child(
        Dom::create_span_with_text(format!("\u{201c}{}\u{201d}", parsed.title)).with_css("font-size: 0.75rem;"),
    );
    for part in &parsed.parts {
        let kind = match part.kind {
            PartKind::Date | PartKind::Time => ChipKind::Primary,
            PartKind::Repeat => ChipKind::Info,
            PartKind::Priority | PartKind::Flag => ChipKind::Warning,
            PartKind::Tag | PartKind::List => ChipKind::Default,
        };
        row.add_child(
            Chip::with_kind(part.label.as_str(), kind)
                .with_on_click(
                    RefAny::new(ChipRef {
                        app: app.clone(),
                        start: part.start,
                    }),
                    on_chip_click as ChipOnClickCallbackType,
                )
                .dom(),
        );
    }
    row.add_child(Dom::create_span_with_text(label("aztasks-enter-add-click-part")).with_css(HINT));
    Some(row)
}

/// The sections, or the view's empty state.
fn body(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
    if !s.loaded {
        return ShellEmptyState::create(label("aztasks-reading-your-tasks")).with_icon("hourglass_empty").dom();
    }
    // The planned month or the board, when the view shows one (`layouts.rs`).
    if let Some(other) = crate::layouts::body(s, app, now) {
        return other;
    }
    let sections = s.sections(now);
    if sections.iter().all(|x| x.tasks.is_empty()) {
        return empty_state(s, app);
    }
    let (plan, left_out) = s.list_plan(&sections);
    let show_list = !matches!(s.view, View::List(_));
    let mut scroll = Dom::create_div()
        .with_id(ids::TASK_LIST)
        .with_css(SCROLL)
        .with_accessibility_name(label("aztasks-tasks"));
    // The title rows and the rows of the tasks are the box's direct children, in the order of
    // `nav::rows_of`: the rows the list reports in view are told apart from them by their place.
    for (section, built) in sections.iter().zip(&plan) {
        if built.header {
            scroll.add_child(header_dom(s, app, section));
        }
        for &i in &built.tasks {
            scroll.add_child(row(s, app, &s.tasks[i], now, show_list));
        }
    }
    if left_out > 0 {
        scroll.add_child(
            Dom::create_span_with_text(t_args("aztasks-more-tasks", &[("count", Arg::from(left_out))]))
                .with_css(format!("{HINT} padding: 8px; flex-shrink: 0;")),
        );
    }
    scroll.with_callback(EventFilter::Hover(HoverEventFilter::ScrollEnd), app.clone(), on_list_scrolled)
}

/// What an empty view says.
fn empty_state(s: &Tasks, app: &RefAny) -> Dom {
    if s.tasks.is_empty() {
        return ShellEmptyState::create(label("aztasks-no-tasks-yet"))
            .with_icon("task_alt")
            .with_detail(label("aztasks-type-one-above-like"))
            .with_action_label(label("aztasks-settings-add-sample"))
            .with_on_action(app.clone(), on_load_sample as ButtonOnClickCallbackType)
            .dom();
    }
    let (icon, title, detail) = match &s.view {
        View::Smart(Smart::Today) => ("wb_sunny", t("aztasks-empty-today"), "aztasks-empty-today-what"),
        View::Smart(Smart::Upcoming) => ("date_range", t("aztasks-empty-upcoming"), "aztasks-empty-upcoming-what"),
        View::Smart(Smart::Scheduled) => ("event", t("aztasks-empty-scheduled"), "aztasks-empty-scheduled-what"),
        View::Smart(Smart::Flagged) => ("flag", t("aztasks-empty-flagged"), "aztasks-empty-flagged-what"),
        View::Smart(Smart::All) => ("inbox", t("aztasks-empty-all"), "aztasks-empty-all-what"),
        View::Smart(Smart::Completed) => ("task_alt", t("aztasks-empty-completed"), "aztasks-empty-completed-what"),
        View::List(id) => (
            "checklist",
            t_args("aztasks-empty-list", &[("list", Arg::from(s.list_name(id)))]),
            "aztasks-empty-list-what",
        ),
        View::Tag(tag) => (
            "sell",
            t_args("aztasks-empty-tag", &[("tag", Arg::from(tag.as_str()))]),
            "aztasks-empty-tag-what",
        ),
        View::Search(q) => (
            "search",
            t_args("aztasks-empty-search", &[("query", Arg::from(q.as_str()))]),
            "aztasks-empty-search-what",
        ),
    };
    ShellEmptyState::create(title).with_icon(icon).with_detail(label(detail)).dom()
}

/// A section's title row (a fold button for "Completed (n)"): a direct child of the scroll box.
fn header_dom(s: &Tasks, app: &RefAny, section: &Section) -> Dom {
    match section.kind {
        SectionKind::Completed => {
            let arrow = if s.completed_open { "\u{25be}" } else { "\u{25b8}" };
            Button::with_type(format!("{arrow} {}", section.title), ButtonType::Link)
                .with_on_click(app.clone(), on_fold_completed as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::COMPLETED_TOGGLE)
                .with_css("align-self: flex-start; margin: 8px 0px 4px 0px; flex-shrink: 0;")
        }
        SectionKind::Overdue => Dom::create_h3_with_text(section.title.to_uppercase())
            .with_id(ids::section(&section.key))
            .with_css(SECTION_OVERDUE),
        SectionKind::Plain => Dom::create_h3_with_text(section.title.to_uppercase())
            .with_id(ids::section(&section.key))
            .with_css(SECTION_TITLE),
    }
}

/// One task's row.
pub(crate) fn row(s: &Tasks, app: &RefAny, t: &Task, now: NaiveDateTime, show_list: bool) -> Dom {
    let today = now.date();
    let selected = s.is_selected(&t.id);
    let check = CheckBox::create(t.is_done())
        .with_accessibility_name(t_args("aztasks-complete-task", &[("title", Arg::from(t.title.as_str()))]))
        .with_on_toggle(row_ref(app, &t.id), on_check as CheckBoxOnToggleCallbackType)
        .dom()
        .with_id(ids::task_check(&t.id));

    let mut title_line = Dom::create_div().with_css(TITLE_LINE);
    if t.priority != Priority::None {
        title_line.add_child(
            Dom::create_span_with_text(t.priority.mark())
                .with_css(PRIORITY)
                .with_accessibility_name(t_args(
                    "aztasks-priority-of",
                    &[("priority", Arg::from(azul_appkit::l10n::t(t.priority.message_id())))],
                )),
        );
    }
    title_line.add_child(
        Dom::create_span_with_text(t.title.as_str())
            .with_class(ids::TASK_TITLE_CLASS)
            .with_css(if t.is_done() { TITLE_DONE } else { TITLE }),
    );
    if t.flagged {
        title_line.add_child(Dom::create_icon("flag").with_css(FLAG).with_accessibility_name(label("aztasks-smart-flagged")));
    }

    let mut meta = Dom::create_div().with_css(META_LINE);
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
        meta.add_child(Chip::with_kind(label, kind).dom().with_class(ids::DUE_CHIP_CLASS));
        any_meta = true;
    }
    if let Some(rule) = &t.repeat {
        meta.add_child(Dom::create_span_with_text(format!("\u{21bb} {}", t_said(&rule.description()))));
        any_meta = true;
    }
    if t.reminder.is_some() && !t.is_done() {
        if let Some(when) = reminders::describe(t, s.settings.reminder_time, today) {
            meta.add_child(
                Dom::create_icon("alarm")
                    .with_accessibility_name(t_args("aztasks-reminder-when", &[("when", Arg::from(when))])),
            );
            any_meta = true;
        }
    }
    if show_list {
        if let Some(li) = s.list_index(&t.list) {
            let l = &s.lists[li];
            meta.add_child(Dom::create_span_with_text(l.name.as_str()).with_css(format!(
                "color: {}; @media (prefers-color-scheme: dark) {{ color: {}; }}",
                l.color.hex(false),
                l.color.hex(true)
            )));
            any_meta = true;
        }
    }
    if let Some((done, total)) = t.subtask_progress() {
        meta.add_child(Dom::create_span_with_text(format!("\u{2611} {done}/{total}")));
        any_meta = true;
    }
    for tag in &t.tags {
        meta.add_child(Dom::create_span_with_text(format!("#{tag}")));
        any_meta = true;
    }
    if !t.attachments.is_empty() {
        meta.add_child(Dom::create_icon("attach_file").with_accessibility_name(t_args(
            "aztasks-attachments",
            &[("count", Arg::from(t.attachments.len()))],
        )));
        any_meta = true;
    }

    let mut text = Dom::create_div().with_css(ROW_TEXT).with_child(title_line);
    if any_meta {
        text.add_child(meta);
    }
    if let Some(first) = t.notes.lines().find(|l| !l.trim().is_empty()) {
        text.add_child(Dom::create_span_with_text(first.trim()).with_css(NOTES));
    }

    let (decls, blocks) = if selected {
        (ROW_SELECTED_DECLS, ROW_SELECTED_BLOCKS)
    } else {
        (ROW_DECLS, ROW_BLOCKS)
    };
    let min = if s.phone { ROW_MIN_PHONE } else { ROW_MIN_DESKTOP };
    let mut row = Dom::create_div()
        .with_id(ids::task_row(&t.id))
        .with_class(ids::TASK_ROW_CLASS)
        .with_css(format!("{decls} {min} {blocks}"))
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_name(t.title.as_str())
        .with_attribute(AttributeType::draggable(true))
        .with_child(check)
        .with_child(text);
    if selected {
        row.add_class(ids::TASK_ROW_SELECTED_CLASS);
    }
    row.add_callback(
        EventFilter::Hover(HoverEventFilter::MouseDown),
        row_ref(app, &t.id),
        on_row_down,
    );
    row.add_callback(
        EventFilter::Hover(HoverEventFilter::LongPress),
        row_ref(app, &t.id),
        on_row_long_press,
    );
    row.add_callback(
        EventFilter::Hover(HoverEventFilter::DragStart),
        row_ref(app, &t.id),
        on_row_drag_start,
    );
    row.add_callback(
        EventFilter::Hover(HoverEventFilter::DragOver),
        row_ref(app, &t.id),
        on_row_drag_over,
    );
    row.add_callback(
        EventFilter::Hover(HoverEventFilter::Drop),
        row_ref(app, &t.id),
        on_row_drop,
    );
    row
}

// ==== Callbacks: rows ====

pub(crate) extern "C" fn on_row_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let mods = info.get_key_modifiers();
    with_row(&mut data, &mut info, |_info, _app, s, id| {
        s.select(id, mods.shift, mods.primary_down());
        s.sync_drafts();
    })
}

/// A long press on a task (a phone): the task is chosen and its sheet opens.
pub(crate) extern "C" fn on_row_long_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_row(&mut data, &mut info, |_info, _app, s, id| {
        if !s.phone {
            return;
        }
        s.select(id, false, false);
        s.sync_drafts();
        s.sheet = Some(Sheet::Task(id.to_string()));
    })
}

/// The list's scroll came to rest: the SELECTION and the Preview follow the task at the top edge
/// unless a choice holds them (`Tasks::scrolled`, `azul_appkit::follow`).
extern "C" fn on_list_scrolled(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((first, end)) = azul_appkit::list::rows_in_view(&info) else {
        return Update::DoNothing;
    };
    let Some(mut s) = data.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    if s.scrolled(first, end) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

extern "C" fn on_check(mut data: RefAny, mut info: CallbackInfo, _state: CheckBoxState) -> Update {
    with_row(&mut data, &mut info, |_info, _app, s, id| {
        if let Some(i) = s.index_of(id) {
            s.toggle_done(i, state::now());
        }
    })
}

pub(crate) extern "C" fn on_row_drag_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data
        .downcast_ref::<RowRef>()
        .map(|r| (r.app.clone(), r.id.clone()))
    else {
        return Update::DoNothing;
    };
    info.set_drag_data(DRAG_MIME, id.clone().into_bytes());
    if let Some(mut s) = app.downcast_mut::<Tasks>() {
        s.drag = Some(id);
    }
    Update::DoNothing
}

extern "C" fn on_row_drag_over(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

extern "C" fn on_row_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_row(&mut data, &mut info, |info, app, s, target| {
        let Some(moving) = s.drag.take() else {
            return;
        };
        if moving == target {
            return;
        }
        let moves = s.drop_before(&moving, Some(target));
        crate::jobs::move_files(info, app, s, moves);
    })
}

// ==== Callbacks: quick add ====

/// What a quick-add chip carries: the word its part starts at.
struct ChipRef {
    app: RefAny,
    start: usize,
}

extern "C" fn on_chip_click(mut data: RefAny, mut info: CallbackInfo, _state: ChipState) -> Update {
    let Some((mut app, start)) = data
        .downcast_ref::<ChipRef>()
        .map(|r| (r.app.clone(), r.start))
    else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, &mut info, |_info, _app, s| {
        if !s.quick.ignore.contains(&start) {
            s.quick.ignore.push(start);
        }
        s.quick.shown.clear();
    })
}

extern "C" fn on_quick_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let Some(mut s) = data.downcast_mut::<Tasks>() else {
        return OnTextInputReturn {
            update: Update::DoNothing,
            valid: TextInputValid::Yes,
        };
    };
    let text = state.get_text().as_str().to_string();
    if text.trim().is_empty() {
        s.quick.ignore.clear();
    }
    s.quick.text = text;
    // The chips change only when a part is recognized or lost: rebuild only then.
    let labels: Vec<String> = s
        .parse_quick(&s.quick.text.clone(), state::now())
        .parts
        .into_iter()
        .map(|p| p.label)
        .collect();
    let update = if labels == s.quick.shown {
        Update::DoNothing
    } else {
        s.quick.shown = labels;
        Update::RefreshDom
    };
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// Adds the line's task and empties the line.
fn add_quick(info: &mut CallbackInfo, s: &mut Tasks) {
    let now = state::now();
    let parsed = s.parse_quick(&s.quick.text.clone(), now);
    if parsed.title.trim().is_empty() {
        return;
    }
    s.add_parsed(parsed, now);
    s.sync_drafts();
    s.quick = state::QuickAdd::default();
    // The emptied line is the app's: take the typing as seen, so the rebuild shows it empty.
    let revision = info.get_document_text_revision();
    info.mark_text_revision_synced(revision);
}

extern "C" fn on_quick_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            let text = state.get_text().as_str().to_string();
            let update = crate::with_tasks(&mut data, &mut info, |info, _app, s| {
                s.quick.text = text;
                add_quick(info, s);
            });
            info.prevent_default();
            OnTextInputReturn {
                update,
                valid: TextInputValid::Yes,
            }
        }
        Some(VirtualKeyCode::Escape) => {
            let update = crate::with_tasks(&mut data, &mut info, |info, _app, s| {
                s.quick = state::QuickAdd::default();
                let revision = info.get_document_text_revision();
                info.mark_text_revision_synced(revision);
            });
            OnTextInputReturn {
                update,
                valid: TextInputValid::Yes,
            }
        }
        _ => keep,
    }
}

extern "C" fn on_quick_add_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, _app, s| add_quick(info, s))
}

// ==== Callbacks: the rest of the pane ====

extern "C" fn on_fold_completed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        s.completed_open = !s.completed_open;
    })
}

extern "C" fn on_undo(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| s.undo_delete())
}

extern "C" fn on_notice_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        s.notice.clear();
        s.files.last_error.clear();
        // The undo is gone with its line: the deleted tasks' files go too.
        if let Some(undo) = s.undo.take() {
            crate::jobs::delete_files(info, app, s, undo.prefixes);
        }
    })
}

extern "C" fn on_load_sample(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| s.add_sample(state::now()))
}

/// "Show": selects the first task reminding (in a view that holds it).
extern "C" fn on_banner_show(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        let Some(id) = s.banners.first().cloned() else {
            return;
        };
        let Some(i) = s.index_of(&id) else {
            return;
        };
        let list = s.tasks[i].list.clone();
        s.show(View::List(list));
        s.select(&id, false, false);
        s.sync_drafts();
        s.banners.clear();
    })
}

/// "Snooze 10 min": every reminding task reminds again in ten minutes.
extern "C" fn on_banner_snooze(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| {
        let at = state::now() + chrono::Duration::minutes(10);
        for id in std::mem::take(&mut s.banners) {
            if let Some(i) = s.index_of(&id) {
                s.tasks[i].reminder = Some(Reminder::At(at));
                s.tasks[i].reminded = None;
                s.save_task(i);
            }
        }
    })
}

extern "C" fn on_banner_dismiss(mut data: RefAny, mut info: CallbackInfo) -> Update {
    crate::with_tasks(&mut data, &mut info, |_info, _app, s| s.banners.clear())
}

#[cfg(test)]
#[path = "list_test.rs"]
mod list_test;
