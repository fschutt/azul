//! Two versions of a task, a list or the settings as one ([`crate::merge`], field by field), and the
//! [`MergeFn`](crate::shared_files::MergeFn) of the task store.
//!
//! A task's field that both sides changed shows the newer change; the other value stays in the task's
//! [`Kept`] until the user takes it ([`take_kept`]) or drops it. "Newer" is the task's own stamp
//! ([`Task::touch`]); a task without one is as it was made, and older than any change. A stamp that is still
//! to come ([`crate::ahead`]) gives way to one that is not. Two devices whose clocks are more than five
//! minutes apart may each show their own value until one has read the file of the other; the other value is
//! still there. Lists have no stamp: the version being saved shows.
//! Tags, steps and files are merged one by one: what either side added is in.

use std::cmp::Ordering;

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};

use crate::{
    ahead::{dated_at, Dated},
    merge::{field, list, set},
    shared_files::Merged,
    task::{
        self, format_date, format_stamp, format_time, list_from_json, list_to_json, parse_key,
        settings_from_json, settings_to_json, task_from_calendar_json, task_from_json, task_to_json,
        FileError, Kept, KeyKind, Priority, Reminder, RepeatFile, Settings, Subtask, Task, TaskList,
    },
};

/// The most values a record keeps of lost conflicts; the oldest go first.
pub const MAX_KEPT: usize = 32;

/// The fields a [`Kept`] names.
pub const TITLE: &str = "title";
pub const NOTES: &str = "notes";
pub const DUE: &str = "due";
pub const REPEAT: &str = "repeat";
pub const REMINDER: &str = "reminder";
pub const PRIORITY: &str = "priority";
pub const LIST: &str = "list";
pub const NAME: &str = "name";
pub const GROUP: &str = "group";

// ==== A field as text ====

fn due_text(due: Option<NaiveDate>, time: Option<NaiveTime>) -> String {
    match (due, time) {
        (Some(due), Some(time)) => format!("{} {}", format_date(due), format_time(time)),
        (Some(due), None) => format_date(due),
        (None, _) => String::new(),
    }
}

/// The value of the field `name` of `t` as a [`Kept`] holds it; "" is an empty field. `None` for a
/// field this version does not know.
#[must_use]
pub fn value_of(t: &Task, name: &str) -> Option<String> {
    Some(match name {
        TITLE => t.title.clone(),
        NOTES => t.notes.clone(),
        DUE => due_text(t.due, t.due_time),
        REPEAT => t
            .repeat
            .as_ref()
            .map(|r| serde_json::to_string(&task::repeat_file(r)).unwrap_or_default())
            .unwrap_or_default(),
        REMINDER => match t.reminder {
            None => String::new(),
            Some(Reminder::At(at)) => format!("at {}", format_stamp(at)),
            Some(Reminder::Before(minutes)) => format!("before {minutes}"),
        },
        PRIORITY => t.priority.name().to_string(),
        LIST => t.list.clone(),
        _ => return None,
    })
}

/// Sets the field `name` of `t` to a value [`value_of`] wrote; `false` (nothing changed) for one that
/// does not read.
pub fn set_value(t: &mut Task, name: &str, value: &str) -> bool {
    match name {
        TITLE if !value.trim().is_empty() => t.title = value.to_string(),
        NOTES => t.notes = value.to_string(),
        DUE if value.is_empty() => (t.due, t.due_time) = (None, None),
        DUE => {
            let (day, time) = value.split_once(' ').map_or((value, None), |(d, t)| (d, Some(t)));
            let Ok(day) = task::parse_date(DUE, day) else {
                return false;
            };
            let Ok(time) = time.map(|x| task::parse_time(DUE, x)).transpose() else {
                return false;
            };
            (t.due, t.due_time, t.reminded) = (Some(day), time, None);
        }
        REPEAT if value.is_empty() => t.repeat = None,
        REPEAT => {
            let Some(rule) = serde_json::from_str::<RepeatFile>(value)
                .ok()
                .and_then(|f| task::repeat_of(&f).ok())
            else {
                return false;
            };
            t.repeat = Some(rule);
        }
        REMINDER => {
            let reminder = match value.split_once(' ') {
                None if value.is_empty() => None,
                Some(("at", at)) => match task::parse_stamp(REMINDER, at) {
                    Ok(at) => Some(Reminder::At(at)),
                    Err(_) => return false,
                },
                Some(("before", minutes)) => match minutes.parse() {
                    Ok(minutes) => Some(Reminder::Before(minutes)),
                    Err(_) => return false,
                },
                _ => return false,
            };
            (t.reminder, t.reminded) = (reminder, None);
        }
        PRIORITY => match Priority::from_name(value) {
            Some(priority) => t.priority = priority,
            None => return false,
        },
        LIST if task::is_id(value) => t.list = value.to_string(),
        _ => return false,
    }
    true
}

