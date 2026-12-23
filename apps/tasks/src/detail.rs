//! The task in the Preview: the task itself (its check box, its title, a line of what it is) and, behind
//! the (?) buttons of the Preview's header, what is ABOUT it - the schedule (due date and time, repeat,
//! reminder), the steps, the notes, the properties (priority, flag, list, tags) and the files. Nothing
//! of that is dumped into the pane by default (the user's rule for the Preview); each is the small
//! popover of one `PreviewDetail` (`ui_preview.rs` assembles them, `nav::DETAILS` is their order).
//!
//! Text is typed into drafts (`Tasks::drafts`) and written into the task on Enter, on leaving the field
//! and when the selection changes; every other control writes at once. The popover is the engine's:
//! it keeps open across the rebuild each change asks for, and on a phone it lies INLINE over the
//! window. Every size of text is in `rem`. Element ids for scripts: `#detail`, `#detail-title`,
//! `#detail-notes`, `#add-step`, `#add-tag`, `#detail-repeat`, `#detail-reminder`, `#detail-list`,
//! `#detail-priority`, `#detail-delete`, `#attach`.

use std::path::PathBuf;

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DatePickerOnChangeCallbackType,
        DateRepeatPickerOnChangeCallbackType, DropDownOnChoiceChangeCallbackType, SegmentedOnChangeCallbackType,
        SwitchOnToggleCallbackType, TextAreaOnFocusLostCallbackType, TextAreaOnTextInputCallbackType,
        TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
        TimePickerOnChangeCallbackType, TokenInputOnEventCallbackType,
    },
    dialog::{FileDialog, FileOpenResult},
    dom::VirtualKeyCode,
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{
        ButtonType, CheckBoxState, DatePicker, DatePickerState, DateRepeatPicker, DateRepeatRule, DropDown,
        OnTextInputReturn, Segmented, SegmentedState, Switch, SwitchState, TextArea, TextAreaState,
        TextInputState, TextInputValid, TimePicker, TimePickerState, TokenInput, TokenInputEvent,
        TokenInputEventKind, TokenInputState,
    },
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use azul_appkit::{
    arrive,
    l10n::{self, t_args, t_said, Arg},
};

use crate::{
    ids,
    model::{self, Priority, Reminder, Task},
    recur::Repeat,
    reminders::{self, Preset},
    repeat_form, schedule,
    state::{self, Tasks},
    ui_kept, views,
};

// ==== Styles ====

const TITLE_ROW: &str = "display: flex; flex-direction: row; align-items: center; gap: 8px; \
                         padding: 10px 12px 4px 12px;";
const FACTS: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; \
                     gap: 6px; padding: 0px 12px 8px 12px; font-size: 0.75rem; \
                     color: system:secondary-text;";
const POPOVER: &str = "display: flex; flex-direction: column; gap: 10px; min-width: 0px; max-width: 100%;";
const FIELD: &str = "display: flex; flex-direction: row; align-items: center; gap: 8px; \
                     flex-wrap: wrap;";
const LABEL: &str = "font-size: 0.75rem; color: system:secondary-text; min-width: 4.5rem;";
const GROUP_TITLE: &str = "font-size: 0.6875rem; font-weight: bold; letter-spacing: 0.5px; color: \
                           system:secondary-text; margin-top: 6px;";
const STEP_ROW: &str = "display: flex; flex-direction: row; align-items: center; gap: 8px; \
                        padding: 2px 0px;";
const STEP_DONE: &str = "color: system:secondary-text; text-decoration: line-through; \
                         flex-grow: 1; min-width: 0px;";
const STEP: &str = "flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;";
const META: &str = "font-size: 0.6875rem; color: system:secondary-text;";
const RULE: &str = "height: 1px; background: system:separator; margin: 4px 0px;";

/// Keys of the resources (or words as they are), said.
fn strings(items: &[&str]) -> StringVec {
    l10n::labels(items)
}

fn owned(items: Vec<String>) -> StringVec {
    StringVec::from(items.into_iter().map(AzString::from).collect::<Vec<_>>())
}

/// A field's label: a key of the resources, or words as they are.
fn label(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text)).with_css(LABEL)
}

fn field(name: &str, control: Dom) -> Dom {
    Dom::create_div().with_css(FIELD).with_child(label(name)).with_child(control)
}

/// What a detail control carries: the app, the task, and a number (a step, a weekday).
struct DetailRef {
    app: RefAny,
    task: String,
    n: usize,
}

fn detail_ref(app: &RefAny, task: &str, n: usize) -> RefAny {
    RefAny::new(DetailRef {
        app: app.clone(),
        task: task.to_string(),
        n,
    })
}

/// Runs `f` on task `task` (index) with the control's number; saves the task, pumps the
/// queue and rebuilds.
fn with_task(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut CallbackInfo, &RefAny, &mut Tasks, usize, usize),
) -> Update {
    let Some((mut app, task, n)) = data
        .downcast_ref::<DetailRef>()
        .map(|r| (r.app.clone(), r.task.clone(), r.n))
    else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, info, |info, app, s| {
        if let Some(i) = s.index_of(&task) {
            f(info, app, s, i, n);
            if s.tasks.get(i).is_some_and(|t| t.id == task) {
                s.save_task(i);
            }
        }
    })
}

