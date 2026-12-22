//! What another device's change won over (`Task::kept`): a line per value under the task's facts and
//! in a list's settings, with "Use" (the value goes back into its field, the one shown takes its place
//! here) and a button that drops it.

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*};
use azul_appkit::l10n::{label, t, t_args, t_said, Arg};
use azul_pim::task_merge;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

use crate::{
    ids, jobs,
    model::{self, Kept, Priority, Reminder, Task},
    reminders,
    state::Tasks,
    views,
};

const BOX: &str = "display: flex; flex-direction: column; gap: 4px; padding: 0px 12px 8px 12px; min-width: 0px;";
const ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 6px; min-width: 0px;";
const TITLE: &str = "font-size: 0.75rem; font-weight: bold;";
const FIELD: &str = "font-size: 0.75rem; color: system:secondary-text;";
const VALUE: &str = "font-size: 0.8125rem; flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;";
/// The most characters of a value the line shows; "Use" brings all of it.
const SHOWN: usize = 200;

/// The field's name: a key of the resources. `None` for a field of a newer AzTasks.
#[must_use]
pub fn field_name(field: &str) -> Option<&'static str> {
    Some(match field {
        task_merge::TITLE => "aztasks-title",
        task_merge::NOTES => "aztasks-notes",
        task_merge::DUE => "aztasks-due",
        task_merge::REPEAT => "aztasks-repeat",
        task_merge::REMINDER => "aztasks-reminder",
        task_merge::PRIORITY => "kit-task-sort-priority",
        task_merge::LIST => "aztasks-layout-list",
        task_merge::NAME => "aztasks-name",
        task_merge::GROUP => "aztasks-group",
        _ => return None,
    })
}

/// The value as the window says it. `None` when it does not read.
#[must_use]
pub fn value_text(s: &Tasks, kept: &Kept, today: NaiveDate) -> Option<String> {
    let mut shown = Task::new(String::new(), String::new(), String::new(), NaiveDateTime::default());
    let text = match kept.field.as_str() {
        task_merge::NAME | task_merge::GROUP => kept.value.clone(),
        field if !task_merge::set_value(&mut shown, field, &kept.value) => return None,
        task_merge::DUE => views::due_label(&shown, today)?,
        task_merge::REPEAT => t_said(&shown.repeat.as_ref()?.description()),
        task_merge::REMINDER => match shown.reminder? {
            Reminder::At(_) => reminders::describe(&shown, NaiveTime::MIN, today)?,
            before => t(reminders::preset_of(Some(before)).label()),
        },
        task_merge::PRIORITY => t(Priority::from_name(&kept.value)?.message_id()),
        task_merge::LIST => {
            let name = s.list_name(&kept.value);
            if name.is_empty() {
                return None;
            }
            name
        }
        _ => kept.value.clone(),
    };
    let mut short: String = text.chars().take(SHOWN).collect();
    if short.len() < text.len() {
        short.push('\u{2026}');
    }
    Some(short)
}

/// Whose value a button is about.
#[derive(Clone)]
enum Owner {
    Task(String),
    List(String),
}

struct KeptRef {
    app: RefAny,
    owner: Owner,
    n: usize,
}

/// The kept values of task `task`; `None` when there are none.
pub fn of_task(s: &Tasks, app: &RefAny, task: &Task, today: NaiveDate) -> Option<Dom> {
    lines(s, app, &task.kept, &Owner::Task(task.id.clone()), today)
}

/// The kept names of list `list`.
pub fn of_list(s: &Tasks, app: &RefAny, list: &model::TaskList, today: NaiveDate) -> Option<Dom> {
    lines(s, app, &list.kept, &Owner::List(list.id.clone()), today)
}

fn lines(s: &Tasks, app: &RefAny, kept: &[Kept], owner: &Owner, today: NaiveDate) -> Option<Dom> {
    let mut out = Dom::create_div()
        .with_id(ids::KEPT)
        .with_css(BOX)
        .with_child(Dom::create_span_with_text(label("aztasks-kept-title")).with_css(TITLE));
    let mut any = false;
    for (n, k) in kept.iter().enumerate() {
        let (Some(field), Some(value)) = (field_name(&k.field), value_text(s, k, today)) else {
            continue;
        };
        any = true;
        let target = || {
            RefAny::new(KeptRef {
                app: app.clone(),
                owner: owner.clone(),
                n,
            })
        };
        out.add_child(
            Dom::create_div()
                .with_css(ROW)
                .with_child(Dom::create_span_with_text(label(field)).with_css(FIELD))
                .with_child(Dom::create_span_with_text(value.as_str()).with_css(VALUE))
                .with_child(
                    Button::create(label("aztasks-kept-use"))
                        .with_on_click(target(), on_use as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::kept_use(n)),
                )
                .with_child(
                    Button::create("")
                        .with_icon("close")
                        .with_on_click(target(), on_drop as ButtonOnClickCallbackType)
                        .dom()
                        .with_accessibility_name(t_args("aztasks-kept-drop", &[("value", Arg::from(value.as_str()))])),
                ),
        );
    }
    any.then_some(out)
}

fn with_kept(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut CallbackInfo, &RefAny, &mut Tasks, Owner, usize),
) -> Update {
    let Some((mut app, owner, n)) = data
        .downcast_ref::<KeptRef>()
        .map(|r| (r.app.clone(), r.owner.clone(), r.n))
    else {
        return Update::DoNothing;
    };
    crate::with_tasks(&mut app, info, |info, app, s| f(info, app, s, owner, n))
}

extern "C" fn on_use(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_kept(&mut data, &mut info, |info, app, s, owner, n| {
        match owner {
            Owner::Task(id) => {
                let moves = s.take_kept(&id, n);
                jobs::move_files(info, app, s, moves);
            }
            Owner::List(id) => s.take_list_kept(&id, n),
        }
        // The title, the notes and the list's name are fields: they show the value now.
        jobs::show_drafts(info);
    })
}

extern "C" fn on_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_kept(&mut data, &mut info, |_info, _app, s, owner, n| match owner {
        Owner::Task(id) => s.drop_kept(&id, n),
        Owner::List(id) => s.drop_list_kept(&id, n),
    })
}