/// Keeps `value`, which the field `field` had on another device, for the user of `t`.
pub fn keep_value(t: &mut Task, field: &str, value: String) {
    keep(&mut t.kept, field, value);
    cap(&mut t.kept);
}

/// [`keep_value`] of a list.
pub fn keep_list_value(l: &mut TaskList, field: &str, value: String) {
    keep(&mut l.kept, field, value);
    cap(&mut l.kept);
}

/// [`take_kept`] of a list.
pub fn take_list_kept(l: &mut TaskList, n: usize) -> bool {
    let Some(kept) = l.kept.get_mut(n) else {
        return false;
    };
    match kept.field.as_str() {
        NAME => std::mem::swap(&mut l.name, &mut kept.value),
        GROUP => std::mem::swap(&mut l.group, &mut kept.value),
        _ => return false,
    }
    true
}

/// The kept value `n` of `t` goes back into its field, and the value that was there is kept in its
/// place (taken again, the two swap back). `false` when it does not read.
pub fn take_kept(t: &mut Task, n: usize) -> bool {
    let Some(kept) = t.kept.get(n).cloned() else {
        return false;
    };
    let Some(shown) = value_of(t, &kept.field) else {
        return false;
    };
    if !set_value(t, &kept.field, &kept.value) {
        return false;
    }
    t.kept[n].value = shown;
    true
}

/// Adds the value a conflict took, once; an empty one says nothing, and one that was cut in the middle of
/// typing gives way to the longer one. Whether it is new.
fn keep(kept: &mut Vec<Kept>, field: &str, value: String) -> bool {
    if value.is_empty() || kept.iter().any(|k| k.field == field && k.value.starts_with(&value)) {
        return false;
    }
    let entry = Kept { field: field.to_string(), value };
    match kept.iter_mut().find(|k| k.field == field && entry.value.starts_with(&k.value)) {
        Some(shorter) => *shorter = entry,
        None => kept.push(entry),
    }
    true
}

/// Past [`MAX_KEPT`] the oldest value goes of the field that has the most: many versions of the notes do
/// not push out a title.
fn cap(kept: &mut Vec<Kept>) {
    while kept.len() > MAX_KEPT {
        let count = |field: &str| kept.iter().filter(|k| k.field == field).count();
        let most = kept.iter().map(|k| count(&k.field)).max().unwrap_or_default();
        let Some(at) = kept.iter().position(|k| count(&k.field) == most) else {
            return;
        };
        kept.remove(at);
    }
}

// ==== A task ====

/// Which version shows where both changed a field: the newer stamp, and for equal ones the text, so
/// that every device answers the same. A stamp that is still to come at `now` is the older one, unless
/// both are: then this clock may be the wrong one.
fn newer(x: &Task, y: &Task, now: DateTime<Utc>) -> bool {
    let says = |t: &Task| t.changed.map_or(Dated::Honest, |at| dated_at(at, now));
    match (says(x), says(y)) {
        (Dated::Honest, Dated::StillToCome) => return true,
        (Dated::StillToCome, Dated::Honest) => return false,
        (Dated::Honest, Dated::Honest) | (Dated::StillToCome, Dated::StillToCome) => {}
    }
    // No stamp comes before every stamp.
    match x.changed.cmp(&y.changed) {
        Ordering::Equal => task_to_json(x) >= task_to_json(y),
        order => order == Ordering::Greater,
    }
}