// ==== The task itself ====

/// The task in the Preview's pane: its check box and title (typed into the drafts), and a line of
/// what it is - the due day, the repeat, the list, the priority, the flag, the tags. The rest is
/// behind the (?) buttons.
pub fn task_pane(s: &Tasks, app: &RefAny, t: &Task, now: NaiveDateTime) -> Dom {
    let today = now.date();
    let title = if s.drafts.task == t.id {
        s.drafts.title.as_str()
    } else {
        t.title.as_str()
    };
    let mut facts = Dom::create_div().with_css(FACTS);
    if let Some(done) = t.completed {
        facts.add_child(Dom::create_span_with_text(t_args(
            "aztasks-completed-on",
            &[("day", Arg::from(model::day_label(done.date(), today)))],
        )));
    } else if let Some(due) = views::due_label(t, today) {
        let kind = if views::is_overdue(t, now) {
            azul::widgets::ChipKind::Danger
        } else if t.due == Some(today) {
            azul::widgets::ChipKind::Primary
        } else {
            azul::widgets::ChipKind::Default
        };
        facts.add_child(azul::widgets::Chip::with_kind(due, kind).dom().with_class(ids::DUE_CHIP_CLASS));
    }
    if let Some(rule) = &t.repeat {
        facts.add_child(Dom::create_span_with_text(format!("\u{21bb} {}", t_said(&rule.description()))));
    }
    if t.priority != Priority::None {
        facts.add_child(
            Dom::create_span_with_text(t.priority.mark())
                .with_css("font-weight: bold; color: system:warning;")
                .with_accessibility_name(t_args(
                    "aztasks-priority-of",
                    &[("priority", Arg::from(l10n::t(t.priority.message_id())))],
                )),
        );
    }
    if t.flagged {
        facts.add_child(
            Dom::create_icon("flag")
                .with_css("color: system:warning;")
                .with_accessibility_name(l10n::label("aztasks-smart-flagged")),
        );
    }
    if let Some(li) = s.list_index(&t.list) {
        let l = &s.lists[li];
        facts.add_child(Dom::create_span_with_text(l.name.as_str()).with_css(format!(
            "color: {}; @media (prefers-color-scheme: dark) {{ color: {}; }}",
            l.color.hex(false),
            l.color.hex(true)
        )));
    }
    for tag in &t.tags {
        facts.add_child(Dom::create_span_with_text(format!("#{tag}")));
    }
    let mut pane = Dom::create_div()
        .with_id(ids::DETAIL)
        .with_css("display: flex; flex-direction: column; min-width: 0px;")
        .with_child(
            Dom::create_div()
                .with_css(TITLE_ROW)
                .with_child(
                    CheckBox::create(t.is_done())
                        .with_accessibility_name(l10n::label("aztasks-smart-completed"))
                        .with_on_toggle(detail_ref(app, &t.id, 0), on_done as CheckBoxOnToggleCallbackType)
                        .dom()
                        .with_id(ids::DETAIL_DONE),
                )
                .with_child(
                    TextInput::create()
                        .with_text(title)
                        .with_placeholder(l10n::label("aztasks-title"))
                        .with_accessibility_name(l10n::label("aztasks-title"))
                        .with_on_text_input(app.clone(), on_title_text as TextInputOnTextInputCallbackType)
                        .with_on_virtual_key_down(app.clone(), on_title_key as TextInputOnVirtualKeyDownCallbackType)
                        .with_on_focus_lost(app.clone(), on_title_blur as TextInputOnFocusLostCallbackType)
                        .dom()
                        .with_id(ids::DETAIL_TITLE)
                        .with_css("flex-grow: 1; min-width: 0px; font-size: 1rem;"),
                ),
        )
        .with_child(facts);
    if let Some(kept) = ui_kept::of_task(s, app, t, today) {
        pane.add_child(kept);
    }
    pane
}

// ==== What is behind the (?) buttons ====

/// Behind the Schedule button: the due day and time, the repeat, the reminder.
pub fn schedule_dom(s: &Tasks, app: &RefAny, t: &Task, today: NaiveDate) -> Dom {
    Dom::create_div()
        .with_css(POPOVER)
        .with_child(due(s, app, t, today))
        .with_child(repeat(s, app, t, today))
        .with_child(reminder(s, app, t, today))
}

/// Behind the Steps button: the sub-tasks and the line that adds one.
pub fn steps_dom(s: &Tasks, app: &RefAny, t: &Task) -> Dom {
    let typed = if s.drafts.task == t.id { s.drafts.step.as_str() } else { "" };
    Dom::create_div().with_css(POPOVER).with_child(steps(app, t, typed))
}

/// Behind the Notes button: the notes, typed into the drafts.
pub fn notes_dom(s: &Tasks, app: &RefAny, t: &Task) -> Dom {
    let notes = if s.drafts.task == t.id {
        s.drafts.notes.as_str()
    } else {
        t.notes.as_str()
    };
    Dom::create_div().with_css(POPOVER).with_child(
        TextArea::create()
            .with_text(notes)
            .with_placeholder(l10n::label("aztasks-notes"))
            .with_accessibility_name(l10n::label("aztasks-notes"))
            .with_on_text_input(app.clone(), on_notes_text as TextAreaOnTextInputCallbackType)
            .with_on_focus_lost(app.clone(), on_notes_blur as TextAreaOnFocusLostCallbackType)
            .dom()
            .with_id(ids::DETAIL_NOTES)
            .with_css("min-height: 6rem; min-width: 0px; width: 100%;"),
    )
}

