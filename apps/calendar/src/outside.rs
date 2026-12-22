//! What another device (or AzTasks, or the Azlin Bridge) wrote into the calendar's files, taken into the
//! window: the events, the calendars and the To-Do bar's tasks (`azul_pim::records`,
//! `azul_pim::task_sync`).

use azcal_core::shared;
use azul_appkit::l10n::Arg;
use azul_pim::{
    records::{self, Record},
    shared_files::Change,
    task::{Settings, TaskList},
    task_sync::{Book, TaskFiles},
};

use crate::{calendars::Calendar, event::Event, tasks, CalState};

/// The lists and settings of the task store, which the To-Do bar does not show but must not lose.
#[derive(Default)]
pub(crate) struct TodoBook {
    pub(crate) files: TaskFiles,
    pub(crate) lists: Vec<TaskList>,
    pub(crate) settings: Settings,
}

/// Names the files the last look left out.
pub(crate) fn name_unread(s: &CalState) {
    for key in s.data.known.unread() {
        eprintln!("[azcalendar] left out {key}: it is no event and no calendar");
    }
}

/// Takes in changes of the data folder; whether the window shows something else now. Called after every
/// batch and look, also without a change ([`records::apply`]).
pub(crate) fn take_data(s: &mut CalState, changes: &[Change]) -> bool {
    let (calendars, others): (Vec<Change>, Vec<Change>) =
        changes.iter().cloned().partition(|c| c.key.starts_with(shared::PREFIXES[1]));
    let (settings, events): (Vec<Change>, Vec<Change>) =
        others.into_iter().partition(|c| c.key == shared::SETTINGS_FILE);
    // Another device's lines are kept when this one writes its next setting.
    if let Some(text) = settings.into_iter().find_map(|c| c.now) {
        s.settings_text = String::from_utf8_lossy(&text).into_owned();
    }
    let news = records::apply(&mut s.events, &mut s.data_writes, &mut s.data.known, &events);
    let mut changed = news.changed;
    if news.changed {
        // What came, moved or went rings at its time now.
        s.ringer.dirty = true;
        // The hits are places in the list of events.
        s.search_hits.clear();
        s.search_at = 0;
        if s.selected.as_ref().is_some_and(|(id, _)| s.event_index(id).is_none()) {
            s.selected = None;
        }
        for (word, keys) in [("azcalendar-both-in-one", &news.unsure), ("azcalendar-both-kept", &news.both)] {
            let event = keys.first().and_then(|key| s.events.iter().find(|e| e.key() == *key));
            if let Some(title) = event.map(|e| e.title.clone()) {
                s.notice = crate::l10n::say(word, &[("title", Arg::from(title))]);
            }
        }
    }
    changed |= take_calendars(s, &calendars);
    changed
}

fn take_calendars(s: &mut CalState, changes: &[Change]) -> bool {
    // The Open page's choices are places in the list of calendars.
    let id_at = |s: &CalState, i: usize| s.calendars.get(i).map(|c| c.id.clone());
    let (import, export) = (id_at(s, s.import_calendar), id_at(s, s.export_calendar));
    let past_the_end = (s.import_calendar >= s.calendars.len(), s.export_calendar >= s.calendars.len());
    let news = records::apply(&mut s.calendars, &mut s.data_writes, &mut s.data.known, changes);
    if !news.changed {
        return false;
    }
    if !s.calendars.iter().any(Calendar::is_default) {
        s.calendars.push(Calendar::default_calendar());
    }
    s.calendars
        .sort_by(|a, b| (!a.is_default(), a.name.to_lowercase(), &a.id).cmp(&(!b.is_default(), b.name.to_lowercase(), &b.id)));
    let place = |id: Option<String>, last: bool| {
        if last {
            s.calendars.len()
        } else {
            id.and_then(|id| s.calendars.iter().position(|c| c.id == id)).unwrap_or(0)
        }
    };
    let (import, export) = (place(import, past_the_end.0), place(export, past_the_end.1));
    s.import_calendar = import;
    s.export_calendar = export;
    true
}

/// Takes in changes of the task store; called after every batch and look.
pub(crate) fn take_tasks(s: &mut CalState, changes: Vec<Change>) -> bool {
    let mut book = Book {
        lists: &mut s.todo_book.lists,
        tasks: &mut s.tasks,
        settings: &mut s.todo_book.settings,
        queue: &mut s.task_writes,
        typing: None,
    };
    let now = chrono::Local::now().naive_local();
    let news = s.todo_book.files.take_changes(&mut s.todo.known, &mut book, changes, now);
    // The program that merges says it: AzTasks finds one version then.
    if let Some(t) = news.conflicts.first().and_then(|id| s.tasks.iter().find(|t| t.id == *id)) {
        let word = if t.kept.is_empty() { "azcalendar-both-in-one" } else { "azcalendar-both-kept" };
        s.notice = crate::l10n::say(word, &[("title", Arg::from(t.title.clone()))]);
    }
    if news.changed {
        tasks::sort(&mut s.tasks);
    }
    news.changed
}

/// The events a form makes, with what another device changed in the event while the form was open:
/// `opened` is the event as the form was opened with it. Where both changed one field, the other
/// version is an event of its own.
pub(crate) fn with_changes_outside(events: &[Event], opened: Option<&Event>, made: Vec<Event>) -> Vec<Event> {
    let Some(opened) = opened else {
        return made;
    };
    let mut out = Vec::new();
    for event in made {
        match events.iter().find(|e| e.id == event.id) {
            Some(now) if event.id == opened.id && now != opened => {
                let (one, conflict) = Event::merge(Some(opened), &event, now);
                if conflict {
                    out.push(now.as_other());
                }
                out.push(one);
            }
            _ => out.push(event),
        }
    }
    out
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod outside_test;