/// A moment only one side may have: the side that changed it; both: `both`.
fn moment(
    base: Option<Option<NaiveDateTime>>,
    a: Option<NaiveDateTime>,
    b: Option<NaiveDateTime>,
    both: fn(NaiveDateTime, NaiveDateTime) -> NaiveDateTime,
) -> Option<NaiveDateTime> {
    match field(base.as_ref(), &a, &b, &None) {
        (_, Some(_)) => match (a, b) {
            (Some(x), Some(y)) => Some(both(x, y)),
            (x, y) => x.or(y),
        },
        (value, None) => value,
    }
}

/// The steps: by id, each step's words and box on their own. Words both changed: both are steps.
fn steps(base: Option<&[Subtask]>, a: &[Subtask], b: &[Subtask]) -> Vec<Subtask> {
    let mut lost = Vec::new();
    let mut out = list(
        base,
        a,
        b,
        |s| s.id.clone(),
        |was, x, y| {
            let (title, other) = field(was.map(|w| &w.title), &x.title, &y.title, &String::new());
            let (done, _) = field(was.map(|w| &w.done), &x.done, &y.done, &false);
            if let Some(title) = other {
                // The step a side added under the same number, or its words for an old one.
                lost.push((x.id.clone(), title, was.is_none() && y.done));
            }
            Subtask { id: x.id.clone(), title, done }
        },
    );
    for (id, title, done) in lost {
        // A device with another clock made the same step of these words already.
        if out.iter().any(|s| s.title == title) {
            continue;
        }
        let mut own = format!("{id}-2");
        while out.iter().any(|s| s.id == own) {
            own.push('2');
        }
        let at = out.iter().position(|s| s.id == id).map_or(out.len(), |i| i + 1);
        out.insert(at, Subtask { id: own, title, done });
    }
    out
}