/// Behind the Organize button: the priority, the flag, the list, the tags and Delete.
pub fn organize_dom(s: &Tasks, app: &RefAny, t: &Task) -> Dom {
    Dom::create_div()
        .with_css(POPOVER)
        .with_child(field(
            "kit-task-sort-priority",
            Segmented::create(strings(&Priority::ALL.map(Priority::message_id)))
                .with_selected_index(t.priority.index())
                .with_on_change(detail_ref(app, &t.id, 0), on_priority as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::DETAIL_PRIORITY),
        ))
        .with_child(field(
            "aztasks-smart-flagged",
            Switch::create(t.flagged)
                .with_accessibility_name(l10n::label("aztasks-smart-flagged"))
                .with_on_toggle(detail_ref(app, &t.id, 0), on_flag as SwitchOnToggleCallbackType)
                .dom()
                .with_id(ids::DETAIL_FLAG),
        ))
        .with_child(list_field(s, app, t))
        .with_child(tags(s, app, t))
        .with_child(Dom::create_div().with_css(RULE))
        .with_child(
            Button::with_type(l10n::label("aztasks-cmd-delete"), ButtonType::Danger)
                .with_icon("delete")
                .with_on_click(detail_ref(app, &t.id, 0), on_delete as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::DETAIL_DELETE)
                .with_css("align-self: flex-start;"),
        )
}

/// Behind the Files button: the files next to the task, and when it was made and completed.
pub fn files_dom(app: &RefAny, t: &Task, today: NaiveDate) -> Dom {
    Dom::create_div()
        .with_css(POPOVER)
        .with_child(attachments(app, t))
        .with_child(Dom::create_div().with_css(RULE))
        .with_child(footer(t, today))
}

/// "STEPS 2 of 4", each step's box, title and remove button, then "Add a step" with what is `typed`.
fn steps(app: &RefAny, t: &Task, typed: &str) -> Dom {
    let heading = match t.subtask_progress() {
        Some((done, total)) => t_args("aztasks-steps-of", &[("done", Arg::from(done)), ("total", Arg::from(total))]),
        None => l10n::t("aztasks-steps"),
    };
    let mut out = Dom::create_div()
        .with_id(ids::STEPS)
        .with_css("display: flex; flex-direction: column;")
        .with_child(Dom::create_span_with_text(heading).with_css(GROUP_TITLE));
    for (n, step) in t.subtasks.iter().enumerate() {
        out.add_child(
            Dom::create_div()
                .with_css(STEP_ROW)
                .with_child(
                    CheckBox::create(step.done)
                        .with_accessibility_name(t_args("aztasks-step-done", &[("step", Arg::from(step.title.as_str()))]))
                        .with_on_toggle(detail_ref(app, &t.id, n), on_step_done as CheckBoxOnToggleCallbackType)
                        .dom()
                        .with_id(ids::step(n)),
                )
                .with_child(
                    Dom::create_span_with_text(step.title.as_str())
                        .with_css(if step.done { STEP_DONE } else { STEP }),
                )
                .with_child(
                    Button::create("")
                        .with_icon("close")
                        .with_on_click(detail_ref(app, &t.id, n), on_step_remove as ButtonOnClickCallbackType)
                        .dom()
                        .with_accessibility_name(t_args("aztasks-step-remove", &[("step", Arg::from(step.title.as_str()))])),
                ),
        );
    }
    out.with_child(
        TextInput::create()
            .with_text(typed)
            .with_placeholder(l10n::label("aztasks-add-step"))
            .with_accessibility_name(l10n::label("aztasks-add-step"))
            .with_on_text_input(app.clone(), on_step_text as TextInputOnTextInputCallbackType)
            .with_on_virtual_key_down(app.clone(), on_step_key as TextInputOnVirtualKeyDownCallbackType)
            .with_on_focus_lost(app.clone(), on_step_blur as TextInputOnFocusLostCallbackType)
            .dom()
            .with_id(ids::ADD_STEP),
    )
}

/// The due date: quick days when there is none; the date, the time (or "Add time") and
/// "Clear" when there is one.
fn due(s: &Tasks, app: &RefAny, t: &Task, today: NaiveDate) -> Dom {
    let mut row = Dom::create_div().with_css(FIELD).with_child(label("aztasks-due"));
    match t.due {
        None => {
            for (n, name) in ["kit-date-today", "kit-date-tomorrow", "aztasks-next-week"].iter().enumerate() {
                row.add_child(
                    Button::create(l10n::label(name))
                        .with_on_click(detail_ref(app, &t.id, n), on_due_quick as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::due_quick(n)),
                );
            }
        }
        Some(date) => {
            row.add_child(
                DatePicker::create(u32::try_from(date.year()).unwrap_or(1970), date.month(), date.day())
                    .with_today(u32::try_from(today.year()).unwrap_or(1970), today.month(), today.day())
                    // The week start setting (Settings > General).
                    .with_week_start(repeat_form::picker_week_start(s.settings.week_start))
                    .with_accessibility_name(l10n::label("aztasks-due-date"))
                    .with_on_change(detail_ref(app, &t.id, 0), on_due_date as DatePickerOnChangeCallbackType)
                    .dom()
                    .with_id(ids::DETAIL_DUE),
            );
            match t.due_time {
                Some(time) => row.add_child(
                    TimePicker::create(time.hour(), time.minute())
                        .with_24h(true)
                        .with_accessibility_name(l10n::label("aztasks-due-time"))
                        .with_on_change(detail_ref(app, &t.id, 0), on_due_time as TimePickerOnChangeCallbackType)
                        .dom()
                        .with_id(ids::DETAIL_TIME),
                ),
                None => row.add_child(
                    Button::create(l10n::label("aztasks-add-time"))
                        .with_icon("schedule")
                        .with_on_click(detail_ref(app, &t.id, 0), on_add_time as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::ADD_TIME),
                ),
            }
            if t.due_time.is_some() {
                row.add_child(
                    Button::create(l10n::label("aztasks-no-time"))
                        .with_on_click(detail_ref(app, &t.id, 1), on_add_time as ButtonOnClickCallbackType)
                        .dom(),
                );
            }
            row.add_child(
                Button::create(l10n::label("aztasks-clear"))
                    .with_on_click(detail_ref(app, &t.id, 3), on_due_quick as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::DUE_CLEAR),
            );
            row.add_child(
                Dom::create_span_with_text(model::day_label(date, today)).with_css(META),
            );
        }
    }
    row
}

/// The repeat: the preset control, and the editor for a custom rule.
fn repeat(s: &Tasks, app: &RefAny, t: &Task, today: NaiveDate) -> Dom {
    let preset = schedule::repeat_preset(t.repeat.as_ref());
    let mut out = Dom::create_div().with_css("display: flex; flex-direction: column; gap: 6px;");
    out.add_child(field(
        "aztasks-repeat",
        DropDown::create(strings(&schedule::REPEATS))
            .with_selected(preset)
            .with_accessibility_name(l10n::label("aztasks-repeat"))
            .with_on_choice_change(detail_ref(app, &t.id, 0), on_repeat as DropDownOnChoiceChangeCallbackType)
            .dom()
            .with_id(ids::DETAIL_REPEAT),
    ));
    let editing = s.drafts.custom_repeat && s.drafts.task == t.id;
    if let Some(rule) = t.repeat.as_ref().filter(|_| editing || preset == schedule::REPEATS.len() - 1) {
        // The custom repeat is azul's DateRepeatPicker (AzCalendar's too): every N days /
        // weeks on days / months / years, from completion; a to-do's repeat has no end and no
        // "second Wednesday", so the editor leaves those out.
        let due = t.due.unwrap_or(today);
        out.add_child(
            DateRepeatPicker::create(repeat_form::rule_of(Some(rule), due))
                .with_week_start(repeat_form::picker_week_start(s.settings.week_start))
                .with_completion_option(true)
                .with_end_option(false)
                .with_month_weekday_option(false)
                .with_accessibility_name(l10n::label("aztasks-custom-repeat"))
                .with_on_change(
                    detail_ref(app, &t.id, 0),
                    on_repeat_rule as DateRepeatPickerOnChangeCallbackType,
                )
                .dom()
                .with_id(ids::REPEAT_EDITOR),
        );
        out.add_child(Dom::create_span_with_text(t_said(&rule.description())).with_css(META));
    }
    out
}

/// The reminder: a preset, a date and time for "On a date...", and when it goes off.
fn reminder(s: &Tasks, app: &RefAny, t: &Task, today: NaiveDate) -> Dom {
    let preset = reminders::preset_of(t.reminder);
    let mut row = Dom::create_div().with_css(FIELD).with_child(label("aztasks-remind-me")).with_child(
        DropDown::create(strings(&Preset::ALL.map(Preset::label)))
            .with_selected(preset.index())
            .with_accessibility_name(l10n::label("aztasks-reminder"))
            .with_on_choice_change(detail_ref(app, &t.id, 0), on_reminder as DropDownOnChoiceChangeCallbackType)
            .dom()
            .with_id(ids::DETAIL_REMINDER),
    );
    if let Some(Reminder::At(at)) = t.reminder {
        row.add_child(
            DatePicker::create(u32::try_from(at.year()).unwrap_or(1970), at.month(), at.day())
                .with_today(u32::try_from(today.year()).unwrap_or(1970), today.month(), today.day())
                .with_week_start(repeat_form::picker_week_start(s.settings.week_start))
                .with_accessibility_name(l10n::label("aztasks-reminder-date"))
                .with_on_change(detail_ref(app, &t.id, 0), on_reminder_date as DatePickerOnChangeCallbackType)
                .dom(),
        );
        row.add_child(
            TimePicker::create(at.hour(), at.minute())
                .with_24h(true)
                .with_accessibility_name(l10n::label("aztasks-settings-reminder-time"))
                .with_on_change(detail_ref(app, &t.id, 0), on_reminder_time as TimePickerOnChangeCallbackType)
                .dom(),
        );
    }
    if let Some(when) = reminders::describe(t, s.settings.reminder_time, today) {
        row.add_child(
            Dom::create_span_with_text(t_args("aztasks-reminds", &[("when", Arg::from(when))])).with_css(META),
        );
    } else if matches!(t.reminder, Some(Reminder::Before(_))) {
        row.add_child(Dom::create_span_with_text(l10n::label("aztasks-set-due-date-reminder")).with_css(META));
    }
    row
}