/// The versions `mine` and `theirs` of one task as one, and how many values were kept for the user
/// because both sides changed their field. `typing`:
/// the user writes in `mine` right now, so its words show whatever the stamps say. `now` is this
/// device's clock.
#[must_use]
pub fn merge_tasks(base: Option<&Task>, mine: &Task, theirs: &Task, typing: bool, now: DateTime<Utc>) -> (Task, usize) {
    let (a, b) = if typing || newer(mine, theirs, now) {
        (mine, theirs)
    } else {
        (theirs, mine)
    };
    let mut t = a.clone();
    let mut kept = set(base.map(|x| x.kept.as_slice()), &a.kept, &b.kept);
    let mut conflicts = 0;
    let mut lost = |name: &str| {
        conflicts += usize::from(keep(&mut kept, name, value_of(b, name).unwrap_or_default()));
    };

    macro_rules! merged {
        ($field:ident, $empty:expr, $name:expr) => {
            let (value, other) = field(base.map(|x| &x.$field), &a.$field, &b.$field, &$empty);
            t.$field = value;
            if other.is_some() {
                lost($name);
            }
        };
    }
    merged!(title, String::new(), TITLE);
    merged!(notes, String::new(), NOTES);
    merged!(repeat, None, REPEAT);
    merged!(reminder, None, REMINDER);
    merged!(priority, Priority::None, PRIORITY);
    let (value, other) = field(base.map(|x| &x.list), &a.list, &b.list, &String::new());
    t.list = value;
    if other.is_some() {
        lost(LIST);
    }

    let (due, other_due) = field(base.map(|x| &x.due), &a.due, &b.due, &None);
    let (time, other_time) = field(base.map(|x| &x.due_time), &a.due_time, &b.due_time, &None);
    (t.due, t.due_time) = (due, time);
    if due.is_none() && time.is_some() {
        // One side took the day away, the other set a time on it: the time needs its day.
        let side = if a.due.is_some() { a } else { b };
        (t.due, t.due_time) = (side.due, side.due_time);
    } else if other_due.is_some() || other_time.is_some() {
        lost(DUE);
    }

    // A repeating task that was completed handed its rule to the next occurrence.
    t.completed = moment(base.map(|x| x.completed), a.completed, b.completed, NaiveDateTime::min);
    if t.completed.is_some() {
        let handed_on = |x: &Task| x.completed.is_some() && x.repeat.is_none();
        if handed_on(a) || handed_on(b) {
            if t.repeat.is_some() && base.is_some_and(|x| x.repeat != t.repeat) {
                let rule = value_of(&t, REPEAT).unwrap_or_default();
                conflicts += usize::from(keep(&mut kept, REPEAT, rule));
            }
            t.repeat = None;
        }
    }
    t.started = moment(base.map(|x| x.started), a.started, b.started, NaiveDateTime::min);
    t.reminded = moment(base.map(|x| x.reminded), a.reminded, b.reminded, NaiveDateTime::max);
    t.flagged = field(base.map(|x| &x.flagged), &a.flagged, &b.flagged, &false).0;
    t.order = field(base.map(|x| &x.order), &a.order, &b.order, &0).0;
    t.created = a.created.min(b.created);
    t.changed = match base {
        // Only one side changed the task: its stamp, also when it is the earlier one ([`Task::touch`] took one
        // back that was still to come).
        Some(base) if base.changed == a.changed => b.changed,
        Some(base) if base.changed == b.changed => a.changed,
        // Also one that is still to come: two devices that each put their own clock here would never agree on
        // the file. The next change dates the task anew.
        _ => a.changed.max(b.changed),
    };

    let tags = list(
        base.map(|x| x.tags.as_slice()),
        &a.tags,
        &b.tags,
        |tag| tag.to_lowercase(),
        |_, x, _| x.clone(),
    );
    t.set_tags(tags.iter().map(String::as_str));
    t.subtasks = steps(base.map(|x| x.subtasks.as_slice()), &a.subtasks, &b.subtasks);
    t.attachments = list(
        base.map(|x| x.attachments.as_slice()),
        &a.attachments,
        &b.attachments,
        |file| file.name.clone(),
        |was, x, y| if was == Some(x) { y.clone() } else { x.clone() },
    );

    kept.retain(|k| value_of(&t, &k.field).as_ref() != Some(&k.value));
    cap(&mut kept);
    t.kept = kept;
    (t, conflicts)
}

// ==== A list, the settings ====

/// The versions of a list as one; `a`'s name shows where both changed it.
#[must_use]
pub fn merge_lists(base: Option<&TaskList>, a: &TaskList, b: &TaskList) -> TaskList {
    let mut l = a.clone();
    let mut kept = set(base.map(|x| x.kept.as_slice()), &a.kept, &b.kept);
    let (name, other) = field(base.map(|x| &x.name), &a.name, &b.name, &String::new());
    if let Some(name) = other {
        keep(&mut kept, NAME, name);
    }
    let (group, other) = field(base.map(|x| &x.group), &a.group, &b.group, &String::new());
    if let Some(group) = other {
        keep(&mut kept, GROUP, group);
    }
    (l.name, l.group) = (name, group);
    l.color = field(base.map(|x| &x.color), &a.color, &b.color, &task::ListColor::default()).0;
    l.order = field(base.map(|x| &x.order), &a.order, &b.order, &0).0;
    kept.retain(|k| match k.field.as_str() {
        NAME => k.value != l.name,
        GROUP => k.value != l.group,
        _ => true,
    });
    cap(&mut kept);
    l.kept = kept;
    l
}