/// The task's list.
fn list_field(s: &Tasks, app: &RefAny, t: &Task) -> Dom {
    let order = views::lists_in_nav_order(&s.lists);
    let names: Vec<String> = order
        .iter()
        .map(|&i| {
            let l = &s.lists[i];
            if l.group.is_empty() {
                l.name.clone()
            } else {
                format!("{} \u{203a} {}", l.group, l.name)
            }
        })
        .collect();
    let selected = order.iter().position(|&i| s.lists[i].id == t.list).unwrap_or(0);
    field(
        "aztasks-layout-list",
        DropDown::create(owned(names))
            .with_selected(selected)
            .with_accessibility_name(l10n::label("aztasks-layout-list"))
            .with_on_choice_change(detail_ref(app, &t.id, 0), on_list_change as DropDownOnChoiceChangeCallbackType)
            .dom()
            .with_id(ids::DETAIL_LIST),
    )
}

/// The tags: azul's `TokenInput` - the task's tags as chips with their "x", the typed
/// text (Enter, Tab, `,` or `;` adds it), and the tags of the other tasks, the most used
/// first, as the suggestions the typed text is matched against. An added or removed tag is
/// written at once.
fn tags(s: &Tasks, app: &RefAny, t: &Task) -> Dom {
    let tokens = || StringVec::from_vec(t.tags.iter().map(|tag| AzString::from(tag.as_str())).collect());
    let mut state = TokenInputState::create(tokens()).with_text(s.drafts.tag.as_str());
    if let Some(active) = s.drafts.tag_active {
        state = state.with_active(active);
    }
    let suggestions: Vec<AzString> = views::tag_suggestions(&s.tasks, t, usize::MAX)
        .iter()
        .map(|tag| AzString::from(tag.as_str()))
        .collect();
    Dom::create_div()
        .with_id(ids::DETAIL_TAGS)
        .with_css(FIELD)
        .with_child(label("aztasks-tags"))
        .with_child(
            TokenInput::create(tokens(), l10n::label("aztasks-tags"))
                .with_state(state)
                .with_placeholder(l10n::label("aztasks-add-tag"))
                .with_suggestions(StringVec::from_vec(suggestions))
                .with_max_suggestions(TAG_SUGGESTIONS)
                .with_on_event(detail_ref(app, &t.id, 0), on_tags_event as TokenInputOnEventCallbackType)
                .dom()
                .with_id(ids::ADD_TAG)
                .with_css("flex-grow: 1; min-width: 160px;"),
        )
}

/// How many of the other tags the tag field offers.
const TAG_SUGGESTIONS: usize = 6;

/// The files next to the task: open, remove, "Attach a file..." (or drop one here).
fn attachments(app: &RefAny, t: &Task) -> Dom {
    let mut out = Dom::create_div()
        .with_id(ids::ATTACHMENTS)
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(Dom::create_span_with_text(l10n::label("aztasks-files")).with_css(GROUP_TITLE));
    for (n, a) in t.attachments.iter().enumerate() {
        out.add_child(
            Dom::create_div()
                .with_css(STEP_ROW)
                .with_child(Dom::create_icon("description"))
                .with_child(Dom::create_span_with_text(a.name.as_str()).with_css(STEP))
                .with_child(Dom::create_span_with_text(azul::file::DiskSpace::format_bytes(a.size)).with_css(META))
                .with_child(
                    Button::create(l10n::label("aztasks-open"))
                        .with_on_click(detail_ref(app, &t.id, n), on_attachment_open as ButtonOnClickCallbackType)
                        .dom(),
                )
                .with_child(
                    Button::create("")
                        .with_icon("close")
                        .with_on_click(detail_ref(app, &t.id, n), on_attachment_remove as ButtonOnClickCallbackType)
                        .dom()
                        .with_accessibility_name(t_args("aztasks-remove-file", &[("name", Arg::from(a.name.as_str()))])),
                ),
        );
    }
    out.with_child(
        Dom::create_div()
            .with_css(FIELD)
            .with_child(
                Button::create(l10n::label("aztasks-attach-file"))
                    .with_icon("attach_file")
                    .with_on_click(detail_ref(app, &t.id, 0), on_attach as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::ATTACH),
            )
            .with_child(Dom::create_span_with_text(l10n::label("aztasks-drop-files-window")).with_css(META)),
    )
}

/// Created / completed.
fn footer(t: &Task, today: NaiveDate) -> Dom {
    let stamp = |at: NaiveDateTime| {
        format!("{} {}", model::day_label(at.date(), today), model::format_time(at.time()))
    };
    let mut text = t_args("aztasks-created-on", &[("when", Arg::from(stamp(t.created)))]);
    if let Some(done) = t.completed {
        text.push_str(" \u{b7} ");
        text.push_str(&t_args("aztasks-completed-on", &[("day", Arg::from(stamp(done)))]));
    }
    Dom::create_span_with_text(text).with_css(META)
}

// ==== Callbacks: title, notes, priority, flag, completion ====

const KEEP: OnTextInputReturn = OnTextInputReturn {
    update: Update::DoNothing,
    valid: TextInputValid::Yes,
};

/// The typed text is the app's: take it as seen (a field the app empties or reverts then
/// rebuilds with what the app says).
fn ack_typing(info: &mut CallbackInfo) {
    let revision = info.get_document_text_revision();
    info.mark_text_revision_synced(revision);
}

fn key_of(info: &CallbackInfo) -> Option<VirtualKeyCode> {
    info.get_current_keyboard_state().current_virtual_keycode.into_option()
}

fn is_enter(key: Option<VirtualKeyCode>) -> bool {
    matches!(key, Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter))
}

extern "C" fn on_done(mut data: RefAny, mut info: CallbackInfo, _state: CheckBoxState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        s.toggle_done(i, state::now());
    })
}

extern "C" fn on_title_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Tasks>() {
        // The drafts follow the selection before they take the typing.
        s.sync_drafts();
        s.drafts.writing = true;
        s.drafts.title = state.get_text().as_str().to_string();
    }
    KEEP
}

/// Enter keeps the title; Escape puts the task's title back.
extern "C" fn on_title_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let key = key_of(&info);
    if is_enter(key) {
        let update = crate::with_tasks(&mut data, &mut info, |_info, _app, s| s.commit_drafts());
        return OnTextInputReturn {
            update,
            valid: TextInputValid::Yes,
        };
    }
    // (the system's BACK arrives as one, and does not drop what was typed)
    if key == Some(VirtualKeyCode::Escape) && !info.is_system_back() {
        let update = crate::with_tasks(&mut data, &mut info, |info, _app, s| {
            if let Some(i) = s.index_of(&s.drafts.task.clone()) {
                s.drafts.title = s.tasks[i].title.clone();
                s.drafts.title_from = s.tasks[i].title.clone();
            }
            ack_typing(info);
        });
        return OnTextInputReturn {
            update,
            valid: TextInputValid::Yes,
        };
    }
    KEEP
}

extern "C" fn on_title_blur(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, _app, s| {
        s.commit_drafts();
        leave_field(info, s);
    })
}

/// The keyboard left the title or the notes: what another device changed meanwhile shows now.
fn leave_field(info: &mut CallbackInfo, s: &mut Tasks) {
    s.drafts.writing = false;
    if s.refresh_drafts() {
        ack_typing(info);
    }
}

extern "C" fn on_notes_text(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Tasks>() {
        s.sync_drafts();
        s.drafts.writing = true;
        s.drafts.notes = state.get_text().to_string();
    }
    KEEP
}

extern "C" fn on_notes_blur(mut data: RefAny, mut info: CallbackInfo, state: TextAreaState) -> Update {
    let text = state.get_text().to_string();
    crate::with_tasks(&mut data, &mut info, |info, _app, s| {
        s.sync_drafts();
        // Nothing was typed: the field may still show what the task said before another device wrote it.
        if s.drafts.writing {
            s.drafts.notes = text;
        }
        s.commit_drafts();
        leave_field(info, s);
    })
}

extern "C" fn on_priority(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        s.tasks[i].priority = Priority::from_index(state.selected_index);
    })
}

extern "C" fn on_flag(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        s.tasks[i].flagged = state.checked;
    })
}

// ==== Callbacks: steps ====

extern "C" fn on_step_done(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, n| {
        if let Some(step) = s.tasks[i].subtasks.get_mut(n) {
            step.done = state.checked;
        }
    })
}

extern "C" fn on_step_remove(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, n| {
        if n < s.tasks[i].subtasks.len() {
            s.tasks[i].subtasks.remove(n);
        }
    })
}

extern "C" fn on_step_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Tasks>() {
        s.sync_drafts();
        s.drafts.step = state.get_text().as_str().to_string();
    }
    KEEP
}

/// The typed step is added to the selected task, and the line is empty again.
fn add_typed_step(info: &mut CallbackInfo, s: &mut Tasks) {
    s.commit_drafts();
    ack_typing(info);
}

/// Leaving the line adds what was typed, as Enter does: it is not lost when the popover closes.
extern "C" fn on_step_blur(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> Update {
    crate::with_tasks(&mut data, &mut info, |info, _app, s| {
        if !s.drafts.step.is_empty() {
            add_typed_step(info, s);
        }
    })
}

/// Enter adds the step to the selected task.
extern "C" fn on_step_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if !is_enter(key_of(&info)) {
        return KEEP;
    }
    let title = state.get_text().as_str().to_string();
    let update = crate::with_tasks(&mut data, &mut info, |info, _app, s| {
        s.sync_drafts();
        s.drafts.step = title;
        add_typed_step(info, s);
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

// ==== Callbacks: due date and time ====

/// 0 Today, 1 Tomorrow, 2 Next week, 3 Clear.
extern "C" fn on_due_quick(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, n| {
        let today = state::now().date();
        let week_start = s.settings.week_start;
        let t = &mut s.tasks[i];
        t.due = match n {
            0 => Some(today),
            1 => Some(today + Duration::days(1)),
            2 => Some(schedule::next_week(today, week_start)),
            _ => None,
        };
        if t.due.is_none() {
            t.due_time = None;
        }
        t.reminded = None;
        state::reanchor(t);
    })
}

extern "C" fn on_due_date(mut data: RefAny, mut info: CallbackInfo, state: DatePickerState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        let Some(date) = NaiveDate::from_ymd_opt(i32::try_from(state.year).unwrap_or(1970), state.month, state.day) else {
            return;
        };
        let t = &mut s.tasks[i];
        t.due = Some(date);
        t.reminded = None;
        state::reanchor(t);
    })
}