/// The versions of the settings as one: a setting both changed is `a`'s. Without a base the defaults
/// are it: what differs from them was set by somebody.
#[must_use]
pub fn merge_settings(base: Option<&Settings>, a: &Settings, b: &Settings) -> Settings {
    let defaults = Settings::default();
    let base = base.unwrap_or(&defaults);
    Settings {
        default_list: field(Some(&base.default_list), &a.default_list, &b.default_list, &String::new()).0,
        week_start: field(Some(&base.week_start), &a.week_start, &b.week_start, &defaults.week_start).0,
        reminder_time: field(Some(&base.reminder_time), &a.reminder_time, &b.reminder_time, &defaults.reminder_time).0,
        sounds: field(Some(&base.sounds), &a.sounds, &b.sounds, &true).0,
        notifications: field(Some(&base.notifications), &a.notifications, &b.notifications, &true).0,
        show_completed: field(Some(&base.show_completed), &a.show_completed, &b.show_completed, &true).0,
        sort: field(Some(&base.sort), &a.sort, &b.sort, &defaults.sort).0,
    }
}

// ==== The files ====

/// The task of a file in the folder of `list`, in either format; `made` is when a task of the old
/// To-Do bar was made (its file does not say).
pub fn read_task(bytes: &[u8], list: &str, made: NaiveDateTime) -> Result<Task, FileError> {
    let text = std::str::from_utf8(bytes).map_err(|e| FileError::NotJson(e.to_string()))?;
    let mut t = match task_from_json(text) {
        Err(FileError::WrongFormat) => task_from_calendar_json(text, list, made)?,
        read => read?,
    };
    // The folder says which list a task is in.
    t.list = list.to_string();
    Ok(t)
}

/// What a file that does not read is to a save.
fn unreadable(e: &FileError) -> Merged {
    match e {
        FileError::NewerVersion(_) => Merged::Refused(e.to_string()),
        _ => Merged::Unreadable,
    }
}

/// The merge of every file of the task store ([`crate::shared_files::save`]), by the clock of this device.
#[must_use]
pub fn merge_file(key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    merge_file_at(key, base, mine, theirs, Utc::now())
}

/// [`merge_file`] at `now`.
#[must_use]
pub fn merge_file_at(key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8], now: DateTime<Utc>) -> Merged {
    fn text(bytes: &[u8]) -> Result<&str, FileError> {
        std::str::from_utf8(bytes).map_err(|e| FileError::NotJson(e.to_string()))
    }
    match parse_key(key) {
        KeyKind::Task { list, .. } => {
            let Ok(mine) = read_task(mine, &list, NaiveDateTime::default()) else {
                return Merged::One(mine.to_vec());
            };
            let read = |bytes: &[u8]| read_task(bytes, &list, mine.created);
            match read(theirs) {
                Ok(theirs) if theirs.id == mine.id => {
                    let base = base.and_then(|b| read(b).ok());
                    Merged::One(task_to_json(&merge_tasks(base.as_ref(), &mine, &theirs, false, now).0).into_bytes())
                }
                Ok(_) => Merged::Unreadable,
                Err(e) => unreadable(&e),
            }
        }
        KeyKind::List { .. } => {
            let read = |bytes: &[u8]| text(bytes).and_then(list_from_json);
            match (read(mine), read(theirs)) {
                (Ok(mine), Ok(theirs)) => {
                    let base = base.and_then(|b| read(b).ok());
                    Merged::One(list_to_json(&merge_lists(base.as_ref(), &mine, &theirs)).into_bytes())
                }
                (Err(_), _) => Merged::One(mine.to_vec()),
                (_, Err(e)) => unreadable(&e),
            }
        }
        KeyKind::Settings => {
            let read = |bytes: &[u8]| text(bytes).and_then(settings_from_json);
            match (read(mine), read(theirs)) {
                (Ok(mine), Ok(theirs)) => {
                    let base = base.and_then(|b| read(b).ok());
                    Merged::One(settings_to_json(&merge_settings(base.as_ref(), &mine, &theirs)).into_bytes())
                }
                (Err(_), _) => Merged::One(mine.to_vec()),
                (_, Err(e)) => unreadable(&e),
            }
        }
        KeyKind::Attachment { .. } | KeyKind::Other => Merged::One(mine.to_vec()),
    }
}

#[cfg(test)]
#[path = "task_merge_test.rs"]
mod task_merge_test;