/// The hour of a time picker's state, on the 24-hour clock.
fn picked_time(state: &TimePickerState) -> Option<NaiveTime> {
    let hour = if state.is_24h {
        state.hour
    } else {
        state.hour % 12 + if state.is_pm { 12 } else { 0 }
    };
    NaiveTime::from_hms_opt(hour, state.minute, 0)
}

extern "C" fn on_due_time(mut data: RefAny, mut info: CallbackInfo, state: TimePickerState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        if let Some(time) = picked_time(&state) {
            s.tasks[i].due_time = Some(time);
            s.tasks[i].reminded = None;
        }
    })
}

/// 0 "Add time" (the reminder time setting), 1 "No time".
extern "C" fn on_add_time(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, n| {
        let time = s.settings.reminder_time;
        s.tasks[i].due_time = if n == 0 { Some(time) } else { None };
        s.tasks[i].reminded = None;
    })
}

// ==== Callbacks: repeat ====

extern "C" fn on_repeat(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        let today = state::now().date();
        if index == schedule::REPEATS.len() - 1 {
            s.drafts.custom_repeat = true;
            let due = s.tasks[i].due.unwrap_or(today);
            let t = &mut s.tasks[i];
            if t.repeat.is_none() {
                t.repeat = Some(Repeat::weekly().on_weekdays(&[due.weekday()]));
                t.due.get_or_insert(due);
            }
            return;
        }
        s.drafts.custom_repeat = false;
        let t = &mut s.tasks[i];
        let due = t.due.unwrap_or(today);
        t.repeat = schedule::preset_repeat(index, due);
        if let Some(rule) = &t.repeat {
            if t.due.is_none() {
                t.due = Some(rule.first_on_or_after(today));
            }
        }
    })
}

/// The custom repeat's editor changed the rule: the task takes it ("Never" takes the repeat
/// away). Typing the "every N" number does not rebuild the pane (the field keeps its caret).
extern "C" fn on_repeat_rule(mut data: RefAny, mut info: CallbackInfo, rule: DateRepeatRule) -> Update {
    let mut rebuild = true;
    let update = with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        let today = state::now().date();
        let t = &mut s.tasks[i];
        let due = *t.due.get_or_insert(today);
        let next = repeat_form::repeat_of(&rule, t.repeat.as_ref(), due);
        rebuild = !repeat_form::only_the_number_changed(t.repeat.as_ref(), next.as_ref());
        t.repeat = next;
        s.drafts.custom_repeat = true;
    });
    if rebuild {
        update
    } else {
        Update::DoNothing
    }
}

// ==== Callbacks: reminder ====

extern "C" fn on_reminder(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        let preset = Preset::ALL.get(index).copied().unwrap_or(Preset::None);
        let reminder_time = s.settings.reminder_time;
        let now = state::now();
        let t = &s.tasks[i];
        // Where a moment starts when the task has none: its due day at its time (or the
        // reminder time), else an hour from now.
        let fallback = t
            .due
            .map(|d| d.and_time(t.due_time.unwrap_or(reminder_time)))
            .unwrap_or(now + Duration::hours(1));
        let reminder = reminders::reminder_for(preset, t, reminder_time, fallback);
        let t = &mut s.tasks[i];
        t.reminder = reminder;
        t.reminded = None;
    })
}

extern "C" fn on_reminder_date(mut data: RefAny, mut info: CallbackInfo, state: DatePickerState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        let Some(date) = NaiveDate::from_ymd_opt(i32::try_from(state.year).unwrap_or(1970), state.month, state.day) else {
            return;
        };
        if let Some(Reminder::At(at)) = s.tasks[i].reminder {
            s.tasks[i].reminder = Some(Reminder::At(date.and_time(at.time())));
            s.tasks[i].reminded = None;
        }
    })
}

extern "C" fn on_reminder_time(mut data: RefAny, mut info: CallbackInfo, state: TimePickerState) -> Update {
    with_task(&mut data, &mut info, |_info, _app, s, i, _| {
        let Some(time) = picked_time(&state) else {
            return;
        };
        if let Some(Reminder::At(at)) = s.tasks[i].reminder {
            s.tasks[i].reminder = Some(Reminder::At(at.date().and_time(time)));
            s.tasks[i].reminded = None;
        }
    })
}

// ==== Callbacks: list, tags ====

extern "C" fn on_list_change(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_task(&mut data, &mut info, |info, app, s, i, _| {
        let order = views::lists_in_nav_order(&s.lists);
        let Some(&li) = order.get(index) else {
            return;
        };
        let list = s.lists[li].id.clone();
        let id = s.tasks[i].id.clone();
        let moves = s.move_tasks(&[id], &list);
        crate::jobs::move_files(info, app, s, moves);
    })
}

/// The tag field: an added or removed tag is written into the task at once (the event's
/// tokens are the task's next tags, `Task::set_tags`); the typed text and the highlighted
/// suggestion are kept in the drafts for the rebuild (the field's state is the app's).
extern "C" fn on_tags_event(mut data: RefAny, mut info: CallbackInfo, event: TokenInputEvent) -> Update {
    let text = event.state.text.as_str().to_string();
    let active = event.state.active.into_option();
    match event.kind {
        TokenInputEventKind::Add | TokenInputEventKind::Remove => {
            let tokens: Vec<String> = event
                .state
                .tokens
                .as_slice()
                .iter()
                .map(|token| token.as_str().to_string())
                .collect();
            with_task(&mut data, &mut info, move |_info, _app, s, i, _| {
                s.sync_drafts();
                s.drafts.tag = text;
                s.drafts.tag_active = active;
                s.tasks[i].set_tags(tokens.iter().map(String::as_str));
            })
        }
        TokenInputEventKind::Text | TokenInputEventKind::Navigate | TokenInputEventKind::Refuse => {
            let Some(mut app) = data.downcast_ref::<DetailRef>().map(|r| r.app.clone()) else {
                return Update::DoNothing;
            };
            let Some(mut s) = app.downcast_mut::<Tasks>() else {
                return Update::DoNothing;
            };
            s.sync_drafts();
            s.drafts.tag = text;
            s.drafts.tag_active = active;
            Update::RefreshDom
        }
        TokenInputEventKind::Open => Update::DoNothing,
    }
}

// ==== Callbacks: attachments, delete ====

/// Copies the file at `path` next to task `task` (on a thread).
fn attach(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, task: &str, path: PathBuf) {
    let Some(i) = s.index_of(task) else {
        return;
    };
    // A file is copied whole next to its task: one over the limit (or no file at all) is refused with
    // the kit's words, never read.
    if let Err(refusal) = arrive::check(&path, crate::jobs::MAX_ATTACHMENT_BYTES) {
        s.files.last_error = l10n::t_phrase(&refusal.phrase(&arrive::file_label(&path)));
        return;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(key) = model::attachment_key(&s.tasks[i].list, task, &name) else {
        s.files.last_error = t_args("aztasks-attach-bad-name", &[("name", Arg::from(name.as_str()))]);
        return;
    };
    let name = azul_storage::key::last_segment(&key).to_string();
    crate::jobs::spawn(
        info,
        app,
        s,
        crate::jobs::Job::Attach {
            task: task.to_string(),
            name,
            key,
            source: path,
        },
    );
}

extern "C" fn on_attach(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_file(
        l10n::label("aztasks-attach-dialog"),
        OptionString::None,
        OptionFileTypeList::None,
        data,
        on_attach_picked,
    );
    Update::DoNothing
}

extern "C" fn on_attach_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let source = PathBuf::from(path.as_string().as_str());
    with_task(&mut data, &mut info, |info, app, s, i, _| {
        let id = s.tasks[i].id.clone();
        attach(info, app, s, &id, source);
    })
}

/// Files dropped on the window are attached to the selected task.
pub(crate) extern "C" fn on_file_dropped(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let files: Vec<PathBuf> = info
        .get_dropped_files()
        .as_slice()
        .iter()
        .map(|f| PathBuf::from(f.as_str()))
        .collect();
    crate::with_tasks(&mut data, &mut info, |info, app, s| {
        let Some(i) = s.selected_one() else {
            s.notice = l10n::t("aztasks-attach-select-first");
            return;
        };
        let id = s.tasks[i].id.clone();
        for path in files {
            attach(info, app, s, &id, path);
        }
    })
}

extern "C" fn on_attachment_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_task(&mut data, &mut info, |info, app, s, i, n| {
        let t = &s.tasks[i];
        let Some(a) = t.attachments.get(n) else {
            return;
        };
        let Some(key) = model::attachment_key(&t.list, &t.id, &a.name) else {
            return;
        };
        // the copy waits in a folder of this user alone, not in the temporary folder that every user reads
        let dir = match azul_storage::scratch::Scratch::new("tasks-open").checked_dir() {
            Ok(dir) => dir.join(&t.id),
            Err(e) => {
                s.files.last_error = t_args("aztasks-open-failed", &[("why", Arg::from(e.to_string()))]);
                return;
            }
        };
        crate::jobs::spawn(info, app, s, crate::jobs::Job::Open { key, dir });
    })
}

/// The file is off the task at once and deleted when its "Undo" is gone.
extern "C" fn on_attachment_remove(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_task(&mut data, &mut info, |info, app, s, i, n| {
        let gone = s.remove_file(i, n);
        crate::jobs::delete_files(info, app, s, gone);
    })
}

extern "C" fn on_delete(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, task)) = data
        .downcast_ref::<DetailRef>()
        .map(|r| (r.app.clone(), r.task.clone()))
    else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, &mut info, |info, app, s| {
        let gone = s.delete_tasks(&[task]);
        crate::jobs::delete_files(info, app, s, gone);
    })
}

